use std::sync::Arc;

use futures_util::future::BoxFuture;
use rsql_driver::edit::Binding;
use rsql_driver::import::{Import, ImportColumnInfo, ImportRequest, ImportTarget};
use rsql_driver::write::WriteOutcome;
use tokio::sync::watch;

use super::super::{PgSession, run_write};
use crate::Error;
use crate::postgres::roles_schema_objects::{ImportTable, import_bound_csv};

fn table(binding: &Binding) -> Result<&ImportTable, Error> {
    binding
        .downcast_ref::<ImportTable>()
        .ok_or_else(|| Error::QueryFailed("Not a PostgreSQL import target".into()))
}

impl Import for PgSession {
    fn load_import_target<'a>(
        &'a self,
        schema: &'a str,
        name: &'a str,
    ) -> BoxFuture<'a, Result<ImportTarget, Error>> {
        Box::pin(async move {
            let table = ImportTable::load(self.client(), schema, name).await?;
            Ok(ImportTarget {
                schema: table.schema.clone(),
                name: table.name.clone(),
                relation_id: table.relation_oid().into(),
                columns: table
                    .columns
                    .iter()
                    .map(|c| ImportColumnInfo {
                        name: c.name.clone(),
                    })
                    .collect::<Vec<_>>(),
                binding: Arc::new(table),
            })
        })
    }

    fn check_import_binding<'a>(
        &'a self,
        binding: &'a Binding,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move { table(binding)?.check_binding(self.client()).await })
    }

    fn import_csv(
        self: Box<Self>,
        cancel: watch::Receiver<bool>,
        timeout_ms: Option<u32>,
        request: ImportRequest,
    ) -> BoxFuture<'static, WriteOutcome<usize>> {
        Box::pin(async move {
            let mut cancel = cancel;
            let ImportRequest {
                mut rows,
                target,
                mapping,
                confirm,
            } = request;
            run_write(self, &mut cancel, timeout_ms, async |tx, _notices| {
                import_bound_csv(tx, &mut rows, table(&target.binding)?, &mapping, || {
                    confirm()
                })
                .await
            })
            .await
        })
    }
}
