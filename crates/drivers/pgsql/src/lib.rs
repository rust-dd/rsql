//! PostgreSQL driver for RSQL.

#[cfg(feature = "structure")]
mod actions;
pub mod dialect;
pub mod error;
pub mod mutation;
pub mod oid;
pub mod postgres;
pub mod query;
pub mod session;
#[cfg(feature = "structure")]
pub mod sql;
#[cfg(feature = "structure")]
pub mod structure;

pub use rsql_driver::{Error, wire};
