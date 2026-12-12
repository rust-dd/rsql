use rsql_driver::driver::{Lane, Session, cancelled};
use rsql_driver::executions::wait_for_cancel;
use tokio::sync::watch;

use super::{ProjectTicket, query_session::register_session};
use crate::{ApplicationServices, Error};

impl ApplicationServices {
    /// Runs `operation` on a session checked out for `ticket`'s route alone. Closing
    /// cancels the execution and still waits for `operation` to settle its session.
    pub async fn run_exclusive<F: Future>(
        &self,
        ticket: &ProjectTicket,
        exec_id: &str,
        operation: impl FnOnce(Box<dyn Session>, watch::Receiver<bool>) -> F,
        closed: impl Future<Output = ()>,
    ) -> Result<F::Output, Error> {
        let (mut execution, connection, _activity) =
            register_session(self, ticket.project(), Some(ticket), exec_id).await?;
        let work = async {
            let session = tokio::select! { biased;
                _ = wait_for_cancel(&mut execution.cancelled) => return Err(cancelled()),
                result = connection.checkout(Lane::Query) => result?,
            };
            Ok(operation(session, execution.cancelled.clone()).await)
        };
        tokio::pin!(work);
        tokio::select! {biased;
            _ = closed => {self.executions.cancel(exec_id); work.await}
            result = &mut work => result,
        }
    }
}
