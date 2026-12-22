use crate::oid::Oid;
use std::collections::HashSet;

use rsql_driver::erd::{ErdEntry, ErdSchema, ErdTable};
use tokio_postgres::Client;

use super::metadata_schema as meta;
use crate::error::{Error, query_failed};

/// Reads the schema's tables in one snapshot; None when it is missing or lacks USAGE.
pub async fn load_erd(
    client: &Client,
    schema: &str,
    check: &(dyn Fn() -> Result<(), String> + Send + Sync),
) -> Result<Option<ErdSchema>, Error> {
    check().map_err(Error::QueryFailed)?;
    client
        .batch_execute("BEGIN ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .await
        .map_err(query_failed)?;
    let row = client.query_opt(
        "SELECT oid FROM pg_catalog.pg_namespace WHERE nspname=$1 AND pg_catalog.has_schema_privilege(oid,'USAGE')",
        &[&schema],
    ).await.map_err(query_failed)?;
    let Some(row) = row else {
        client.batch_execute("COMMIT").await.map_err(query_failed)?;
        return Ok(None);
    };
    let namespace = row.get::<_, u32>(0);
    let copies = client
        .query(
        "SELECT con.oid FROM pg_catalog.pg_constraint con
         JOIN pg_catalog.pg_constraint parent ON parent.oid=con.conparentid AND parent.conrelid=con.conrelid
         JOIN pg_catalog.pg_class source ON source.oid=con.conrelid
         WHERE con.contype='f' AND source.relnamespace=$1",
        &[&namespace],
    )
    .await
    .map_err(query_failed)?;
    let mut internal = HashSet::with_capacity(copies.len());
    for row in copies {
        check().map_err(Error::QueryFailed)?;
        internal.insert(row.get::<_, u32>(0));
    }
    let mut entries = Vec::new();
    let tables = meta::load_relation_group(client, schema, &["r", "p", "f"], false).await?;
    for table in tables {
        check().map_err(Error::QueryFailed)?;
        let relation = table.identity;
        let name = &relation.name;
        let columns = section(client, async {
            meta::load_visible_columns(client, schema, name).await
        })
        .await?;
        check().map_err(Error::QueryFailed)?;
        if columns.as_ref().is_ok_and(Vec::is_empty) {
            let classification = section(client, async {
                meta::all_columns_visible(client, relation.id.oid()).await
            })
            .await?;
            match classification {
                Ok(true) => (),
                Ok(false) => {
                    entries.push(ErdEntry::Hidden {
                        relation,
                        message: "No columns visible with current grants".into(),
                    });
                    continue;
                }
                Err(error) => {
                    entries.push(ErdEntry::Hidden {
                        relation,
                        message: format!("Could not classify the empty column list. {error}"),
                    });
                    continue;
                }
            }
        }
        let constraints =
            section(client, meta::load_constraints_typed(client, schema, name)).await?;
        let constraints = match constraints {
            Ok(rows) => {
                let mut declared = Vec::with_capacity(rows.len());
                for row in rows {
                    check().map_err(Error::QueryFailed)?;
                    if !internal.contains(&row.identity.id.oid()) {
                        declared.push(row);
                    }
                }
                Ok(declared)
            }
            Err(error) => Err(error),
        };
        entries.push(ErdEntry::Table(ErdTable {
            relation,
            columns,
            constraints,
        }));
    }
    client.batch_execute("COMMIT").await.map_err(query_failed)?;
    Ok(Some(ErdSchema {
        id: namespace.into(),
        entries,
    }))
}

// Keep one snapshot across tables even when PostgreSQL aborts an individual statement.
async fn section<T>(
    client: &Client,
    read: impl Future<Output = Result<T, Error>>,
) -> Result<Result<T, String>, Error> {
    client
        .batch_execute("SAVEPOINT erd_section")
        .await
        .map_err(query_failed)?;
    let result = read.await;
    if result.is_err() {
        client
            .batch_execute("ROLLBACK TO erd_section")
            .await
            .map_err(query_failed)?;
    }
    client
        .batch_execute("RELEASE erd_section")
        .await
        .map_err(query_failed)?;
    Ok(result.map_err(|e| e.to_string()))
}
