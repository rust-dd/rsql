//! PostgreSQL catalog, administration, and atomic edits.

pub mod ddl_generation;
pub mod erd;
pub mod extensions;
pub mod metadata_schema;
pub mod metadata_views_functions;
pub mod mutation;
pub mod provenance;
pub mod roles_schema_objects;
pub mod schema_index;
pub mod statistics_activity;
mod table_action;
mod text_param;

pub use rsql_driver::catalog::{PolicyDetail, RuleDetail, TriggerDetail};
pub use rsql_driver::properties::{FKDetail, ObjectStats};
pub use table_action::table_action;
pub use tokio_postgres::Client;

/// Database stats: (stat_name, stat_value)
pub type DbStat = (String, String);
