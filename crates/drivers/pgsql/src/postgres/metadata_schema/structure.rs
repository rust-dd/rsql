pub use rsql_driver::catalog::relation::{
    AttributeIdentity, ColumnCollation, ColumnMetadata, ConstraintIdentity, ConstraintMetadata,
    ForeignKeyMetadata, ForeignKeyPair, IndexEntry, IndexMetadata, RelationIdentity, RelationKind,
    RelationSummary, StructureMetadata,
};
use tokio_postgres::Client;

use crate::error::{Error, query_failed};

pub(crate) fn relation_kind(value: &str) -> Result<RelationKind, Error> {
    match value {
        "r" => Ok(RelationKind::Table),
        "p" => Ok(RelationKind::PartitionedTable),
        "f" => Ok(RelationKind::ForeignTable),
        "v" => Ok(RelationKind::View),
        "m" => Ok(RelationKind::MaterializedView),
        other => Err(Error::QueryFailed(format!(
            "Unsupported relation kind: {other}"
        ))),
    }
}

/// The `pg_class.relkind` value that `relation_kind` reads back as `kind`.
pub(crate) fn relkind(kind: RelationKind) -> &'static str {
    match kind {
        RelationKind::Table => "r",
        RelationKind::PartitionedTable => "p",
        RelationKind::ForeignTable => "f",
        RelationKind::View => "v",
        RelationKind::MaterializedView => "m",
    }
}

pub async fn load_relation(
    client: &Client,
    schema: &str,
    name: &str,
) -> Result<RelationIdentity, Error> {
    Ok(relation_and_namespace(client, schema, name).await?.0)
}

pub(crate) async fn relation_and_namespace(
    client: &Client,
    schema: &str,
    name: &str,
) -> Result<(RelationIdentity, u32), Error> {
    let row = client
        .query_opt(
            "SELECT c.oid, c.relkind::text, n.oid FROM pg_catalog.pg_class c
         JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname = $1 AND c.relname = $2",
            &[&schema, &name],
        )
        .await
        .map_err(query_failed)?
        .ok_or_else(|| Error::QueryFailed(format!("Relation not found: {schema}.{name}")))?;
    Ok((
        RelationIdentity {
            id: row.get::<_, u32>(0).into(),
            schema: schema.into(),
            name: name.into(),
            kind: relation_kind(row.get(1))?,
        },
        row.get(2),
    ))
}

pub async fn load_structure(
    client: &Client,
    schema: &str,
    table: &str,
) -> Result<StructureMetadata, Error> {
    let (relation, namespace_oid) = relation_and_namespace(client, schema, table).await?;
    Ok(StructureMetadata {
        relation,
        namespace_id: namespace_oid.into(),
        columns: load_columns_typed(client, schema, table).await?,
        constraints: super::load_constraints_typed(client, schema, table).await?,
        indexes: super::load_indexes_typed(client, schema, table).await?,
    })
}

pub async fn load_columns_typed(
    client: &Client,
    schema: &str,
    table: &str,
) -> Result<Vec<ColumnMetadata>, Error> {
    let rows = client
        .query(
            concat!("SELECT c.oid, a.attnum, a.attname::text, a.atttypid, a.atttypmod,
                pg_catalog.format_type(a.atttypid, a.atttypmod), a.attnotnull,
                CASE WHEN a.attgenerated = '' THEN pg_catalog.pg_get_expr(d.adbin, d.adrelid) END, a.attidentity::text,
                a.attgenerated::text, pg_catalog.col_description(c.oid, a.attnum),
                CASE WHEN a.attgenerated <> '' THEN pg_catalog.pg_get_expr(d.adbin, d.adrelid) END,
                ", include_str!("domain_not_null.sql"), ", coll.oid, cn.nspname::text, coll.collname::text,
                a.attcollation <> t.typcollation OR coll.oid <> 'pg_catalog.\"default\"'::pg_catalog.regcollation
         FROM pg_catalog.pg_class c
         JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
         JOIN pg_catalog.pg_attribute a ON a.attrelid = c.oid
         JOIN pg_catalog.pg_type t ON t.oid = a.atttypid
         LEFT JOIN pg_catalog.pg_collation coll ON coll.oid = a.attcollation
         LEFT JOIN pg_catalog.pg_namespace cn ON cn.oid = coll.collnamespace
         LEFT JOIN pg_catalog.pg_attrdef d ON d.adrelid = c.oid AND d.adnum = a.attnum
         WHERE n.nspname = $1 AND c.relname = $2 AND a.attnum > 0 AND NOT a.attisdropped
         ORDER BY a.attnum"),
            &[&schema, &table],
        )
        .await
        .map_err(query_failed)?;
    Ok(rows
        .iter()
        .map(|r| ColumnMetadata {
            identity: AttributeIdentity {
                relation_id: r.get::<_, u32>(0).into(),
                number: r.get(1),
                name: r.get(2),
            },
            type_id: r.get::<_, u32>(3).into(),
            type_modifier: r.get(4),
            formatted_type: r.get(5),
            nullable: super::nullable(r.get(6), r.get(12)),
            local_not_null: r.get(6),
            domain_not_null: r.get(12),
            collation: r.get::<_, Option<u32>>(13).map(|oid| ColumnCollation {
                id: oid.into(),
                schema: r.get(14),
                name: r.get(15),
                preserve_explicitly: r.get(16),
            }),
            default_value: r.get(7),
            identity_generation: r.get(8),
            generated: r.get(9),
            generation_expression: r.get(11),
            comment: r.get(10),
        })
        .collect())
}

pub async fn load_relation_group(
    client: &Client,
    schema: &str,
    kinds: &[&str],
    include_size: bool,
) -> Result<Vec<RelationSummary>, Error> {
    let rows = client.query(
        "SELECT c.oid, c.relname::text, c.relkind::text, CASE WHEN $3 THEN pg_catalog.pg_size_pretty(pg_catalog.pg_total_relation_size(c.oid)) END
         FROM pg_catalog.pg_class c JOIN pg_catalog.pg_namespace n ON n.oid = c.relnamespace
         WHERE n.nspname = $1 AND c.relkind::text = ANY($2::text[]) AND (
             (c.relkind IN ('r','p','f') AND EXISTS (SELECT 1 FROM information_schema.tables visible
                 WHERE visible.table_schema = n.nspname AND visible.table_name = c.relname))
             OR (c.relkind = 'v' AND EXISTS (SELECT 1 FROM information_schema.views visible
                 WHERE visible.table_schema = n.nspname AND visible.table_name = c.relname))
             OR c.relkind = 'm') ORDER BY c.relname, c.oid", &[&schema, &kinds, &include_size]
    ).await.map_err(query_failed)?;
    rows.iter()
        .map(|r| {
            Ok(RelationSummary {
                identity: RelationIdentity {
                    id: r.get::<_, u32>(0).into(),
                    schema: schema.into(),
                    name: r.get(1),
                    kind: relation_kind(r.get(2))?,
                },
                size: r
                    .get::<_, Option<String>>(3)
                    .unwrap_or_else(|| "Unavailable".into()),
            })
        })
        .collect()
}
