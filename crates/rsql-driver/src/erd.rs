use futures_util::future::BoxFuture;

use crate::{
    Error,
    catalog::relation::{ConstraintMetadata, RelationIdentity, VisibleColumn},
    driver::unsupported,
    object::ObjectId,
};

/// A table's diagram input; a section that failed to load carries its error message.
pub struct ErdTable {
    pub relation: RelationIdentity,
    pub columns: Result<Vec<VisibleColumn>, String>,
    /// Declared constraints only; copies the database creates internally are left out.
    pub constraints: Result<Vec<ConstraintMetadata>, String>,
}

pub enum ErdEntry {
    Table(ErdTable),
    /// No column is visible, so the table cannot be drawn.
    Hidden {
        relation: RelationIdentity,
        message: String,
    },
}

pub struct ErdSchema {
    pub id: ObjectId,
    /// Tables in catalog order.
    pub entries: Vec<ErdEntry>,
}

pub trait Erd {
    /// Reads the schema's tables in one snapshot; None when it is missing or lacks USAGE.
    /// `check` is polled between rows and its error aborts the read.
    fn load_erd<'a>(
        &'a self,
        _schema: &'a str,
        _check: &'a (dyn Fn() -> Result<(), String> + Send + Sync),
    ) -> BoxFuture<'a, Result<Option<ErdSchema>, Error>> {
        unsupported("Diagrams")
    }
}
