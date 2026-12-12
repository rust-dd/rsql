use futures_util::future::BoxFuture;

use crate::{Error, driver::unsupported};

/// Rows for the Performance Monitor tabs, as text cells in the column order each method lists.
pub trait Monitor {
    /// Name and value pairs.
    fn load_database_stats(&self) -> BoxFuture<'_, Result<Vec<(String, String)>, Error>> {
        unsupported("Database statistics")
    }

    /// pid, user, database, state, wait type, wait event, query, seconds, backend, client.
    fn load_activity(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        unsupported("Activity")
    }

    /// schema, table, seq scans, seq reads, index scans, index fetches, inserts, updates, deletes,
    /// live, dead, last vacuum, last autovacuum, last analyze.
    fn load_table_stats(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        unsupported("Table statistics")
    }

    /// pid, user, mode, lock type, status, relation, schema, query, seconds, wait event.
    fn load_active_locks(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        unsupported("Locks")
    }

    /// schema, table, index, size, scans, tuples read, tuples fetched, status, definition.
    fn load_index_usage(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        unsupported("Index usage")
    }

    /// schema, table, live, dead, bloat percent, total size, last vacuum, last autovacuum,
    /// last analyze, last autoanalyze.
    fn load_table_bloat(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        unsupported("Table bloat")
    }

    /// Cancels the backend's query, or ends its session; false when the backend is gone.
    fn signal_backend(&self, _pid: i32, _terminate: bool) -> BoxFuture<'_, Result<bool, Error>> {
        unsupported("Cancelling queries")
    }
}
