//! A schema's relations, columns and functions, loaded once for the editor's language features.

use serde::Serialize;

use super::{relation::RelationIdentity, routine::RoutineIdentity};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum RelationKind {
    Table,
    View,
    MaterializedView,
}

#[derive(Debug, Clone, Serialize)]
pub struct IndexedColumn {
    pub name: String,
    pub data_type: String,
    pub nullable: bool,
    pub default_value: Option<String>,
    pub is_primary_key: bool,
    /// Target of a single-column foreign key: (schema, table, column).
    pub references: Option<(String, String, String)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct IndexedRelation {
    #[serde(skip)]
    pub identity: Option<RelationIdentity>,
    pub name: String,
    pub kind: RelationKind,
    pub comment: Option<String>,
    pub columns: Vec<IndexedColumn>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoutineKind {
    Function,
    Aggregate,
    Window,
}

#[derive(Debug, Clone, Serialize)]
pub struct IndexedFunction {
    pub name: String,
    #[serde(skip)]
    pub kind: RoutineKind,
    #[serde(skip)]
    pub identity: Option<RoutineIdentity>,
    pub signature: String,
    pub return_type: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct SchemaIndex {
    pub schema: String,
    pub relations: Vec<IndexedRelation>,
    pub functions: Vec<IndexedFunction>,
    /// Columns were omitted because the schema exceeds the driver's column cap.
    pub truncated: bool,
}
