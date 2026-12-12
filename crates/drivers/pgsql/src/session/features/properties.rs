use futures_util::future::BoxFuture;
use rsql_driver::{
    catalog::{relation::RelationKind, routine::RoutineIdentity},
    properties::{Measurements, ObjectStats, Properties, RelatedForeignKey},
};

use super::super::PgSession;
use crate::Error;
use crate::postgres::{
    ddl_generation::generate_full_ddl,
    metadata_views_functions::{
        generate_routine_ddl, load_matview_info, load_routine_info, load_view_info,
    },
    statistics_activity::{load_related_fk_details, load_table_measurements},
};

impl Properties for PgSession {
    fn load_view_info<'a>(
        &'a self,
        schema: &'a str,
        view: &'a str,
    ) -> BoxFuture<'a, Result<ObjectStats, Error>> {
        Box::pin(load_view_info(self.client(), schema, view))
    }

    fn load_matview_info<'a>(
        &'a self,
        schema: &'a str,
        matview: &'a str,
    ) -> BoxFuture<'a, Result<ObjectStats, Error>> {
        Box::pin(load_matview_info(self.client(), schema, matview))
    }

    fn load_table_measurements<'a>(
        &'a self,
        schema: &'a str,
        table: &'a str,
    ) -> BoxFuture<'a, Result<Measurements, Error>> {
        Box::pin(load_table_measurements(self.client(), schema, table))
    }

    fn load_routine_info<'a>(
        &'a self,
        routine: &'a RoutineIdentity,
    ) -> BoxFuture<'a, Result<ObjectStats, Error>> {
        Box::pin(load_routine_info(self.client(), routine))
    }

    fn load_related_foreign_keys<'a>(
        &'a self,
        schema: &'a str,
        table: &'a str,
        incoming: bool,
    ) -> BoxFuture<'a, Result<Vec<RelatedForeignKey>, Error>> {
        Box::pin(load_related_fk_details(
            self.client(),
            schema,
            table,
            incoming,
        ))
    }

    fn generate_relation_ddl<'a>(
        &'a self,
        schema: &'a str,
        name: &'a str,
        kind: RelationKind,
    ) -> BoxFuture<'a, Result<String, Error>> {
        let kind = match kind {
            RelationKind::View => "view",
            RelationKind::MaterializedView => "matview",
            _ => "table",
        };
        Box::pin(generate_full_ddl(self.client(), schema, name, kind))
    }

    fn generate_routine_ddl<'a>(
        &'a self,
        routine: &'a RoutineIdentity,
    ) -> BoxFuture<'a, Result<String, Error>> {
        Box::pin(generate_routine_ddl(self.client(), routine))
    }
}
