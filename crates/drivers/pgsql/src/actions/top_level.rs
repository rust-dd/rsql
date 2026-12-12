//! VACUUM and partitioned REINDEX refuse transaction blocks, so they run on the bare session.

use rsql_driver::driver::{Session, cancelled, cleanup as cleanup_session};
use rsql_driver::executions::wait_for_cancel;
use rsql_driver::maintenance::{ActionOutcome, ObjectAction};
use rsql_driver::write::WriteOutcome;
use tokio::sync::watch;

use super::object::ActionTarget;
use crate::session::{CONNECTION_TIMEOUT, PgSession};
use crate::{Error, error::query_failed};

pub(crate) async fn run(
    session: Box<dyn Session>,
    cancel: &mut watch::Receiver<bool>,
    review: &ActionTarget,
) -> ActionOutcome {
    let pg = match PgSession::of(&*session) {
        Ok(pg) => pg,
        Err(error) => return WriteOutcome::Failed(error).into(),
    };
    let client = pg.client();
    let operation = async {
        let pre = async {
            client
                .batch_execute("SET search_path = pg_catalog; SET client_min_messages = warning")
                .await
                .map_err(query_failed)?;
            if review.action != ObjectAction::Reindex {
                review.check_maintenance(client).await?;
            }
            review.verify(client).await?;
            pg.notices().begin()
        };
        let watch = tokio::select! {
            biased;
            _ = wait_for_cancel(cancel) => return WriteOutcome::Failed(cancelled()).into(),
            result = pre => match result {
                Ok(scope) => scope,
                Err(error) => return WriteOutcome::Failed(error).into(),
            },
        };
        let command = client.batch_execute(&review.sql);
        tokio::pin!(command);
        let response = tokio::select! {
            biased;
            result = &mut command => result,
            _ = wait_for_cancel(cancel) => {
                session.settle().await;
                match tokio::time::timeout(CONNECTION_TIMEOUT, command).await {
                    Ok(result) => result,
                    Err(_) => return ActionOutcome {
                        result: WriteOutcome::Indeterminate(Error::QueryFailed(
                            "The server did not confirm completion.".into(),
                        )),
                        possible_effects: true,
                        server_warnings: watch.finish(),
                        verification_warning: None,
                    },
                }
            }
        };
        let server_warning = watch.finish();
        if let Err(error) = response {
            use tokio_postgres::error::{Severity, SqlState};
            let known_failure = error.as_db_error().is_some_and(|db| {
                !matches!(
                    db.parsed_severity(),
                    Some(Severity::Fatal | Severity::Panic)
                ) && !db.code().code().starts_with("08")
                    && db.code() != &SqlState::T_R_STATEMENT_COMPLETION_UNKNOWN
                    && db.code() != &SqlState::QUERY_CANCELED
            });
            let message = query_failed(error);
            return ActionOutcome {
                possible_effects: true,
                server_warnings: server_warning,
                verification_warning: None,
                result: if known_failure {
                    WriteOutcome::Failed(message)
                } else {
                    WriteOutcome::Indeterminate(message)
                },
            };
        }
        let warning = tokio::select! {
            biased;
            _ = wait_for_cancel(cancel) => Some("Target verification was cancelled.".into()),
            result = review.verify(client) => result.err().map(|error| format!("Target verification: {error}")),
        };
        ActionOutcome {
            result: WriteOutcome::Committed {
                value: (),
                cleanup_error: None,
            },
            server_warnings: server_warning,
            verification_warning: warning,
            possible_effects: false,
        }
    };
    let mut outcome = operation.await;
    let reset = cleanup_session(&*session, cancel).await;
    if let Err(e) = reset {
        session.discard();
        if let WriteOutcome::Committed { cleanup_error, .. } = &mut outcome.result {
            *cleanup_error = Some(e);
        }
    }
    outcome
}
