use futures_util::future::BoxFuture;

use crate::{Error, driver::unsupported};

#[derive(Debug, Clone, serde::Serialize)]
pub struct PgRole {
    pub name: String,
    pub superuser: bool,
    pub create_db: bool,
    pub create_role: bool,
    pub login: bool,
    pub replication: bool,
    pub bypass_rls: bool,
    pub conn_limit: i32,
    pub valid_until: String,
    pub member_of: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct TableGrant {
    pub schema: String,
    pub table: String,
    pub grantee: String,
    pub privileges: Vec<String>,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DbGrant {
    pub database: String,
    pub privilege: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnumType {
    pub schema: String,
    pub name: String,
    pub labels: Vec<String>,
}

/// The reads behind the Administration panel; text rows list their cells in the order given.
pub trait Admin {
    fn load_roles(&self) -> BoxFuture<'_, Result<Vec<PgRole>, Error>> {
        unsupported("Roles")
    }

    /// name, installed version, default version, comment, schema.
    fn load_extensions(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        unsupported("Extensions")
    }

    /// name, default version, comment of extensions not yet installed.
    fn load_available_extensions(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        unsupported("Available extensions")
    }

    fn load_enum_types(&self) -> BoxFuture<'_, Result<Vec<EnumType>, Error>> {
        unsupported("Enum types")
    }

    /// name, value, unit, category, description, context, source, boot value, reset value.
    fn load_settings(&self) -> BoxFuture<'_, Result<Vec<Vec<String>>, Error>> {
        unsupported("Server settings")
    }

    fn load_database_grants<'a>(
        &'a self,
        _role: &'a str,
    ) -> BoxFuture<'a, Result<Vec<DbGrant>, Error>> {
        unsupported("Database grants")
    }

    fn load_table_grants<'a>(
        &'a self,
        _role: &'a str,
    ) -> BoxFuture<'a, Result<Vec<TableGrant>, Error>> {
        unsupported("Table grants")
    }
}
