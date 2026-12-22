//! Where result columns come from, so edits can be written back to their table.

use std::{any::Any, sync::Arc};

use futures_util::future::BoxFuture;
use tokio::sync::watch;

use crate::{
    Error,
    driver::{unsupported, unsupported_write},
    object::ObjectId,
    write::WriteOutcome,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Attribute {
    pub number: i16,
    pub name: String,
    pub writable: bool,
    /// The driver's type identifier and modifier; a binding check compares them.
    pub type_id: ObjectId,
    pub modifier: i32,
    /// Values of this type survive a text round trip exactly, so it can identify a row.
    pub lossless: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Relation {
    pub id: ObjectId,
    pub schema: String,
    pub table: String,
    pub primary_key: Vec<i16>,
    pub attributes: Vec<Attribute>,
    pub descendant_safe: bool,
    pub partitioned: bool,
}

impl Relation {
    pub fn lossless_key(&self) -> bool {
        self.primary_key
            .iter()
            .all(|n| self.attributes.iter().any(|a| a.number == *n && a.lossless))
    }
}

#[derive(Clone, Debug)]
pub struct ForeignReference {
    pub source_column: String,
    pub schema: String,
    pub table: String,
    pub column: String,
    pub partitioned: bool,
    pub lossless: bool,
}

#[derive(Clone, Debug)]
pub struct ResultOrigin {
    pub relation: Relation,
    pub output: Vec<Option<i16>>,
    pub labels: Vec<String>,
    pub foreign_keys: Vec<ForeignReference>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MutationKind {
    Update,
    Delete,
}

/// One row mutation. `None` values are SQL NULL.
#[derive(Debug, Clone, serde::Deserialize)]
pub struct RowMutation {
    pub kind: MutationKind,
    #[serde(default)]
    pub set: Vec<(String, Option<String>)>,
    pub pk: Vec<(String, Option<String>)>,
}

#[derive(Debug, serde::Serialize)]
pub struct MutationReport {
    pub updated: usize,
    pub deleted: usize,
}

/// A driver's opaque proof of what one bound write targets; only that driver can inspect it.
pub type Binding = Arc<dyn Any + Send + Sync>;

/// Checks a binding on another session before its write runs; `false` aborts the write.
pub type Confirm = Arc<dyn Fn(Binding) -> BoxFuture<'static, Result<bool, Error>> + Send + Sync>;

pub struct MutationRequest {
    pub expected: Relation,
    /// The table column number behind each result column.
    pub mapped: Vec<Option<i16>>,
    /// The relation name the edited statement reads now.
    pub current_relation: String,
    pub mutations: Vec<RowMutation>,
    pub confirm: Confirm,
}

pub trait Edit {
    /// Whether `name` currently resolves to the relation `id`.
    fn relation_matches<'a>(
        &'a self,
        _name: &'a str,
        _id: &'a ObjectId,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        unsupported("Edit target checks")
    }

    /// Whether `binding` still matches a fresh catalog snapshot.
    fn binding_current<'a>(&'a self, _binding: &'a Binding) -> BoxFuture<'a, Result<bool, Error>> {
        unsupported("Edit verification")
    }

    /// Applies every mutation in one transaction, or none.
    fn apply_mutations(
        self: Box<Self>,
        _cancel: watch::Receiver<bool>,
        _timeout_ms: Option<u32>,
        _request: MutationRequest,
    ) -> BoxFuture<'static, WriteOutcome<MutationReport>> {
        unsupported_write("Editing rows")
    }
}
