use sqlx::{postgres::PgPoolOptions, Executor, PgPool};

pub fn order_points_recharge_e2e_migration_sql() -> &'static str {
    include_str!("../test_migrations/0001_order_points_recharge_e2e.postgres.sql")
}

pub fn split_order_e2e_sql_statements(sql: &str) -> Vec<String> {
    // Strip `--` comment lines BEFORE splitting on `;`: a semicolon inside a
    // SQL comment (for example "…query uses; membership remains the owning")
    // would otherwise leave the comment tail as a bogus standalone statement,
    // and the whole DB-backed fixture would fail to bootstrap.
    let sql = sql
        .lines()
        .filter(|line| !line.trim_start().starts_with("--"))
        .collect::<Vec<_>>()
        .join("\n");
    sql.split(';')
        .map(|chunk| {
            chunk
                .lines()
                .filter(|line| {
                    let trimmed = line.trim_start();
                    !trimmed.is_empty() && !trimmed.starts_with("--")
                })
                .collect::<Vec<_>>()
                .join(
                    "
",
                )
        })
        .map(|statement| statement.trim().to_string())
        .filter(|statement| !statement.is_empty())
        .collect()
}

/// PostgreSQL-only e2e pool（DATABASE_SPEC：server test profile 必须使用 PostgreSQL）。
/// 由环境变量 `SDKWORK_DATABASE_TEST_POSTGRES_URL` 提供连接；未配置时返回 None。
pub async fn order_points_recharge_e2e_postgres_pool_from_env() -> Option<PgPool> {
    order_points_recharge_e2e_postgres_pool_required_from_env()
        .await
        .ok()
}

/// Optional dedicated schema for PostgreSQL contract tests
/// (`SDKWORK_DATABASE_TEST_POSTGRES_SCHEMA`).
///
/// On a shared development database, `CREATE TABLE IF NOT EXISTS` fixture
/// statements collide with unrelated schemas that own the same table
/// names. When the variable is set, every test pool must run in that
/// schema; building a pool straight from the URL would silently leak DDL
/// and DML into `public`.
pub fn order_postgres_test_schema_from_env() -> Result<Option<String>, String> {
    let schema = std::env::var("SDKWORK_DATABASE_TEST_POSTGRES_SCHEMA")
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty());
    if let Some(schema) = &schema {
        let valid = !schema.is_empty()
            && schema
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
            && schema
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_');
        if !valid {
            return Err(format!(
                "SDKWORK_DATABASE_TEST_POSTGRES_SCHEMA is not a plain identifier: {schema}"
            ));
        }
    }
    Ok(schema)
}

/// Pool options honoring the optional test schema, so auxiliary pools a
/// suite builds for itself stay in the same isolated schema as the
/// fixture pool.
pub fn order_postgres_test_pool_options(max_connections: u32) -> Result<PgPoolOptions, String> {
    let mut pool_options = PgPoolOptions::new().max_connections(max_connections);
    if let Some(schema) = order_postgres_test_schema_from_env()? {
        pool_options = pool_options.after_connect(move |connection, _| {
            let schema = schema.clone();
            Box::pin(async move {
                sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                    "SET search_path TO {schema}, public"
                )))
                .execute(connection)
                .await?;
                Ok(())
            })
        });
    }
    Ok(pool_options)
}

/// Fail-closed pool for CI-required PostgreSQL contract tests. A missing URL,
/// connection failure, or migration failure is a test failure, never a skip.
pub async fn order_points_recharge_e2e_postgres_pool_required_from_env() -> Result<PgPool, String> {
    let url = std::env::var("SDKWORK_DATABASE_TEST_POSTGRES_URL")
        .map_err(|_| {
            "SDKWORK_DATABASE_TEST_POSTGRES_URL is required for PostgreSQL contract tests"
                .to_owned()
        })?
        .trim()
        .to_owned();
    if url.is_empty() {
        return Err(
            "SDKWORK_DATABASE_TEST_POSTGRES_URL is required for PostgreSQL contract tests"
                .to_owned(),
        );
    }
    let schema = order_postgres_test_schema_from_env()?;
    let pool_options = order_postgres_test_pool_options(10)?;
    let pool = pool_options.connect(&url).await.map_err(|error| {
        format!("failed to connect to SDKWORK_DATABASE_TEST_POSTGRES_URL: {error}")
    })?;
    // Tests in one binary run concurrently and every one of them applies this
    // fixture. Two concurrent `CREATE TABLE IF NOT EXISTS` statements still race
    // on the catalog, so serialize the bootstrap behind a transaction-scoped
    // advisory lock. Schema creation happens inside the same lock:
    // `CREATE SCHEMA IF NOT EXISTS` races the same way when concurrent.
    let mut transaction = pool
        .begin()
        .await
        .map_err(|error| format!("failed to begin postgres e2e migration: {error}"))?;
    sqlx::query("SELECT pg_advisory_xact_lock(hashtext('sdkwork_order_points_recharge_e2e'))")
        .execute(&mut *transaction)
        .await
        .map_err(|error| format!("failed to lock postgres e2e migration: {error}"))?;
    if let Some(schema) = &schema {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE SCHEMA IF NOT EXISTS {schema}"
        )))
        .execute(&mut *transaction)
        .await
        .map_err(|error| format!("failed to create test schema {schema}: {error}"))?;
    }
    for statement in split_order_e2e_sql_statements(order_points_recharge_e2e_migration_sql()) {
        sqlx::query(sqlx::AssertSqlSafe(statement.as_str()))
            .execute(&mut *transaction)
            .await
            .map_err(|error| {
                format!("postgres e2e migration failed ({error}); statement: {statement}")
            })?;
    }
    transaction
        .commit()
        .await
        .map_err(|error| format!("failed to commit postgres e2e migration: {error}"))?;
    Ok(pool)
}
