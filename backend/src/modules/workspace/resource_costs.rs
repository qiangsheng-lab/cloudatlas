use crate::error::AppResult;
use sqlx::PgConnection;
use uuid::Uuid;

pub(super) async fn local_sources(db: &mut PgConnection, w: Uuid, u: Uuid) -> AppResult<Vec<Uuid>> {
    Ok(sqlx::query_scalar(
        "SELECT org.organization_id FROM workspace_organizations org
        JOIN organization_members m ON m.organization_id=org.organization_id AND m.user_id=$2
        WHERE org.workspace_id=$1 AND NOT EXISTS(SELECT FROM cmdb_business_readers b
            WHERE (b.organization_id,b.user_id)=(org.organization_id,$2))",
    )
    .bind(w)
    .bind(u)
    .fetch_all(db)
    .await?)
}
