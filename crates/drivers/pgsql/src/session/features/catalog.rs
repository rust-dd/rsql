use crate::oid::Oid;
use futures_util::future::BoxFuture;
use rsql_driver::catalog::{
    Catalog, PolicyDetail, RuleDetail, TablespaceDetail, TriggerDetail,
    index::SchemaIndex,
    relation::{
        ConstraintMetadata, IndexMetadata, RelationIdentity, RelationKind, RelationSummary,
        StructureMetadata, VisibleColumn,
    },
    routine::{RoutineIdentity, RoutineMetadata},
};
use rsql_driver::object::ObjectId;

use super::super::PgSession;
use crate::Error;
use crate::postgres::{
    metadata_schema::{
        SCHEMAS_SQL, all_columns_visible, begin_snapshot, commit_snapshot, load_constraints_typed,
        load_databases, load_indexes_typed, load_policies, load_relation, load_relation_group,
        load_rules, load_schemas, load_structure, load_tablespaces, load_triggers,
        load_visible_columns, owns_relation, relkind,
    },
    metadata_views_functions::{load_routines, resolve_routine},
    schema_index::load_schema_index,
};

impl Catalog for PgSession {
    fn begin_snapshot(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(begin_snapshot(self.client()))
    }

    fn commit_snapshot(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(commit_snapshot(self.client()))
    }

    fn load_schemas(&self) -> BoxFuture<'_, Result<Vec<String>, Error>> {
        Box::pin(load_schemas(self.client(), SCHEMAS_SQL))
    }

    fn load_databases(&self) -> BoxFuture<'_, Result<Vec<String>, Error>> {
        Box::pin(load_databases(self.client()))
    }

    fn load_tablespaces(&self) -> BoxFuture<'_, Result<Vec<TablespaceDetail>, Error>> {
        Box::pin(load_tablespaces(self.client()))
    }

    fn load_schema_index<'a>(
        &'a self,
        schema: &'a str,
    ) -> BoxFuture<'a, Result<SchemaIndex, Error>> {
        Box::pin(load_schema_index(self.client(), schema))
    }

    fn load_relation<'a>(
        &'a self,
        schema: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<RelationIdentity, Error>> {
        Box::pin(load_relation(self.client(), schema, name))
    }

    fn load_relation_group<'a>(
        &'a self,
        schema: &'a str,
        kinds: &'a [RelationKind],
        include_size: bool,
    ) -> BoxFuture<'a, Result<Vec<RelationSummary>, Error>> {
        let kinds = kinds.iter().copied().map(relkind).collect::<Vec<_>>();
        Box::pin(
            async move { load_relation_group(self.client(), schema, &kinds, include_size).await },
        )
    }

    fn load_routines<'a>(
        &'a self,
        schema: &'a str,
    ) -> BoxFuture<'a, Result<Vec<RoutineMetadata>, Error>> {
        Box::pin(load_routines(self.client(), schema))
    }

    fn resolve_routine<'a>(
        &'a self,
        routine: &'a RoutineIdentity,
    ) -> BoxFuture<'a, Result<RoutineMetadata, Error>> {
        Box::pin(resolve_routine(self.client(), routine))
    }

    fn owns_relation<'a>(&'a self, id: &'a ObjectId) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(owns_relation(self.client(), id.oid()))
    }

    fn all_columns_visible<'a>(&'a self, id: &'a ObjectId) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(all_columns_visible(self.client(), id.oid()))
    }

    fn load_structure<'a>(
        &'a self,
        schema: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<StructureMetadata, Error>> {
        Box::pin(load_structure(self.client(), schema, table))
    }

    fn load_visible_columns<'a>(
        &'a self,
        schema: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<Vec<VisibleColumn>, Error>> {
        Box::pin(load_visible_columns(self.client(), schema, table))
    }

    fn load_indexes<'a>(
        &'a self,
        schema: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<Vec<IndexMetadata>, Error>> {
        Box::pin(load_indexes_typed(self.client(), schema, table))
    }

    fn load_constraints<'a>(
        &'a self,
        schema: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<Vec<ConstraintMetadata>, Error>> {
        Box::pin(load_constraints_typed(self.client(), schema, table))
    }

    fn load_triggers<'a>(
        &'a self,
        schema: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<Vec<TriggerDetail>, Error>> {
        Box::pin(load_triggers(self.client(), schema, table))
    }

    fn load_rules<'a>(
        &'a self,
        schema: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<Vec<RuleDetail>, Error>> {
        Box::pin(load_rules(self.client(), schema, table))
    }

    fn load_policies<'a>(
        &'a self,
        schema: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<Vec<PolicyDetail>, Error>> {
        Box::pin(load_policies(self.client(), schema, table))
    }
}
