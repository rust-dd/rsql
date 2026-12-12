//! The editor's SQL parser and formatter for a driver's language family.

use rsql_core::dialect::SqlFamily;
use sqlparser::dialect::{
    Dialect, GenericDialect, MsSqlDialect, MySqlDialect, PostgreSqlDialect, SQLiteDialect,
};

const FAMILIES: [SqlFamily; 5] = [
    SqlFamily::Postgres,
    SqlFamily::MySql,
    SqlFamily::Sqlite,
    SqlFamily::MsSql,
    SqlFamily::Generic,
];

pub fn parser(family: SqlFamily) -> Box<dyn Dialect> {
    match family {
        SqlFamily::Postgres => Box::new(PostgreSqlDialect {}),
        SqlFamily::MySql => Box::new(MySqlDialect {}),
        SqlFamily::Sqlite => Box::new(SQLiteDialect {}),
        SqlFamily::MsSql => Box::new(MsSqlDialect {}),
        SqlFamily::Generic => Box::new(GenericDialect),
    }
}

pub fn formatter(family: SqlFamily) -> sqlformat::Dialect {
    match family {
        SqlFamily::Postgres => sqlformat::Dialect::PostgreSql,
        SqlFamily::MsSql => sqlformat::Dialect::SQLServer,
        SqlFamily::MySql | SqlFamily::Sqlite | SqlFamily::Generic => sqlformat::Dialect::Generic,
    }
}

/// The name that carries `family` to the formatter process.
pub fn name(family: SqlFamily) -> &'static str {
    match family {
        SqlFamily::Postgres => "postgres",
        SqlFamily::MySql => "mysql",
        SqlFamily::Sqlite => "sqlite",
        SqlFamily::MsSql => "mssql",
        SqlFamily::Generic => "generic",
    }
}

pub fn named(text: &str) -> Option<SqlFamily> {
    FAMILIES.into_iter().find(|family| name(*family) == text)
}
