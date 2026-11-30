use sqlx::PgPool;

pub fn order_points_recharge_e2e_migration_sql() -> &'static str {
    include_str!("../test_migrations/0001_order_points_recharge_e2e.postgres.sql")
}

pub fn split_order_e2e_sql_statements(sql: &str) -> Vec<String> {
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
    let pool = PgPool::connect(&url).await.map_err(|error| {
        format!("failed to connect to SDKWORK_DATABASE_TEST_POSTGRES_URL: {error}")
    })?;
    for statement in split_order_e2e_sql_statements(order_points_recharge_e2e_migration_sql()) {
        sqlx::query(sqlx::AssertSqlSafe(statement.as_str()))
            .execute(&pool)
            .await
            .map_err(|error| {
                format!("postgres e2e migration failed ({error}); statement: {statement}")
            })?;
    }
    Ok(pool)
}
