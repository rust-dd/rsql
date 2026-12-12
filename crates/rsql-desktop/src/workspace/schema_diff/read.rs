use super::*;
use rsql_core::{ApplicationServices, Error, schema_diff::SchemaObject};
use tokio::sync::watch;

struct Interest {
    capture: catalog::Capture,
    request: watch::Receiver<()>,
    stop: watch::Receiver<bool>,
}

fn cancelled() -> String {
    "Schema comparison cancelled".to_owned()
}

impl Interest {
    fn check(&self) -> Result<(), String> {
        if self.capture.route.is_current()
            && matches!(self.capture.generation.has_changed(), Ok(false))
            && matches!(self.request.has_changed(), Ok(false))
            && !*self.stop.borrow()
        {
            Ok(())
        } else {
            Err(cancelled())
        }
    }

    async fn retired(&self) {
        let mut request = self.request.clone();
        let mut generation = self.capture.generation.clone();
        let mut stop = self.stop.clone();
        tokio::select! {
            _ = request.changed() => (),
            _ = generation.changed() => (),
            _ = self.capture.route.retired() => (),
            _ = stop.wait_for(|s| *s) => (),
        }
    }
}

pub(super) async fn compare(
    services: Arc<ApplicationServices>,
    capture: catalog::Capture,
    schemas: [String; 2],
    request: watch::Receiver<()>,
    stop: watch::Receiver<bool>,
) -> Result<Comparison, String> {
    let interest = Interest {
        capture,
        request,
        stop,
    };
    let (left, right) = services
        .run_metadata(
            &interest.capture.project,
            interest.retired(),
            async |session| {
                if !interest.capture.route.is_current() {
                    return Err(Error::ConnectionFailed("Connection changed".into()));
                }
                session.load_schema_pair(&schemas).await
            },
        )
        .await
        .map_err(|e| e.to_string())?;
    compute(left, right, interest).await
}

async fn compute(
    left: Vec<SchemaObject>,
    right: Vec<SchemaObject>,
    interest: Interest,
) -> Result<Comparison, String> {
    interest.check()?;
    let executor = tokio::runtime::Handle::current();

    // Keep the vectors with the cancellable future until a blocking thread can take them.
    let (admit, slot) = oneshot::channel();
    let job = executor.spawn_blocking(move || {
        let (send, work) = oneshot::channel::<(Vec<SchemaObject>, Vec<SchemaObject>, Interest)>();
        admit.send(send).map_err(|_| cancelled())?;
        let (left, right, interest) = work.blocking_recv().map_err(|_| cancelled())?;
        interest.check()?;
        Comparison::new(left, right, || interest.check())
    });

    let sender = tokio::select! {
        biased;
        _ = interest.retired() => {
            job.abort();
            return Err(cancelled());
        }
        sender = slot => sender.map_err(|_| "Schema comparison worker unavailable".to_owned())?,
    };
    sender
        .send((left, right, interest))
        .map_err(|_| cancelled())?;
    job.await.map_err(|e| e.to_string())?
}
