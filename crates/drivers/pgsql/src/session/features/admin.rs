use futures_util::future::BoxFuture;
use rsql_driver::admin::{Admin, DbGrant, EnumType, PgRole, TableGrant};

use super::super::PgSession;
use crate::Error;
use crate::postgres::{
    extensions::{
        load_available_extensions, load_enum_type_details, load_extensions, load_pg_settings,
    },
    roles_schema_objects::{load_database_grants, load_roles, load_table_grants},
};

impl Admin for PgSession {
    fn load_roles(&self) -> BoxFuture<'_, Result<Vec<PgRole>, Error>> {
        Box::pin(load_roles(self.client()))
    }

    fn load_extensions(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        Box::pin(load_extensions(self.client()))
    }

    fn load_available_extensions(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        Box::pin(load_available_extensions(self.client()))
    }

    fn load_enum_types(&self) -> BoxFuture<'_, Result<Vec<EnumType>, Error>> {
        Box::pin(load_enum_type_details(self.client()))
    }

    fn load_settings(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        Box::pin(load_pg_settings(self.client()))
    }

    fn load_database_grants<'a>(
        &'a self,
        role: &'a str,
    ) -> BoxFuture<'a, Result<Vec<DbGrant>, Error>> {
        Box::pin(load_database_grants(self.client(), role))
    }

    fn load_table_grants<'a>(
        &'a self,
        role: &'a str,
    ) -> BoxFuture<'a, Result<Vec<TableGrant>, Error>> {
        Box::pin(load_table_grants(self.client(), role))
    }
}
