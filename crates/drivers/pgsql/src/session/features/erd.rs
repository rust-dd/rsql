use futures_util::future::BoxFuture;
use rsql_driver::erd::{Erd, ErdSchema};

use super::super::PgSession;
use crate::Error;
use crate::postgres::erd::load_erd;

impl Erd for PgSession {
    fn load_erd<'a>(
        &'a self,
        schema: &'a str,
        check: &'a (dyn Fn() -> Result<(), String> + Send + Sync),
    ) -> BoxFuture<'a, Result<Option<ErdSchema>, Error>> {
        Box::pin(load_erd(self.client(), schema, check))
    }
}
