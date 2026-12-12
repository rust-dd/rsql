use futures_util::FutureExt;
use rsql_core::{
    ApplicationServices, Error,
    edit::{Binding, Confirm},
};
use std::sync::Arc;
use tokio::sync::{mpsc, oneshot};

type Request = (Binding, oneshot::Sender<Result<bool, Error>>);

pub(super) fn observe(
    services: Arc<ApplicationServices>,
    project: String,
) -> (
    (mpsc::Sender<Request>, oneshot::Sender<()>),
    impl Future<Output = ()>,
) {
    let (send, mut requests) = mpsc::channel::<Request>(1);
    let (close, mut closed) = oneshot::channel::<()>();
    let observer = async move {
        while let Some((binding, reply)) = requests.recv().await {
            let result = services
                .run_metadata(
                    &project,
                    async {
                        let _ = (&mut closed).await;
                    },
                    async |session| session.binding_current(&binding).await,
                )
                .await;
            if reply.send(result).is_err() {
                break;
            }
        }
    };
    ((send, close), observer)
}

pub(super) fn confirmer(checks: mpsc::Sender<Request>) -> Confirm {
    Arc::new(move |binding| confirm(checks.clone(), binding).boxed())
}

async fn confirm(checks: mpsc::Sender<Request>, binding: Binding) -> Result<bool, Error> {
    let closed = || Error::QueryFailed("Edit verifier closed".into());
    let (reply, response) = oneshot::channel();
    checks.send((binding, reply)).await.map_err(|_| closed())?;
    response.await.map_err(|_| closed())?
}
