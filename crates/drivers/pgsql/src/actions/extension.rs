use rsql_driver::driver::Session;
use rsql_driver::maintenance::{ActionOutcome, ExtensionAction};
use tokio::sync::watch;

use crate::{error::query_failed, mutation::quote_ident, session::run_write};

pub(crate) fn statement(action: ExtensionAction, name: &str) -> String {
    let identifier = quote_ident(name);
    match action {
        ExtensionAction::Install => format!("CREATE EXTENSION IF NOT EXISTS {identifier};"),
        ExtensionAction::Update => format!("ALTER EXTENSION {identifier} UPDATE;"),
        ExtensionAction::Drop => format!("DROP EXTENSION IF EXISTS {identifier} CASCADE;"),
    }
}

pub(crate) async fn run(
    session: Box<dyn Session>,
    cancel: &mut watch::Receiver<bool>,
    sql: &str,
) -> ActionOutcome {
    run_write(session, cancel, None, async |tx, notices| {
        let scope = notices.begin()?;
        tx.batch_execute(sql).await.map_err(query_failed)?;
        Ok(scope.finish())
    })
    .await
    .into()
}
