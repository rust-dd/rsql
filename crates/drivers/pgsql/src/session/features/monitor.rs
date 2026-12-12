use futures_util::future::BoxFuture;
use rsql_driver::monitor::Monitor;

use super::super::PgSession;
use crate::Error;
use crate::postgres::statistics_activity::{
    load_active_locks, load_activity, load_database_stats, load_index_usage, load_table_bloat,
    load_table_stats, signal_backend,
};

impl Monitor for PgSession {
    fn load_database_stats(&self) -> BoxFuture<'_, Result<Vec<(String, String)>, Error>> {
        Box::pin(load_database_stats(self.client()))
    }

    fn load_activity(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        Box::pin(load_activity(self.client()))
    }

    fn load_table_stats(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        Box::pin(load_table_stats(self.client()))
    }

    fn load_active_locks(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        Box::pin(load_active_locks(self.client()))
    }

    fn load_index_usage(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        Box::pin(load_index_usage(self.client()))
    }

    fn load_table_bloat(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        Box::pin(load_table_bloat(self.client()))
    }

    fn signal_backend(&self, pid: i32, terminate: bool) -> BoxFuture<'_, Result<bool, Error>> {
        Box::pin(signal_backend(self.client(), pid, terminate))
    }
}
