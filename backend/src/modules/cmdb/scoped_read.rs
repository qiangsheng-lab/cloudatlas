//! A restricted business reader uses the same queries and schemas as an environment reader.
//! Search path and viewer identity are transaction-local and never follow a pooled connection.
use crate::error::{AppError, AppResult};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

pub async fn begin(
    db: &PgPool,
    org: Uuid,
    user: Uuid,
) -> AppResult<Transaction<'static, Postgres>> {
    let mut tx = db.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
        .execute(&mut *tx)
        .await?;
    let path: String = sqlx::query_scalar("WITH identity AS MATERIALIZED (SELECT
        set_config('cloudatlas.viewer',$1,true),set_config('cloudatlas.env',$2,true)
        FROM public.organization_members WHERE user_id=$1::uuid AND organization_id=$2::uuid)
        SELECT set_config('search_path', CASE WHEN EXISTS(SELECT FROM public.cmdb_business_readers WHERE organization_id=$2::uuid AND user_id=$1::uuid)
          THEN 'cmdb_scoped, public' ELSE 'public' END, true) FROM identity")
        .bind(user.to_string()).bind(org.to_string()).fetch_optional(&mut *tx).await?
        .ok_or_else(||AppError::Forbidden("Not a member of this environment".into()))?;
    // PostgreSQL silently skips schemas without USAGE. Never fall back to base tables for a restricted reader.
    if path.starts_with("cmdb_scoped") && !sqlx::query_scalar::<_,bool>(
        "SELECT current_schema()='cmdb_scoped' AND to_regclass('cis') = 'cmdb_scoped.cis'::regclass AND to_regclass('ci_dynamic_groups')='cmdb_scoped.ci_dynamic_groups'::regclass"
    ).fetch_one(&mut *tx).await? {return Err(AppError::Forbidden("Business read projection unavailable".into()))}
    Ok(tx)
}

/// Compatibility routes infer the environment from a record ID and cannot be gated by
/// the organization-path middleware. Apply its whole-environment rule after resolving the ID.
pub async fn ensure_whole_environment(db: &PgPool, user: Uuid, org: Uuid) -> AppResult<()> {
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM organization_members WHERE user_id=$1 AND organization_id=$2)
            AND NOT EXISTS(SELECT 1 FROM cmdb_business_readers WHERE user_id=$1 AND organization_id=$2)"
    ).bind(user).bind(org).fetch_one(db).await?;
    if !allowed {
        return Err(AppError::Forbidden(
            "This operation requires access to the whole environment".into(),
        ));
    }
    Ok(())
}
