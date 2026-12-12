mod admin;
mod catalog;
mod edit;
mod erd;
mod import;
#[cfg(feature = "structure")]
mod maintenance;
mod monitor;
mod notify;
mod properties;
mod query;
mod schema_diff;

// Maintenance actions capture server warnings, which only the structure build records.
#[cfg(not(feature = "structure"))]
impl rsql_driver::maintenance::Maintenance for super::PgSession {}
