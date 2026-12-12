use futures_util::future::BoxFuture;
use rsql_driver::query::{Described, Query, Rows, VirtualCache};
use tokio::sync::Mutex;

use super::super::PgSession;
use crate::Error;
use crate::query::{execute_described, execute_query, explain_plan};

impl Query for PgSession {
    fn execute_described<'a>(
        &'a self,
        cache: &'a Mutex<VirtualCache>,
        sql: &'a str,
        id: &'a str,
        size: usize,
        relation: Option<&'a str>,
    ) -> BoxFuture<'a, Result<Described, Error>> {
        Box::pin(execute_described(
            self.client(),
            cache,
            sql,
            id,
            size,
            relation,
        ))
    }

    fn explain<'a>(&'a self, sql: &'a str, analyze: bool) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(explain_plan(self.client(), sql, analyze))
    }

    fn execute<'a>(&'a self, sql: &'a str) -> BoxFuture<'a, Result<Rows, Error>> {
        Box::pin(execute_query(self.client(), sql))
    }
}
