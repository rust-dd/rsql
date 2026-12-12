use std::sync::Arc;

use rsql_driver::driver::{Checkout, Connection, Lane, Session};
pub(super) use rsql_driver::driver::{cancelled, cleanup as cleanup_session};
use rsql_driver::executions::{Execution, wait_for_cancel};
use tokio::sync::watch;

use super::ProjectTicket;
use crate::ApplicationServices;
use crate::error::Error;

impl ApplicationServices {
    pub async fn query(
        &self,
        project: &str,
        execution_id: &str,
        sql: &str,
        timeout_ms: Option<u32>,
    ) -> Result<(Vec<String>, Vec<Vec<crate::wire::Cell>>, f32), Error> {
        run_user_query(self, project, execution_id, timeout_ms, async |session| {
            session.execute(sql).await
        })
        .await
    }
}

pub async fn run_user_query<T, F>(
    state: &ApplicationServices,
    project_id: &str,
    exec_id: &str,
    timeout_ms: Option<u32>,
    operation: F,
) -> Result<T, Error>
where
    F: AsyncFnOnce(&Checkout) -> Result<T, Error>,
{
    run_session(
        state,
        project_id,
        None,
        exec_id,
        timeout_ms,
        operation,
        std::future::pending(),
    )
    .await
}

/// Drive this future through completion after signalling cancellation so the
/// checked-out backend is settled before returning to its owner.
pub async fn run_guarded_query<T>(
    state: &ApplicationServices,
    ticket: &ProjectTicket,
    exec_id: &str,
    timeout_ms: Option<u32>,
    operation: impl AsyncFnOnce(&Checkout) -> Result<T, Error>,
    cancelled: impl Future<Output = ()>,
) -> Result<T, Error> {
    run_session(
        state,
        ticket.project(),
        Some(ticket),
        exec_id,
        timeout_ms,
        operation,
        cancelled,
    )
    .await
}

async fn run_session<T>(
    state: &ApplicationServices,
    project_id: &str,
    ticket: Option<&ProjectTicket>,
    exec_id: &str,
    timeout_ms: Option<u32>,
    operation: impl AsyncFnOnce(&Checkout) -> Result<T, Error>,
    closed: impl Future<Output = ()>,
) -> Result<T, Error> {
    let (mut execution, connection, _route_activity) =
        register_session(state, project_id, ticket, exec_id).await?;
    let work = async {
        let session = tokio::select! {
            biased;
            _ = wait_for_cancel(&mut execution.cancelled) => return Err(cancelled()),
            session = connection.checkout(Lane::Query) => session?,
        };
        run_on_session(
            session,
            timeout_ms.unwrap_or(0),
            &mut execution.cancelled,
            operation,
        )
        .await
    };
    tokio::pin!(work);
    tokio::select! {
        biased;
        _ = closed => {
            state.executions.cancel(exec_id);
            let _ = work.await;
            Err(cancelled())
        }
        result = &mut work => result,
    }
}

pub(super) async fn register_session(
    state: &ApplicationServices,
    project_id: &str,
    ticket: Option<&ProjectTicket>,
    exec_id: &str,
) -> Result<(Execution, Arc<dyn Connection>, watch::Receiver<()>), Error> {
    let _guard = state.lifecycle.lock().await;
    if ticket.is_some_and(|t| !state.owns_ticket(t)) {
        return Err(cancelled());
    }
    let execution = state.executions.start(exec_id, project_id)?;
    if *execution.cancelled.borrow() {
        return Err(cancelled());
    }
    let connection = state.connection(project_id).await?;
    // Keep the transport alive until server cancellation and session cleanup settle.
    let activity = state.register_activity(project_id).await;
    Ok((execution, connection, activity))
}

async fn run_on_session<T>(
    session: Box<dyn Session>,
    timeout_ms: u32,
    cancellation: &mut watch::Receiver<bool>,
    operation: impl AsyncFnOnce(&Checkout) -> Result<T, Error>,
) -> Result<T, Error> {
    let session = Checkout::new(session);
    let result = tokio::select! {
        biased;
        _ = wait_for_cancel(cancellation) => None,
        result = async {
            session.prepare(timeout_ms).await?;
            operation(&session).await
        } => Some(result),
    };
    let Some(result) = result else {
        session.settle().await;
        session.into_inner().discard();
        return Err(cancelled());
    };
    let cleanup = cleanup_session(&*session, cancellation).await;
    if let Err(error) = cleanup {
        session.into_inner().discard();
        tracing::warn!(%error, "Discarding query connection after session cleanup failed");
        return result.and(Err(error));
    }
    result
}
