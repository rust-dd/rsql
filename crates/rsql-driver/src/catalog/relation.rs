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
    pub oid: u32,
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
    pub relation_oid: u32,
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
    pub type_oid: u32,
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
    pub oid: u32,
    pub schema: String,
    pub name: String,
    pub preserve_explicitly: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstraintIdentity {
    pub oid: u32,
    pub relation_oid: u32,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKeyPair {
    pub source: AttributeIdentity,
    pub target: AttributeIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ForeignKeyMetadata {
    /// The target index PostgreSQL selected to enforce this reference (pg_constraint.conindid).
    pub referenced_index_oid: u32,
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
    pub backing_index_oid: Option<u32>,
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
    pub oid: u32,
    pub relation_oid: u32,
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
    pub namespace_oid: u32,
    pub relation: RelationIdentity,
    pub columns: Vec<ColumnMetadata>,
    pub constraints: Vec<ConstraintMetadata>,
    pub indexes: Vec<IndexMetadata>,
}
