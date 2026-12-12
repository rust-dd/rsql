//! Query behavior and local storage shared by RSQL's desktop frontends.

pub mod drivers;
pub mod metrics;
pub mod migration;
pub mod services;
mod ssh;
pub use services::ApplicationServices;
pub mod storage;
pub mod terminal;
pub mod update;

pub use rsql_driver::{
    admin, capabilities, catalog, dialect, driver, edit, erd, error, import, maintenance, monitor,
    notify, object, properties, query, schema_diff, wire,
};
#[cfg(feature = "structure")]
pub use rsql_pgsql::{sql, structure};

pub use error::Error;
