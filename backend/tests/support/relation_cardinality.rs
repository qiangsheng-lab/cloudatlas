//! Reproduce pre-enforcement conflicting rows in a transaction, then exercise
//! the same fenced rebuild used by migration/repair and the active-slot trigger.
use super::setup;
use uuid::Uuid;

#[tokio::test]
async fn inherited_slot_conflicts_are_visible_and_repairable() {
    let Some((_app, db)) = setup().await else {
        return;
    };
    let mut tx = db.begin().await.unwrap();
    let org = Uuid::new_v4();
    sqlx::query("INSERT INTO organizations(id,name,slug) VALUES($1,'Cardinality QA',$2)")
        .bind(org)
        .bind(org.to_string())
        .execute(&mut *tx)
        .await
        .unwrap();
    let def:Uuid=sqlx::query_scalar("WITH k AS(INSERT INTO ci_association_kinds(organization_id,name,display_name)
        VALUES($1,'tracks','Tracks') RETURNING id), t AS (SELECT id FROM ci_types WHERE organization_id IS NULL AND name='cloud_instance')
        INSERT INTO ci_object_associations(organization_id,src_ci_type_id,association_kind_id,dst_ci_type_id,cardinality)
        SELECT $1,t.id,k.id,t.id,'many_to_many' FROM t,k RETURNING id").bind(org).fetch_one(&mut *tx).await.unwrap();
    let endpoints:Vec<Uuid>=sqlx::query_scalar("INSERT INTO cis(organization_id,ci_type_id,name)
        SELECT $1,t.id,'test-'||n FROM ci_types t,generate_series(1,5) n WHERE t.name='cloud_instance' AND t.organization_id IS NULL RETURNING id")
        .bind(org).fetch_all(&mut *tx).await.unwrap();
    let actor: Uuid = sqlx::query_scalar("SELECT id FROM users LIMIT 1")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    let mut edges = vec![];
    for &dst in &endpoints[1..3] {
        let id: Uuid = sqlx::query_scalar(
            "SELECT ci_observe_relation($1,$2,$3,$4,'manual','manual',NULL,NULL,$5,'{}')",
        )
        .bind(org)
        .bind(def)
        .bind(endpoints[0])
        .bind(dst)
        .bind(actor)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        edges.push(id);
    }
    // An old many-to-one model with preexisting competing edges is grandfathered at this key.
    sqlx::query("UPDATE ci_object_associations SET cardinality='one_to_one' WHERE id=$1")
        .bind(def)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SELECT ci_rebuild_relation_slots($1,$2)")
        .bind(org)
        .bind(def)
        .execute(&mut *tx)
        .await
        .unwrap();
    let conflicts:Vec<Uuid>=sqlx::query_scalar("SELECT edge_ids FROM ci_relation_cardinality_conflicts WHERE organization_id=$1 AND definition_id=$2 AND side='src'")
        .bind(org).bind(def).fetch_one(&mut *tx).await.unwrap();
    assert_eq!(conflicts.len(), 2);
    sqlx::query("SAVEPOINT competitor")
        .execute(&mut *tx)
        .await
        .unwrap();
    let err =
        sqlx::query("SELECT ci_observe_relation($1,$2,$3,$4,'manual','manual',NULL,NULL,$5,'{}')")
            .bind(org)
            .bind(def)
            .bind(endpoints[0])
            .bind(endpoints[3])
            .bind(actor)
            .execute(&mut *tx)
            .await
            .unwrap_err();
    assert!(err.as_database_error().unwrap().is_unique_violation());
    sqlx::query("ROLLBACK TO SAVEPOINT competitor")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("SELECT ci_withdraw_relation($1,$2,'manual',$3)")
        .bind(org)
        .bind(edges[0])
        .bind(actor)
        .execute(&mut *tx)
        .await
        .unwrap();
    let holder:Uuid=sqlx::query_scalar("SELECT edge_id FROM ci_relation_slots WHERE organization_id=$1 AND definition_id=$2 AND side='src' AND ci_id=$3")
        .bind(org).bind(def).bind(endpoints[0]).fetch_one(&mut *tx).await.unwrap();
    assert_eq!(holder, edges[1]);
    let slots: i64 = sqlx::query_scalar("SELECT count(*) FROM ci_relation_slots WHERE edge_id=$1")
        .bind(holder)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(slots, 2);
    let remaining: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM ci_relation_cardinality_conflicts WHERE organization_id=$1",
    )
    .bind(org)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(remaining, 0);
    tx.rollback().await.unwrap();
}
