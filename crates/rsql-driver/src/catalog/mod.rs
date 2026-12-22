pub mod index;
pub mod relation;
pub mod routine;

use futures_util::future::BoxFuture;

use crate::{Error, driver::unsupported, object::ObjectId};
use index::SchemaIndex;
use relation::{
    ConstraintMetadata, IndexMetadata, RelationIdentity, RelationKind, RelationSummary,
    StructureMetadata, VisibleColumn,
};
use routine::{RoutineIdentity, RoutineMetadata};

/// Trigger info: (trigger_name, event, timing)
pub type TriggerDetail = (String, String, String);

/// Rule info: (rule_name, event)
pub type RuleDetail = (String, String);

/// Policy info: (policy_name, permissive, command)
pub type PolicyDetail = (String, String, String);

/// Tablespace info: (name, owner, location); the location is empty for the default one.
pub type TablespaceDetail = (String, String, String);

/// The objects behind the Connections tree and the editor's completion.
pub trait Catalog {
    /// Starts a read-only snapshot so the reads up to `commit_snapshot` see one catalog state.
    fn begin_snapshot(&self) -> BoxFuture<'_, Result<(), Error>> {
        unsupported("Catalog snapshots")
    }

    fn commit_snapshot(&self) -> BoxFuture<'_, Result<(), Error>> {
        unsupported("Catalog snapshots")
    }

    /// User schemas, sorted by name.
    fn load_schemas(&self) -> BoxFuture<'_, Result<Vec<String>, Error>> {
        unsupported("Schemas")
    }

    /// Databases that accept connections, sorted by name.
    fn load_databases(&self) -> BoxFuture<'_, Result<Vec<String>, Error>> {
        unsupported("Databases")
    }

    fn load_tablespaces(&self) -> BoxFuture<'_, Result<Vec<TablespaceDetail>, Error>> {
        unsupported("Tablespaces")
    }

    fn load_schema_index<'a>(
        &'a self,
        _schema: &'a str,
    ) -> BoxFuture<'a, Result<SchemaIndex, Error>> {
        unsupported("Schema index")
    }

    /// Fails when the relation does not exist.
    fn load_relation<'a>(
        &'a self,
        _schema: &'a str,
        _name: &'a str,
    ) -> BoxFuture<'a, Result<RelationIdentity, Error>> {
        unsupported("Relations")
    }

    /// Relations of the given kinds; without `include_size` every size reads "Unavailable".
    fn load_relation_group<'a>(
        &'a self,
        _schema: &'a str,
        _kinds: &'a [RelationKind],
        _include_size: bool,
    ) -> BoxFuture<'a, Result<Vec<RelationSummary>, Error>> {
        unsupported("Relations")
    }

    fn load_routines<'a>(
        &'a self,
        _schema: &'a str,
    ) -> BoxFuture<'a, Result<Vec<RoutineMetadata>, Error>> {
        unsupported("Routines")
    }

    /// Revalidates the routine; fails when its identity changed.
    fn resolve_routine<'a>(
        &'a self,
        _routine: &'a RoutineIdentity,
    ) -> BoxFuture<'a, Result<RoutineMetadata, Error>> {
        unsupported("Routines")
    }

    /// Whether the current user holds the relation owner's privileges.
    fn owns_relation<'a>(&'a self, _id: &'a ObjectId) -> BoxFuture<'a, Result<bool, Error>> {
        unsupported("Relation ownership")
    }

    /// False when grants hide any of the relation's columns.
    fn all_columns_visible<'a>(&'a self, _id: &'a ObjectId) -> BoxFuture<'a, Result<bool, Error>> {
        unsupported("Column visibility")
    }

    /// The complete structure baseline, including columns hidden from the current user.
    fn load_structure<'a>(
        &'a self,
        _schema: &'a str,
        _table: &'a str,
    ) -> BoxFuture<'a, Result<StructureMetadata, Error>> {
        unsupported("Table structure")
    }

    fn load_visible_columns<'a>(
        &'a self,
        _schema: &'a str,
        _table: &'a str,
    ) -> BoxFuture<'a, Result<Vec<VisibleColumn>, Error>> {
        unsupported("Columns")
    }

    fn load_indexes<'a>(
        &'a self,
        _schema: &'a str,
        _table: &'a str,
    ) -> BoxFuture<'a, Result<Vec<IndexMetadata>, Error>> {
        unsupported("Indexes")
    }

    fn load_constraints<'a>(
        &'a self,
        _schema: &'a str,
        _table: &'a str,
    ) -> BoxFuture<'a, Result<Vec<ConstraintMetadata>, Error>> {
        unsupported("Constraints")
    }

    fn load_triggers<'a>(
        &'a self,
        _schema: &'a str,
        _table: &'a str,
    ) -> BoxFuture<'a, Result<Vec<TriggerDetail>, Error>> {
        unsupported("Triggers")
    }

    fn load_rules<'a>(
        &'a self,
        _schema: &'a str,
        _table: &'a str,
    ) -> BoxFuture<'a, Result<Vec<RuleDetail>, Error>> {
        unsupported("Rules")
    }

    fn load_policies<'a>(
        &'a self,
        _schema: &'a str,
        _table: &'a str,
    ) -> BoxFuture<'a, Result<Vec<PolicyDetail>, Error>> {
        unsupported("Policies")
    }
}
