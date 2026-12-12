use rsql_driver::driver::{Checkout, Lane};

use crate::{ApplicationServices, Error};

impl ApplicationServices {
    /// Run one cancellable metadata operation on the project's metadata pool.
    /// The caller signals cancellation and continues driving this future until it returns.
    pub async fn run_metadata<T>(
        &self,
        project: &str,
        cancelled: impl Future<Output = ()>,
        operation: impl AsyncFnOnce(&Checkout) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let (connection, mut route) = {
            let _guard = self.lifecycle.lock().await;
            if *self.stopped.borrow() || !self.tickets.lock().unwrap().contains_key(project) {
                return Err(super::closed());
            }
            let connection = self.connection(project).await?;
            let route = self.register_activity(project).await;
            (connection, route)
        };
        let stop = async {
            tokio::select! { _ = cancelled => (), _ = route.changed() => () }
        };
        tokio::pin!(stop);
        let session = tokio::select! { biased;
            _ = &mut stop => return Err(super::closed()),
            session = connection.checkout(Lane::Metadata) => Checkout::new(session?),
        };
        let result = tokio::select! { biased;
            _ = &mut stop => Err(super::closed()),
            result = operation(&session) => result,
        };
        if result.is_err() {
            // A cancelled or timed-out response may still be executing. Never return
            // this checkout to the pool, where a late CancelRequest could hit another user.
            session.settle().await;
            session.into_inner().discard();
        }
        result
    }
}
