pub use rsql_driver::error::*;

/// Convert a Postgres error into a query failure, keeping the server's message.
pub fn query_failed(e: tokio_postgres::Error) -> Error {
    let message = error_chain(&e);
    if let Some(db) = e.as_db_error()
        && db.code() == &tokio_postgres::error::SqlState::QUERY_CANCELED
    {
        return match db.message() {
            "canceling statement due to statement timeout" => Error::StatementTimeout(message),
            // SQLSTATE identifies cancellation even when the primary message is localized.
            _ => Error::StatementCancelled(message),
        };
    }
    Error::QueryFailed(message)
}
