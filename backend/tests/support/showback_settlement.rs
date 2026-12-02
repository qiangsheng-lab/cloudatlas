use super::*;

async fn write(
    state: &AppState,
    actor: Uuid,
    method: &str,
    uri: &str,
    body: Value,
) -> (StatusCode, Value) {
    let token = Claims::new_access(actor, "settlement@test.invalid", 600)
        .encode_token(&state.config.jwt_secret)
        .unwrap();
    let response = routes::build_router(state.clone())
        .oneshot(
            Request::builder()
                .method(method)
                .uri(uri)
                .header("authorization", format!("Bearer {token}"))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1_000_000).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

fn center(report: &Value, id: Uuid) -> f64 {
    report["data"]["by_cost_center"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["cost_center_id"] == id.to_string())
        .unwrap()["cost"]
        .as_f64()
        .unwrap()
}

#[tokio::test]
async fn dated_service_identity_close_reopen_and_next_month_refund() {
    let Some((state, org, account, user)) = fixture().await else {
        return;
    };
    let prefix = format!("/api/v1/orgs/{org}");
    let uri = format!("{prefix}/showback");
    let january = format!("{uri}?month=2024-01");
    let close = format!("{uri}/periods/2024-01/close");
    let no_role = write(&state, user, "POST", &close, json!({"expected_version":0})).await;
    assert_eq!(no_role.0, StatusCode::FORBIDDEN, "{}", no_role.1);
    sqlx::query("WITH role AS (INSERT INTO roles(organization_id,name) VALUES ($1,'Owner') RETURNING id) INSERT INTO user_roles(organization_id,user_id,role_id) SELECT $1,$2,id FROM role")
        .bind(org).bind(user).execute(&state.db).await.unwrap();
    let centers:Vec<Uuid>=sqlx::query_scalar("INSERT INTO cost_centers(organization_id,code,name) VALUES ($1,'A','Team A'),($1,'B','Team B') RETURNING id")
        .bind(org).fetch_all(&state.db).await.unwrap();
    let service: Uuid = sqlx::query_scalar(
        "INSERT INTO services(organization_id,name) VALUES($1,'orders') RETURNING id",
    )
    .bind(org)
    .fetch_one(&state.db)
    .await
    .unwrap();
    let ci_id = ci(&state, org, account, "db-1").await;
    sqlx::query("INSERT INTO service_cis(service_id,ci_id) VALUES($1,$2)")
        .bind(service)
        .bind(ci_id)
        .execute(&state.db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO expenses(organization_id,cloud_account_id,cloud_resource_id,date,cost,currency)
        VALUES($1,$2,'db-1','2024-01-01',100,'CNY'),($1,$2,'db-1','2024-01-31',70,'CNY')")
        .bind(org).bind(account).execute(&state.db).await.unwrap();
    let (status,cap)=write(&state,user,"POST",&format!("{prefix}/business-capabilities"),json!({
        "name":"Commerce","service_id":service,"cost_center_id":centers[0],"effective_from":"2024-01-01"
    })).await;
    assert_eq!(status, StatusCode::CREATED, "{cap}");
    let capability = cap["data"]["id"].as_str().unwrap();
    let (status, report) = get(&state, &january, Some(user)).await;
    assert_eq!(status, StatusCode::OK, "{report}");
    assert_eq!(center(&report, centers[0]), 170.);
    let (status, body) = write(
        &state,
        user,
        "PUT",
        &format!("{prefix}/services/{service}"),
        json!({"name":"orders-v2"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        center(&get(&state, &january, Some(user)).await.1, centers[0]),
        170.
    );
    let (status, body) = write(
        &state,
        user,
        "PUT",
        &format!("/api/v1/business-capabilities/{capability}"),
        json!({
            "cost_center_id":centers[1],"effective_from":"2024-01-16"
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let prior = get(&state, &january, Some(user)).await.1;
    assert_eq!(center(&prior, centers[0]), 100.);
    assert_eq!(center(&prior, centers[1]), 70.);
    assert_eq!(
        prior["data"]["assignment_revisions"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let (first, second) = tokio::join!(
        write(&state, user, "POST", &close, json!({"expected_version":0})),
        write(&state, user, "POST", &close, json!({"expected_version":0}))
    );
    assert!(
        [first.0, second.0].contains(&StatusCode::OK),
        "{first:?} {second:?}"
    );
    assert!([first.0, second.0].contains(&StatusCode::CONFLICT));
    sqlx::query("UPDATE expenses SET cost=125 WHERE organization_id=$1 AND date='2024-01-01'")
        .bind(org)
        .execute(&state.db)
        .await
        .unwrap();
    let closed = get(&state, &january, Some(user)).await.1;
    assert_eq!(center(&closed, centers[0]), 100.);
    assert_eq!(closed["data"]["settlement"]["version"], 1);
    let feb_adjust = format!("{uri}/periods/2024-02/adjustments");
    let refund = json!({"id":Uuid::new_v4(),"expected_version":0,"reason":"January provider credit","reference":"CR-17",
        "posting_date":"2024-02-02","related_month":"2024-01","amount":"-10.25","currency":"CNY","cost_center_id":centers[0]});
    for _ in 0..2 {
        let (status, body) = write(&state, user, "POST", &feb_adjust, refund.clone()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }
    let mut other_refund = refund.clone();
    other_refund["amount"] = json!("-99");
    assert_eq!(
        write(&state, user, "POST", &feb_adjust, other_refund)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let mut locked_refund = refund.clone();
    locked_refund["posting_date"] = json!("2024-01-28");
    locked_refund["expected_version"] = json!(1);
    locked_refund["id"] = json!(Uuid::new_v4());
    assert_eq!(
        write(
            &state,
            user,
            "POST",
            &format!("{uri}/periods/2024-01/adjustments"),
            locked_refund
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let feb = get(&state, &format!("{uri}?month=2024-02"), Some(user))
        .await
        .1;
    assert_eq!(feb["data"]["total_cost"], -10.25);
    assert_eq!(center(&feb, centers[0]), -10.25);
    assert_eq!(feb["data"]["adjustments"][0]["related_month"], "2024-01");
    let (status, body) = write(
        &state,
        user,
        "POST",
        &format!("{uri}/periods/2024-01/reopen"),
        json!({"expected_version":1,"reason":"Provider revision 2"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    sqlx::query(
        "UPDATE organizations SET settings=jsonb_build_object('currency','USD') WHERE id=$1",
    )
    .bind(org)
    .execute(&state.db)
    .await
    .unwrap();
    let reopened = get(&state, &january, Some(user)).await.1;
    assert_eq!(center(&reopened, centers[0]), 125.);
    assert_eq!(reopened["data"]["settlement"]["status"], "open");
    assert_eq!(
        write(&state, user, "POST", &close, json!({"expected_version":1}))
            .await
            .0,
        StatusCode::OK
    );
    let snapshot = get(&state, &format!("{january}&version=1"), Some(user))
        .await
        .1;
    assert_eq!(center(&snapshot, centers[0]), 100.);
    assert_eq!(snapshot["data"]["settlement"]["latest_version"], 2);
    let latest = get(&state, &january, Some(user)).await.1;
    assert_eq!(center(&latest, centers[0]), 125.);
    assert_eq!(latest["data"]["settlement"]["version"], 2);
    assert_eq!(
        get(&state, &format!("{uri}?month=2024-99"), Some(user))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    // A dated manual reassignment after close is visible to finance, but cannot
    // mutate an issued version; cross-organization or unknown selectors fail.
    let assignments_uri = format!("{uri}/assignments");
    let manual =
        json!({"service_id":service,"cost_center_id":centers[0],"effective_from":"2024-01-31"});
    for _ in 0..2 {
        assert_eq!(
            write(&state, user, "POST", &assignments_uri, manual.clone())
                .await
                .0,
            StatusCode::OK
        );
    }
    let (status, history) = get(&state, &assignments_uri, Some(user)).await;
    assert_eq!(status, StatusCode::OK, "{history}");
    assert_eq!(history["data"]["assignments"].as_array().unwrap().len(), 3);
    assert_eq!(history["data"]["assignments"][0]["source"], "manual");
    let rejected =
        json!({"service_id":service,"cost_center_id":Uuid::new_v4(),"effective_from":"2024-01-31"});
    assert_eq!(
        write(&state, user, "POST", &assignments_uri, rejected)
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let frozen = get(&state, &january, Some(user)).await.1;
    assert_eq!(center(&frozen, centers[1]), 70.);
    assert_eq!(frozen["data"]["currency"], "CNY");
    cleanup(&state, org, user).await;
}
