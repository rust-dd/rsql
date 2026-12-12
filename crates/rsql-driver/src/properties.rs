use futures_util::future::BoxFuture;

use crate::{
    Error,
    catalog::{
        relation::{RelationIdentity, RelationKind},
        routine::RoutineIdentity,
    },
    driver::unsupported,
};

/// Property name and value pairs.
pub type ObjectStats = Vec<(String, String)>;

/// Statistic name and value pairs; a value is None when the server has not recorded it.
pub type Measurements = Vec<(String, Option<String>)>;

/// FK detail: (constraint_name, source_schema, source_table, source_column, target_schema, target_table, target_column, on_update, on_delete)
pub type FKDetail = (
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
    String,
);

/// One key column pair of a foreign key, with the relation on the other side.
pub struct RelatedForeignKey {
    pub detail: FKDetail,
    pub related: RelationIdentity,
}

/// The reads behind an object's Properties dialog.
pub trait Properties {
    /// is_updatable, check_option and definition; empty when the view is gone.
    fn load_view_info<'a>(
        &'a self,
        _schema: &'a str,
        _view: &'a str,
    ) -> BoxFuture<'a, Result<ObjectStats, Error>> {
        unsupported("View properties")
    }

    /// row_estimate, total_size, is_populated and definition; empty when the view is gone.
    fn load_matview_info<'a>(
        &'a self,
        _schema: &'a str,
        _matview: &'a str,
    ) -> BoxFuture<'a, Result<ObjectStats, Error>> {
        unsupported("Materialized view properties")
    }

    /// Size and maintenance statistics.
    fn load_table_measurements<'a>(
        &'a self,
        _schema: &'a str,
        _table: &'a str,
    ) -> BoxFuture<'a, Result<Measurements, Error>> {
        unsupported("Table properties")
    }

    /// Fails when the routine's identity changed.
    fn load_routine_info<'a>(
        &'a self,
        _routine: &'a RoutineIdentity,
    ) -> BoxFuture<'a, Result<ObjectStats, Error>> {
        unsupported("Routine properties")
    }

    /// Keys referencing the table when `incoming`, else the table's own, ordered by constraint.
    fn load_related_foreign_keys<'a>(
        &'a self,
        _schema: &'a str,
        _table: &'a str,
        _incoming: bool,
    ) -> BoxFuture<'a, Result<Vec<RelatedForeignKey>, Error>> {
        unsupported("Foreign keys")
    }

    /// External dependencies must already exist when the definition is replayed.
    fn generate_relation_ddl<'a>(
        &'a self,
        _schema: &'a str,
        _name: &'a str,
        _kind: RelationKind,
    ) -> BoxFuture<'a, Result<String, Error>> {
        unsupported("DDL")
    }

    /// Fails when the routine's identity changed.
    fn generate_routine_ddl<'a>(
        &'a self,
        _routine: &'a RoutineIdentity,
    ) -> BoxFuture<'a, Result<String, Error>> {
        unsupported("Routine DDL")
    }
}
