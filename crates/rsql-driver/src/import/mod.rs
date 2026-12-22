//! Loading the rows of a CSV file into a table.

pub mod csv;

use std::sync::Arc;

use futures_util::future::BoxFuture;
use tokio::sync::watch;

use crate::{
    Error,
    driver::{unsupported, unsupported_write},
    edit::Binding,
    object::ObjectId,
    write::WriteOutcome,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportColumnInfo {
    pub name: String,
}

/// The table an import writes to, as loaded when the import opened.
#[derive(Clone, Debug)]
pub struct ImportTarget {
    pub schema: String,
    pub name: String,
    pub relation_id: ObjectId,
    pub columns: Vec<ImportColumnInfo>,
    /// The driver's snapshot of the table; its import and checks verify it is still current.
    pub binding: Binding,
}

/// Re-checks the target on another session before each row is written; an error aborts the import.
pub type ImportConfirm = Arc<dyn Fn() -> BoxFuture<'static, Result<(), Error>> + Send + Sync>;

pub struct ImportRequest {
    pub rows: csv::CsvRows,
    pub target: ImportTarget,
    /// The CSV field index behind each mapped column name.
    pub mapping: Vec<(usize, String)>,
    pub confirm: ImportConfirm,
}

pub trait Import {
    fn load_import_target<'a>(
        &'a self,
        _schema: &'a str,
        _name: &'a str,
    ) -> BoxFuture<'a, Result<ImportTarget, Error>> {
        unsupported("CSV import")
    }

    /// Fails when `binding` no longer matches a fresh catalog snapshot.
    fn check_import_binding<'a>(
        &'a self,
        _binding: &'a Binding,
    ) -> BoxFuture<'a, Result<(), Error>> {
        unsupported("Import verification")
    }

    /// Inserts every row in one transaction, or none.
    fn import_csv(
        self: Box<Self>,
        _cancel: watch::Receiver<bool>,
        _timeout_ms: Option<u32>,
        _request: ImportRequest,
    ) -> BoxFuture<'static, WriteOutcome<usize>> {
        unsupported_write("CSV import")
    }
}
