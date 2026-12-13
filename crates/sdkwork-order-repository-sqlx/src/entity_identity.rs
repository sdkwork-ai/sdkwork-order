//! Snowflake primary-key minting for order-owned commerce tables.
//!
//! Entity ids are snowflake numeric strings (SUBJECT_ID_SPEC): the TEXT
//! `id` columns of `commerce_cart`, `commerce_cart_item`, the checkout
//! idempotency lock, `commerce_account_value_package` and
//! `commerce_token_bank_plan` previously minted random UUIDs, which the
//! int64 wire contract cannot represent safely. Order ids themselves are
//! minted by the service host identity; this repository-local generator
//! covers only the rows the repository creates on its own. Its node id
//! comes from `SDKWORK_ORDER_REPOSITORY_NODE_ID` (0..=1023) and must be
//! distinct per process when several gateway replicas share one database.

use std::sync::OnceLock;

use sdkwork_database_id::SnowflakeIdGenerator;

const REPOSITORY_NODE_ID_ENV: &str = "SDKWORK_ORDER_REPOSITORY_NODE_ID";
const DEFAULT_REPOSITORY_NODE_ID: u16 = 11;

pub(crate) fn next_snowflake_id() -> String {
    static GENERATOR: OnceLock<SnowflakeIdGenerator> = OnceLock::new();
    let generator = GENERATOR.get_or_init(|| {
        let node_id = std::env::var(REPOSITORY_NODE_ID_ENV)
            .ok()
            .and_then(|value| value.trim().parse::<u16>().ok())
            .filter(|node_id| *node_id <= 1023)
            .unwrap_or(DEFAULT_REPOSITORY_NODE_ID);
        SnowflakeIdGenerator::new(node_id)
            .expect("order repository snowflake node id must be valid (0..=1023)")
    });
    loop {
        match generator.generate() {
            Ok(id) if id > 0 => return id.to_string(),
            Ok(_) => continue,
            Err(_) => std::thread::sleep(std::time::Duration::from_millis(1)),
        }
    }
}
