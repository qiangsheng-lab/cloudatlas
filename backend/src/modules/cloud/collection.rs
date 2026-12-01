//! Account selection for collection jobs. The storage organization follows the
//! selected account; permission to maintain credentials is checked separately.
use super::{handlers::ACCOUNT_SELECT, models::CloudAccount};
use crate::error::{AppError, AppResult};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub(crate) enum CollectionScope {
    Organization(Uuid),
    Workspace { workspace: Uuid, user: Uuid },
}

impl CollectionScope {
    pub(crate) async fn account(
        self,
        db: &mut PgConnection,
        id: Uuid,
        lock: bool,
    ) -> AppResult<CloudAccount> {
        let predicate = match self {
            Self::Organization(_) => "organization_id=$2",
            Self::Workspace { .. } => {
                "workspace_id=$2 AND is_active AND EXISTS
                (SELECT FROM workspace_accounts($2,$3) v WHERE v.account_id=cloud_accounts.id)"
            }
        };
        let lock_clause = if lock { " FOR NO KEY UPDATE" } else { "" };
        let sql = format!(
            "{ACCOUNT_SELECT} WHERE id=$1 AND deleted_at IS NULL AND {predicate}{lock_clause}"
        );
        let query = sqlx::query_as::<_, CloudAccount>(sqlx::AssertSqlSafe(sql.as_str())).bind(id);
        let query = match self {
            Self::Organization(org) => query.bind(org),
            Self::Workspace { workspace, user } => query.bind(workspace).bind(user),
        };
        query
            .fetch_optional(db)
            .await?
            .ok_or_else(|| AppError::NotFound("Cloud account unavailable".into()))
    }

    // Serialize the active-job check and insertion for every producer. Release the
    // lock before a worker performs any network I/O.
    pub(crate) async fn begin(
        self,
        db: &PgPool,
        id: Uuid,
    ) -> AppResult<(Transaction<'static, Postgres>, CloudAccount)> {
        let mut tx = db.begin().await?;
        let account = self.account(&mut tx, id, true).await?;
        Ok((tx, account))
    }
}
