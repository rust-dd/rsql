use std::any::Any;

use rsql_driver::driver::{Session, cancelled, cleanup};
use rsql_driver::executions::wait_for_cancel;
use rsql_driver::write::WriteOutcome;
use tokio::sync::watch;
use tokio_postgres::Transaction;

#[cfg(feature = "structure")]
use super::notices::NoticeSlot;
use super::{CONNECTION_TIMEOUT, PgSession};
use crate::error::{Error, query_failed};

#[cfg(not(feature = "structure"))]
type NoticeSlot = ();

/// Own one transaction and await the server's COMMIT response even if its pane
/// closes. A lost response is distinguishable from both rollback and cleanup.
pub async fn run_write<T>(
    session: Box<dyn Session>,
    cancel: &mut watch::Receiver<bool>,
    timeout_ms: Option<u32>,
    operation: impl AsyncFnOnce(&Transaction<'_>, &NoticeSlot) -> Result<T, Error>,
) -> WriteOutcome<T> {
    let mut session = match (session as Box<dyn Any>).downcast::<PgSession>() {
        Ok(session) => session,
        Err(_) => {
            return WriteOutcome::Failed(Error::QueryFailed("Not a PostgreSQL session".into()));
        }
    };
    #[cfg(feature = "structure")]
    let notices = session.notices().clone();
    #[cfg(not(feature = "structure"))]
    let notices = ();
    let result = async {
        let client = session.client_mut();
        let tx=tokio::select! { biased;
            _=wait_for_cancel(cancel)=>return Err(cancelled()),
            tx=client.transaction()=>tx.map_err(query_failed)?,
        };
        let value = tokio::select! {biased;
            _ = wait_for_cancel(cancel) => return Err(cancelled()),
            result = async {
                if let Some(timeout_ms) = timeout_ms {
                    tx.batch_execute(&format!("SET LOCAL statement_timeout = {timeout_ms}")).await.map_err(query_failed)?;
                }
                operation(&tx, &notices).await
            } => result?,
        };
        let commit=tx.commit();
        tokio::pin!(commit);
        let response=tokio::select! {
            biased;
            result=&mut commit => result,
            _=wait_for_cancel(cancel) => match tokio::time::timeout(CONNECTION_TIMEOUT,commit).await {
                Ok(result)=>result,
                Err(_)=>return Ok(WriteOutcome::Indeterminate(Error::QueryFailed("Connection closed before COMMIT was confirmed".into()))),
            }
        };
        Ok(match response {
            Ok(())=>WriteOutcome::Committed {value,cleanup_error:None},
            Err(error) if error.as_db_error().is_some_and(|db| {
                use tokio_postgres::error::{Severity, SqlState};
                !matches!(db.parsed_severity(), Some(Severity::Fatal | Severity::Panic))
                    && !db.code().code().starts_with("08")
                    && db.code()!=&SqlState::T_R_STATEMENT_COMPLETION_UNKNOWN
            }) => WriteOutcome::Failed(query_failed(error)),
            Err(error)=>WriteOutcome::Indeterminate(query_failed(error)),
        })
    }.await;
    let mut outcome = result.unwrap_or_else(WriteOutcome::Failed);
    let cleanup = cleanup(&*session, cancel).await;
    if let Err(e) = cleanup {
        session.discard();
        if let WriteOutcome::Committed { cleanup_error, .. } = &mut outcome {
            *cleanup_error = Some(e)
        }
    }
    outcome
}
