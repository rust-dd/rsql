use crate::object::ObjectId;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RelationKind {
    Table,
    PartitionedTable,
    ForeignTable,
    View,
    MaterializedView,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RelationIdentity {
    pub id: ObjectId,
    pub schema: String,
    pub name: String,
    pub kind: RelationKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RelationSummary {
    pub identity: RelationIdentity,
    pub size: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttributeIdentity {
    pub relation_id: ObjectId,
    pub number: i16,
    pub name: String,
}

pub struct VisibleColumn {
    pub number: i16,
    pub name: String,
    pub formatted_type: String,
    pub nullable: bool,
    pub default_value: Option<String>,
    pub generation_expression: Option<String>,
    pub identity_generation: Option<String>,
    pub primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnMetadata {
    pub identity: AttributeIdentity,
    pub type_id: ObjectId,
    pub type_modifier: i32,
    pub formatted_type: String,
    pub nullable: bool,
    pub local_not_null: bool,
    pub domain_not_null: bool,
    pub collation: Option<ColumnCollation>,
    pub default_value: Option<String>,
    pub identity_generation: String,
    pub generated: String,
    pub generation_expression: Option<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ColumnCollation {
    pub id: ObjectId,
    pub schema: String,
    pub name: String,
    pub preserve_explicitly: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstraintIdentity {
    pub id: ObjectId,
    pub relation_id: ObjectId,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKeyPair {
    pub source: AttributeIdentity,
    pub target: AttributeIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKeyMetadata {
    /// The index the server selected to enforce this reference.
    pub referenced_index_id: ObjectId,
    pub target: RelationIdentity,
    pub columns: Vec<ForeignKeyPair>,
    pub on_update: String,
    pub on_delete: String,
    pub match_type: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstraintMetadata {
    pub identity: ConstraintIdentity,
    pub kind: String,
    /// Declared attribute keys only; expression keys remain in the definition and backing index.
    pub columns: Vec<AttributeIdentity>,
    pub definition: String,
    pub backing_index_id: Option<ObjectId>,
    pub foreign_key: Option<ForeignKeyMetadata>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub position: i64,
    pub column: Option<AttributeIdentity>,
    pub included: bool,
    pub definition: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexMetadata {
    pub id: ObjectId,
    pub relation_id: ObjectId,
    pub name: String,
    pub unique: bool,
    pub primary: bool,
    pub valid: bool,
    pub method: String,
    pub definition: String,
    pub predicate: Option<String>,
    pub constraint: Option<ConstraintIdentity>,
    pub entries: Vec<IndexEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructureMetadata {
    pub namespace_id: ObjectId,
    pub relation: RelationIdentity,
    pub columns: Vec<ColumnMetadata>,
    pub constraints: Vec<ConstraintMetadata>,
    pub indexes: Vec<IndexMetadata>,
}
