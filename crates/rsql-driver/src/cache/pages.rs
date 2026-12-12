use std::sync::Arc;
use std::time::Instant;

use super::{MemoryBudget, PackedPage, VirtualCache};
use crate::Error;

pub const MAX_VIRTUAL_ROWS: usize = 1_000_000;

pub struct PageAccumulator {
    pub columns: Vec<String>,
    pub pages: Vec<Arc<PackedPage>>,
    current: PackedPage,
    rows_in_page: usize,
    pub total_rows: usize,
}

impl PageAccumulator {
    pub fn new(budget: Arc<MemoryBudget>) -> Self {
        Self {
            columns: Vec::new(),
            pages: Vec::new(),
            current: PackedPage::new(budget),
            rows_in_page: 0,
            total_rows: 0,
        }
    }

    pub fn push<'a>(
        &mut self,
        cells: impl Iterator<Item = Option<&'a str>> + Clone,
        page_size: usize,
        budget: &Arc<MemoryBudget>,
    ) -> bool {
        if self.total_rows >= MAX_VIRTUAL_ROWS {
            return false;
        }
        if self.rows_in_page == page_size {
            self.flush(budget);
        }
        if !self.current.push(cells, self.rows_in_page > 0) {
            return false;
        }
        self.rows_in_page += 1;
        self.total_rows += 1;
        true
    }

    pub fn flush(&mut self, budget: &Arc<MemoryBudget>) {
        if self.rows_in_page > 0 {
            let page = std::mem::replace(&mut self.current, PackedPage::new(Arc::clone(budget)));
            self.pages.push(Arc::new(page));
            self.rows_in_page = 0;
        }
    }

    pub fn has_rowset(&self) -> bool {
        !self.columns.is_empty()
    }
}

pub async fn fetch_virtual_page(
    cache: &tokio::sync::Mutex<VirtualCache>,
    query_id: &str,
    _col_count: usize,
    offset: usize,
    _limit: usize,
) -> Result<String, Error> {
    Ok(shared_virtual_page(cache, query_id, offset)
        .await?
        .map(|p| p.as_ref().to_owned())
        .unwrap_or_default())
}

/// The backend reservation stays alive while a consumer reads this immutable page.
pub struct SharedPage(Arc<PackedPage>);
impl AsRef<str> for SharedPage {
    fn as_ref(&self) -> &str {
        &self.0.data
    }
}

pub async fn shared_virtual_page(
    cache: &tokio::sync::Mutex<VirtualCache>,
    query_id: &str,
    offset: usize,
) -> Result<Option<SharedPage>, Error> {
    let page = {
        let mut cache = cache.lock().await;
        cache.ensure_open()?;
        let live = cache.contains_live(query_id);
        let entry = cache
            .entries
            .get_mut(query_id)
            .filter(|_| live)
            .ok_or_else(|| {
                Error::QueryFailed(
                    "This result has expired. Run the query again to reload it.".into(),
                )
            })?;
        entry.accessed = Instant::now();
        entry.pages.get(offset / entry.page_size).cloned()
    };
    Ok(page.map(SharedPage))
}

pub async fn close_virtual(
    cache: &tokio::sync::Mutex<VirtualCache>,
    query_id: &str,
) -> Result<(), Error> {
    let removed = cache.lock().await.entries.remove(query_id);
    drop(removed);
    Ok(())
}
