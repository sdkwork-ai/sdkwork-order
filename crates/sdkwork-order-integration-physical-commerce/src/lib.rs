mod checkout_resolver;
mod fulfillment;
mod inventory;
mod virtual_fulfillment;

/// Resolves the concrete non-null organization scope compared by SQL
/// predicates; a missing/blank scope maps to the tenant-global sentinel `"0"`
/// only after the verified login scope was resolved at the boundary.
pub(crate) fn concrete_organization_scope<'a>(organization_id: Option<&'a str>) -> &'a str {
    organization_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("0")
}

pub use checkout_resolver::PhysicalCheckoutAdapter;
pub use fulfillment::PhysicalFulfillmentAdapter;
pub use inventory::PhysicalInventoryAdapter;
pub use virtual_fulfillment::VirtualFulfillmentAdapter;

use std::sync::Arc;

use sdkwork_database_config::DatabaseConfig;
use sdkwork_database_id::IdGenerator;
use sdkwork_database_sqlx::{create_pool_from_config, DatabasePool};
use sdkwork_order_service::{
    PhysicalCheckoutResolverPort, PhysicalGoodsFulfillmentPort, PhysicalInventoryReservationPort,
    VirtualGoodsFulfillmentPort,
};

/// Commerce fulfillment ports.
///
/// `physical` and `virtual` are the two paid-order delivery families: physical
/// reserves stock and opens a shipment, virtual delivers the entitlement at
/// payment success. Both are built here because they share the order pool and
/// the same idempotent `commerce_fulfillment_order` claim.
pub struct PhysicalCommercePorts {
    pub checkout_resolver: Arc<dyn PhysicalCheckoutResolverPort>,
    pub inventory: Arc<dyn PhysicalInventoryReservationPort>,
    pub fulfillment: Arc<dyn PhysicalGoodsFulfillmentPort>,
    pub virtual_fulfillment: Arc<dyn VirtualGoodsFulfillmentPort>,
}

/// Builds the physical/virtual commerce ports.
///
/// `ids` is the process Snowflake identity: the checkout resolver writes through the merchandise
/// catalog tables, whose primary keys are minted by the caller's node id. It is injected rather than
/// created here so one process never runs two divergent generators.
pub async fn physical_commerce_ports_from_env(
    order_pool: &DatabasePool,
    ids: Arc<dyn IdGenerator>,
) -> Result<PhysicalCommercePorts, String> {
    let merchandise_pool = dependency_pool("MERCHANDISE").await?;
    let shop_pool = dependency_pool("SHOP").await?;
    let inventory_pool = dependency_pool("INVENTORY").await?;

    Ok(PhysicalCommercePorts {
        checkout_resolver: Arc::new(PhysicalCheckoutAdapter::new(
            merchandise_pool,
            shop_pool,
            ids,
        )),
        inventory: Arc::new(PhysicalInventoryAdapter::new(inventory_pool.clone())),
        fulfillment: Arc::new(PhysicalFulfillmentAdapter::new(
            inventory_pool,
            order_pool.clone(),
        )),
        virtual_fulfillment: Arc::new(VirtualFulfillmentAdapter::new(order_pool.clone())),
    })
}

async fn dependency_pool(prefix: &str) -> Result<DatabasePool, String> {
    let config = DatabaseConfig::from_env(prefix)
        .map_err(|error| format!("read {prefix} database config failed: {error}"))?;
    create_pool_from_config(config)
        .await
        .map_err(|error| format!("create {prefix} database pool failed: {error}"))
}
