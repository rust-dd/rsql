use futures_util::future::BoxFuture;
use rsql_driver::schema_diff::{SchemaDiff, SchemaPair};

use super::super::PgSession;
use crate::Error;
use crate::postgres::roles_schema_objects::load_schema_pair;

impl SchemaDiff for PgSession {
    fn load_schema_pair<'a>(
        &'a self,
        schemas: &'a [String; 2],
    ) -> BoxFuture<'a, Result<SchemaPair, Error>> {
        Box::pin(load_schema_pair(self.client(), schemas))
    }
}
