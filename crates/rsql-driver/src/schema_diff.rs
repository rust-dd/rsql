use futures_util::future::BoxFuture;

use crate::{Error, driver::unsupported};

#[derive(Debug, Clone, serde::Serialize)]
pub struct SchemaObject {
    pub object_type: String,
    pub name: String,
    pub definition: String,
}

/// The left and right schema's objects.
pub type SchemaPair = (Vec<SchemaObject>, Vec<SchemaObject>);

pub trait SchemaDiff {
    /// Reads both schemas in one snapshot; fails when either is missing or lacks USAGE.
    fn load_schema_pair<'a>(
        &'a self,
        _schemas: &'a [String; 2],
    ) -> BoxFuture<'a, Result<SchemaPair, Error>> {
        unsupported("Schema comparison")
    }
}
