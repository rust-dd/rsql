use super::{CsvRows, ImportTable};
use crate::error::{Error, error_chain};
use crate::postgres::text_param::TextParam;
use futures_util::{TryStreamExt, pin_mut};
use tokio_postgres::{
    Statement, Transaction,
    types::{ToSql, Type},
};

pub async fn import_bound_csv<F: Future<Output = Result<(), Error>> + Send>(
    tx: &Transaction<'_>,
    rows: &mut CsvRows,
    target: &ImportTable,
    mapping: &[(usize, String)],
    confirm: impl Fn() -> F + Send + Sync,
) -> Result<usize, Error> {
    if rows
        .width()
        .is_some_and(|width| mapping.iter().any(|(i, _)| *i >= width))
    {
        return Err(Error::QueryFailed(
            "CSV mapping is outside the preview headers".into(),
        ));
    }
    let columns = target.mapped_columns(mapping)?;
    target.lock_current(tx).await?;
    let statement = super::import_input::prepare_native_insert(tx, target, &columns).await?;
    import_insert(tx, rows, &statement, mapping, Some(confirm)).await
}

pub(super) async fn import_insert<F: Future<Output = Result<(), Error>> + Send>(
    client: &Transaction<'_>,
    rows: &mut CsvRows,
    statement: &Statement,
    column_mapping: &[(usize, String)],
    confirm: Option<impl Fn() -> F + Send + Sync>,
) -> Result<usize, Error> {
    let mut imported = 0usize;
    let mut position = 0;
    while let Some(record) = rows.next().await? {
        position += 1;
        // An absent or empty field becomes NULL rather than an empty string,
        // which is what a numeric or date column needs and what an empty CSV
        // field conventionally means.
        let values = column_mapping
            .iter()
            .map(|(idx, _)| TextParam(record.get(*idx).filter(|value| !value.is_empty())))
            .collect::<Vec<_>>();
        let params = values
            .iter()
            .zip(statement.params())
            .map(|(value, ty)| {
                if *ty == Type::TEXT {
                    &value.0 as &(dyn ToSql + Sync)
                } else {
                    value
                }
            })
            .collect::<Vec<_>>();
        let row_error = |e: tokio_postgres::Error| {
            Error::QueryFailed(format!(
                "Import failed at row {position}: {}",
                error_chain(&e)
            ))
        };
        let result = if let Some(probe) = &confirm {
            let portal = client.bind(statement, &params).await.map_err(&row_error)?;
            probe().await?;
            async {
                let result = client.query_portal_raw(&portal, 0).await?;
                pin_mut!(result);
                while result.as_mut().try_next().await?.is_some() {}
                Ok::<_, tokio_postgres::Error>(result.rows_affected().unwrap_or(0) as usize)
            }
            .await
        } else {
            client.execute(statement, &params).await.map(|_| 1)
        };
        imported += result.map_err(row_error)?;
    }

    Ok(imported)
}
