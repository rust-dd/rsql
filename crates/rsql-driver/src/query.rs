//! Running user SQL and keeping its rows for paging.

use futures_util::future::BoxFuture;
use tokio::sync::Mutex;

pub use crate::cache::{
    MAX_VIRTUAL_ROWS, SharedPage, VirtualCache, close_virtual, evict_idle, fetch_virtual_page,
    shared_virtual_page,
};
use crate::{Error, driver::unsupported, edit::ResultOrigin, wire::Cell};

/// Packed column header, total rows, packed first page, elapsed milliseconds, row cap reached.
pub type PackedResult = (String, usize, String, f32, bool);
pub type Described = (PackedResult, Option<ResultOrigin>);
pub type Rows = (Vec<String>, Vec<Vec<Cell>>, f32);

pub trait Query {
    /// Runs `sql`, retaining its rows in `cache` under `id`. When `relation` names a table,
    /// also reports which of its columns each result column came from.
    fn execute_described<'a>(
        &'a self,
        _cache: &'a Mutex<VirtualCache>,
        _sql: &'a str,
        _id: &'a str,
        _size: usize,
        _relation: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Described, Error>> {
        unsupported("Running queries")
    }

    /// The JSON plan of one statement.
    fn explain<'a>(
        &'a self,
        _sql: &'a str,
        _analyze: bool,
    ) -> BoxFuture<'a, Result<String, Error>> {
        unsupported("EXPLAIN")
    }

    fn execute<'a>(&'a self, _sql: &'a str) -> BoxFuture<'a, Result<Rows, Error>> {
        unsupported("Running queries")
    }
}
