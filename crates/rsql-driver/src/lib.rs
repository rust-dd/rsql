//! The contract every RSQL database driver implements.

pub mod admin;
pub mod cache;
pub mod capabilities;
pub mod catalog;
pub mod connection;
pub mod dialect;
pub mod driver;
pub mod edit;
pub mod erd;
pub mod error;
pub mod executions;
pub mod import;
pub mod maintenance;
pub mod monitor;
pub mod notify;
pub mod object;
pub mod properties;
pub mod query;
pub mod schema_diff;
pub mod sql;
pub mod ticket;
pub mod wire;
pub mod write;

pub use error::Error;
pub use ticket::ProjectTicket;
