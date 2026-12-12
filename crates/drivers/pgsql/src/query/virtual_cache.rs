use futures_util::{TryStreamExt, pin_mut};
use std::sync::Arc;
use std::time::Instant;
use tokio_postgres::{Client, SimpleQueryMessage};

use crate::error::{Error, query_failed};

use super::helpers::column_names;
use crate::wire::{ROW_SEP, pack_columns};
use rsql_driver::cache::{CachedQuery, PageAccumulator, VirtualCache, evict_idle};

/// Retains the last rowset within one budget shared by completed and running queries.
/// The limit bounds retained data; it does not impose a server-side row limit.
pub async fn execute_virtual(
    client: &Client,
    cache: &tokio::sync::Mutex<VirtualCache>,
    sql: &str,
    query_id: &str,
    page_size: usize,
) -> Result<(String, usize, String, f32, bool), Error> {
    let start = Instant::now();
    if page_size == 0 {
        return Err(Error::QueryFailed("Page size must be positive".into()));
    }
    evict_idle(cache).await;
    let budget = {
        let cache = cache.lock().await;
        cache.ensure_open()?;
        Arc::clone(&cache.budget)
    };
    let stream = client.simple_query_raw(sql).await.map_err(query_failed)?;
    pin_mut!(stream);
    let mut accum = PageAccumulator::new(Arc::clone(&budget));
    let mut total_affected = 0u64;
    let mut capped = false;

    while let Some(message) = stream.try_next().await.map_err(query_failed)? {
        match message {
            SimpleQueryMessage::RowDescription(columns) => {
                accum = PageAccumulator::new(Arc::clone(&budget));
                accum.columns = column_names(&columns);
                capped = false;
            }
            SimpleQueryMessage::Row(row)
                if !capped
                    && !accum.push((0..row.len()).map(|i| row.get(i)), page_size, &budget) =>
            {
                capped = true;
            }
            SimpleQueryMessage::CommandComplete(n) if !accum.has_rowset() => {
                total_affected += n;
            }
            _ => {}
        }
    }
    accum.flush(&budget);
    let elapsed = start.elapsed().as_millis() as f32;
    if !accum.has_rowset() {
        let fallback = if total_affected > 0 {
            format!("Result{ROW_SEP}{total_affected} rows affected")
        } else {
            String::new()
        };
        return Ok((String::new(), 0, fallback, elapsed, false));
    }
    let columns_packed = pack_columns(&accum.columns);
    let first_page_packed = accum
        .pages
        .first()
        .map(|page| page.data.clone())
        .unwrap_or_default();
    let total_rows = accum.total_rows;
    let old = cache.lock().await.publish(
        query_id.to_string(),
        CachedQuery {
            pages: accum.pages,
            page_size,
            accessed: Instant::now(),
        },
    )?;
    drop(old);
    Ok((
        columns_packed,
        total_rows,
        first_page_packed,
        elapsed,
        capped,
    ))
}
