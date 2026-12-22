//! PostgreSQL identifier quoting and the catalog's draft statements.

use rsql_driver::dialect::{Dialect, Draft, SqlFamily};
use rsql_driver::object::ObjectId;
use rsql_driver::object::{ObjectKind, ObjectRef};
use rsql_driver::sql::Syntax;

use crate::mutation::quote_ident;

pub struct PgDialect;

pub static DIALECT: PgDialect = PgDialect;

pub const SYNTAX: Syntax = SqlFamily::Postgres.syntax();

fn literal(value: &str) -> String {
    format!("E'{}'", value.replace('\\', "\\\\").replace('\'', "''"))
}

impl Dialect for PgDialect {
    fn family(&self) -> SqlFamily {
        SqlFamily::Postgres
    }

    fn quote_ident(&self, name: &str) -> String {
        quote_ident(name)
    }

    fn draft(&self, draft: Draft, object: &ObjectRef) -> Option<String> {
        let name = || self.qualified(&object.schema, &object.name);
        Some(match draft {
            Draft::Select => format!("SELECT * FROM {} LIMIT 100;", name()),
            Draft::Latest => format!("SELECT * FROM {} ORDER BY 1 DESC LIMIT 10;", name()),
            Draft::Count => format!("SELECT COUNT(*) FROM {};", name()),
            Draft::RefreshMaterializedView => format!("REFRESH MATERIALIZED VIEW {};", name()),
            Draft::RoutineDefinition => routine_definition(object),
            Draft::RelationDefinition => relation_definition(object),
        })
    }

    fn use_schema(&self, schema: &str) -> Option<String> {
        Some(format!("SET search_path TO {};", quote_ident(schema)))
    }
}

fn routine_definition(object: &ObjectRef) -> String {
    let Some(identity) = &object.routine_identity else {
        return "-- Routine identity is unavailable; refresh the catalog.".into();
    };
    let schema = literal(&object.schema);
    let name = literal(&object.name);
    let args = identity
        .argument_types
        .iter()
        .map(ObjectId::to_string)
        .collect::<Vec<_>>()
        .join(", ");
    let oid = &identity.id;
    format!(
        "SELECT pg_catalog.pg_get_functiondef(p.oid)\n\
        FROM pg_catalog.pg_proc p\n\
        JOIN pg_catalog.pg_namespace n ON n.oid = p.pronamespace\n\
        WHERE n.nspname = {schema} AND p.proname = {name}\n  \
        AND p.oid = {oid} AND ARRAY(SELECT pg_catalog.unnest(p.proargtypes)) = ARRAY[{args}]::pg_catalog.oid[] AND p.prokind IN ('f','p','w');"
    )
}

fn relation_definition(object: &ObjectRef) -> String {
    let (kind, value) = match object.kind {
        ObjectKind::View => (
            "v",
            "pg_catalog.pg_get_viewdef(c.oid, true) AS view_definition",
        ),
        kind => (
            if kind == ObjectKind::PartitionedTable {
                "p"
            } else {
                "r"
            },
            r#"pg_catalog.format('CREATE TABLE %I.%I (%s);', n.nspname, c.relname,
  COALESCE((SELECT pg_catalog.string_agg(pg_catalog.format('%I %s%s%s',
    a.attname, pg_catalog.format_type(a.atttypid, a.atttypmod),
    CASE WHEN a.attnotnull THEN ' NOT NULL' ELSE '' END,
    COALESCE(' DEFAULT ' || v.column_default, '')),
    ', ' ORDER BY a.attnum)
    FROM pg_catalog.pg_attribute a
    JOIN information_schema.columns v ON v.table_schema = n.nspname AND v.table_name = c.relname AND v.ordinal_position = a.attnum
    WHERE a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped), '')) AS ddl"#,
        ),
    };
    format!(
        "SELECT {value}
FROM pg_catalog.pg_class c
JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
WHERE c.oid = {} AND c.relkind = '{kind}' AND n.nspname = {} AND c.relname = {};",
        object.id,
        literal(&object.schema),
        literal(&object.name)
    )
}
