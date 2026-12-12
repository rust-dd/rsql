use futures_util::future::BoxFuture;
use rsql_driver::notify::{Delivery, Notify};
use tokio_postgres::{
    Client,
    error::{Severity, SqlState},
    types::Type,
};

use super::super::PgSession;
use crate::error::{Error, query_failed};
use crate::postgres::roles_schema_objects::discover_notify_channels;

const NOTIFY: &str = "SELECT pg_notify($1, $2)";

async fn send(
    client: &Client,
    channel: &str,
    payload: &str,
    delivery: &mut Delivery,
) -> Result<(), Error> {
    // PostgreSQL cannot accept a Bind message this large. Reject it before encoding.
    if channel.len().saturating_add(payload.len()) >= 1 << 30 {
        return Err(Error::QueryFailed(
            "Notification parameters exceed PostgreSQL's message size limit".into(),
        ));
    }
    let stmt = client
        .prepare_typed(NOTIFY, &[Type::TEXT, Type::TEXT])
        .await
        .map_err(query_failed)?;
    delivery.executing = true;
    let result = client.execute(&stmt, &[&channel, &payload]).await;
    let definitive = match &result {
        Ok(_) => true,
        Err(error) => error.as_db_error().is_some_and(|db| {
            db.parsed_severity() == Some(Severity::Error)
                && !db.code().code().starts_with("08")
                && db.code() != &SqlState::T_R_STATEMENT_COMPLETION_UNKNOWN
        }),
    };
    let result = result.map(|_| ()).map_err(query_failed);
    if definitive {
        delivery.reply = Some(result.clone());
    }
    result
}

impl Notify for PgSession {
    fn discover_notify_channels(&self) -> BoxFuture<'_, Result<Vec<String>, Error>> {
        Box::pin(discover_notify_channels(self.client()))
    }

    fn send_notification<'a>(
        &'a self,
        channel: &'a str,
        payload: &'a str,
        delivery: &'a mut Delivery,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(send(self.client(), channel, payload, delivery))
    }
}
