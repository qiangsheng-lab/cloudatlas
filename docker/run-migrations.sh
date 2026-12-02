#!/bin/sh
set -eu

# SQLx keeps validating the exact migration bytes applied to each database.
# A known earlier release ran an older 047. Only that exact checksum uses
# the archived SQL; migration 054 aligns its budget functions afterward.
legacy_checksum=$(sha384sum ./migration-compat/047_budget_alert_periods.sql)
legacy_checksum=${legacy_checksum%% *}

database_query() {
    psql --no-psqlrc --no-password --tuples-only --no-align --quiet \
        --set=ON_ERROR_STOP=1 --dbname="$DATABASE_URL" --command="$1"
}

has_history=$(database_query "SELECT to_regclass('_sqlx_migrations') IS NOT NULL")
if [ "$has_history" = t ]; then
    applied_checksum=$(database_query "SELECT encode(checksum, 'hex') FROM _sqlx_migrations WHERE version = 47 AND success")
    if [ "$applied_checksum" = "$legacy_checksum" ]; then
        source_dir=$(mktemp -d)
        trap 'rm -rf -- "$source_dir"' 0
        cp -R ./migrations/. "$source_dir"
        cp ./migration-compat/047_budget_alert_periods.sql "$source_dir/047_budget_alert_periods.sql"
        sqlx migrate run --source "$source_dir"
        exit 0
    fi
fi

exec sqlx migrate run --source ./migrations
