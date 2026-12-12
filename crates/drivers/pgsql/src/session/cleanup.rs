use std::time::Duration;

use tokio_postgres::{Client, Error, NoTls, SimpleQueryMessage, error::SqlState};

use super::pool::CONNECTION_TIMEOUT;
use super::tls::PgSslMode;
use crate::error::{Error as DriverError, query_failed};
use crate::mutation::quote_ident;

// DISCARD ALL without DEALLOCATE ALL, which would invalidate the driver's own
// prepared statements; SQL-level PREPAREs are listed and deallocated instead.
const RESET: &str = "RESET ALL; SET SESSION AUTHORIZATION DEFAULT; CLOSE ALL; UNLISTEN *; \
    SELECT FROM pg_advisory_unlock_all(); DISCARD TEMP; DISCARD SEQUENCES; \
    SELECT name FROM pg_prepared_statements WHERE from_sql";

pub async fn reset_session(client: &Client) -> Result<(), Error> {
    // Keep this in one simple-query batch: its implicit transaction lets LOCAL
    // silence idle ROLLBACK notices.
    let result = client
        .simple_query(&format!(
            "SET LOCAL client_min_messages = error; ROLLBACK; {RESET}"
        ))
        .await;

    let messages = match result {
        // An aborted transaction rejects SET, but is known to need ROLLBACK.
        Err(error) if error.code() == Some(&SqlState::IN_FAILED_SQL_TRANSACTION) => {
            client.simple_query(&format!("ROLLBACK; {RESET}")).await?
        }
        result => result?,
    };

    let deallocate: String = messages
        .iter()
        .filter_map(|message| match message {
            SimpleQueryMessage::Row(row) => row.try_get("name").ok().flatten(),
            _ => None,
        })
        .map(|name| format!("DEALLOCATE {};", quote_ident(name)))
        .collect();
    if !deallocate.is_empty() {
        client.batch_execute(&deallocate).await?;
    }
    Ok(())
}

async fn cancel_backend(client: &Client, ssl: PgSslMode) {
    let token = client.cancel_token();
    let cancel = async {
        match ssl.connector()? {
            Some(tls) => token.cancel_query(tls).await.map_err(query_failed),
            None => token.cancel_query(NoTls).await.map_err(query_failed),
        }
    };
    if let Err(error) = tokio::time::timeout(Duration::from_secs(5), cancel)
        .await
        .map_err(|error| DriverError::ConnectionFailed(error.to_string()))
        .and_then(|result| result)
    {
        tracing::warn!(%error, "Cancellation failed; discarding the connection");
    }
}

pub async fn settle_cancelled(client: &Client, ssl: PgSslMode) {
    // PostgreSQL answers this barrier only after all earlier commands finish. A
    // CancelRequest travels over another connection and can arrive before the SQL.
    let cancel = async {
        loop {
            cancel_backend(client, ssl).await;
            tokio::time::sleep(Duration::from_millis(250)).await;
        }
    };
    tokio::select! { biased;
        _ = client.simple_query("") => (),
        _ = tokio::time::sleep(CONNECTION_TIMEOUT) => {
            tracing::warn!("Database cancellation did not settle before closing its connection");
        }
        _ = cancel => unreachable!(),
    }
}
