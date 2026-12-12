use crate::{
    ApplicationServices, Error,
    notify::Delivery,
    services::{ProjectTicket, run_guarded_query},
};

impl ApplicationServices {
    /// Send once on the captured route and settle the checkout before returning.
    pub async fn notify_guarded(
        &self,
        ticket: &ProjectTicket,
        channel: &str,
        payload: &str,
        cancelled: impl Future<Output = ()>,
    ) -> Result<(), Error> {
        let execution = uuid::Uuid::new_v4().to_string();
        let mut delivery = Delivery::default();
        let settled = run_guarded_query(
            self,
            ticket,
            &execution,
            None,
            async |session| {
                session
                    .send_notification(channel, payload, &mut delivery)
                    .await
            },
            cancelled,
        )
        .await;
        // A later pool reset or cancellation cannot undo an acknowledged notification.
        let Delivery { executing, reply } = delivery;
        reply.unwrap_or_else(|| {
            settled.map_err(|error| {
                if executing {
                    Error::QueryFailed(format!("Notification delivery unconfirmed: {error}"))
                } else {
                    error
                }
            })
        })
    }
}
