use super::*;
use crate::desktop::notifications::localized_row_count;
use futures_util::FutureExt;
use rsql_core::{ApplicationServices, Error};
use tokio::sync::{mpsc, oneshot};

type Probe = oneshot::Sender<Result<(), Error>>;

async fn observe(
    services: Arc<ApplicationServices>,
    project: String,
    table: Arc<ImportTarget>,
    route: ProjectTicket,
    mut requests: mpsc::Receiver<Probe>,
    cancel: oneshot::Receiver<()>,
) {
    let Some(first) = requests.recv().await else {
        return;
    };
    let mut pending = Some(first);
    let result = services
        .run_metadata(
            &project,
            async {
                let _ = cancel.await;
            },
            async |session| {
                loop {
                    let result = session.check_import_binding(&table.binding).await;
                    let reply = pending.take().unwrap();
                    if !route.is_current() {
                        let _ =
                            reply.send(Err(Error::QueryFailed("Import connection closed".into())));
                        break;
                    }
                    let _ = reply.send(result);
                    let Some(next) = requests.recv().await else {
                        break;
                    };
                    pending = Some(next);
                }
                Ok(())
            },
        )
        .await;
    if let (Err(error), Some(reply)) = (result, pending) {
        let _ = reply.send(Err(Error::QueryFailed(bounded_message(error))));
    }
}

pub(super) struct Batch {
    pub services: Arc<ApplicationServices>,
    pub project: String,
    pub route: ProjectTicket,
    pub table: Arc<ImportTarget>,
    pub path: PathBuf,
    pub headers: Arc<Vec<String>>,
    pub selection: Arc<Vec<Option<usize>>>,
}

impl Batch {
    pub async fn run(
        self,
        mut stop: watch::Receiver<bool>,
        mut close: watch::Receiver<bool>,
    ) -> (Phase, String) {
        let Self {
            services,
            project,
            route,
            table,
            path,
            headers,
            selection,
        } = self;
        let mapping = selection
            .iter()
            .enumerate()
            .filter_map(|(source, col)| col.map(|i| (source, table.columns[i].name.clone())))
            .collect::<Vec<_>>();
        let (rows, reader) = CsvRows::open(path, Some(headers));
        let (checks, requests) = mpsc::channel(1);
        let (cancel, closed) = oneshot::channel();
        let observer = tokio::spawn(observe(
            services.clone(),
            project,
            table.clone(),
            route.clone(),
            requests,
            closed,
        ));
        let lost = || {
            Error::QueryFailed(
                "Connection closed before the import target could be verified".into(),
            )
        };
        let request = ImportRequest {
            rows,
            target: (*table).clone(),
            mapping,
            confirm: Arc::new(move || {
                let checks = checks.clone();
                async move {
                    let (reply, response) = oneshot::channel();
                    checks.send(reply).await.map_err(|_| lost())?;
                    response.await.map_err(|_| lost())?
                }
                .boxed()
            }),
        };
        // The request owns the rows and the probe sender, so both drop when the write settles.
        let outcome = services
            .run_exclusive(
                &route,
                &Uuid::new_v4().to_string(),
                move |session, abort| session.import_csv(abort, None, request),
                async {
                    tokio::select! {_=stop.changed()=>(),_=close.changed()=>()}
                },
            )
            .await
            .unwrap_or_else(WriteOutcome::Failed);
        if !matches!(outcome, WriteOutcome::Committed { .. }) {
            let _ = cancel.send(());
        }
        let _ = tokio::join!(reader, observer);
        drop(stop);
        match outcome {
            WriteOutcome::Committed {
                value,
                cleanup_error,
            } => {
                let message = match cleanup_error {
                    Some(error) => bounded_message(format_args!(
                        "Imported {value} rows. Connection cleanup: {error}"
                    )),
                    None => format!("Successfully imported {} rows", localized_row_count(value)),
                };
                (Phase::Finished { committed: true }, message)
            }
            WriteOutcome::Failed(e) => (Phase::Ready, bounded_message(e)),
            WriteOutcome::Indeterminate(e) => (
                Phase::Finished { committed: false },
                bounded_message(format_args!(
                    "Commit outcome unknown. Check the table before importing again. {e}"
                )),
            ),
        }
    }
}
