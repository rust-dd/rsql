mod send;

use super::{ApplicationServices, ProjectTicket, closed};
use crate::Error;
use futures_util::{
    FutureExt,
    future::{BoxFuture, Shared},
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use tokio::sync::{mpsc, watch};
use tokio::task::AbortHandle;

pub use rsql_driver::notify::Notification;

type Ready = watch::Receiver<Option<Result<(), Error>>>;
type Joined = Shared<BoxFuture<'static, ()>>;
pub struct Notifications {
    joined: Joined,
    events: mpsc::Receiver<Notification>,
    status: Ready,
}

impl Notifications {
    /// Release this receiver and wait for its registered worker to finish.
    pub async fn close(self) {
        drop(self.events);
        self.joined.await;
    }

    pub async fn recv(&mut self) -> Option<Notification> {
        tokio::select! {
            biased;
            _ = self.status.changed() => None,
            event = self.events.recv() => event,
        }
    }
}

type Key = (String, String, Option<uuid::Uuid>);
struct Worker {
    task: AbortHandle,
    joined: Joined,
    ready: Ready,
    consumer: Option<mpsc::WeakSender<Notification>>,
}

#[derive(Default)]
pub(super) struct Listeners(Arc<Mutex<BTreeMap<Key, Worker>>>);

impl Listeners {
    async fn stop_matching(&self, predicate: impl Fn(&Key) -> bool) {
        let workers: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .extract_if(.., |k, _| predicate(k))
            .map(|(_, w)| w)
            .collect();
        for w in &workers {
            w.task.abort();
        }
        for w in workers {
            w.joined.await;
        }
    }
    pub(super) async fn stop_project(&self, project: &str) {
        self.stop_matching(|k| k.0 == project).await;
    }
    pub(super) async fn stop_all(&self) {
        self.stop_matching(|_| true).await;
    }
}

impl Drop for Listeners {
    fn drop(&mut self) {
        for w in self.0.lock().unwrap().values() {
            w.task.abort();
        }
    }
}

impl ApplicationServices {
    fn add_listener(
        &self,
        key: Key,
        ready: Ready,
        consumer: Option<mpsc::WeakSender<Notification>>,
        task: impl Future<Output = ()> + Send + 'static,
    ) -> (bool, Ready, Joined) {
        let mut workers = self.notify_handles.0.lock().unwrap();
        if let Some(w) = workers.get(&key)
            && !w.task.is_finished()
            && !matches!(&*w.ready.borrow(), Some(Err(_)))
            && w.consumer
                .as_ref()
                .is_none_or(|weak| weak.upgrade().is_some_and(|tx| !tx.is_closed()))
        {
            return (false, w.ready.clone(), w.joined.clone());
        }
        let registry = Arc::downgrade(&self.notify_handles.0);
        let worker_key = key.clone();
        let handle = tokio::spawn(async move {
            task.await;
            if let Some(registry) = registry.upgrade() {
                let mut entries = registry.lock().unwrap();
                if entries
                    .get(&worker_key)
                    .is_some_and(|w| w.task.id() == tokio::task::id())
                {
                    entries.remove(&worker_key);
                }
            }
        });
        let task = handle.abort_handle();
        let joined = handle.map(|_| ()).boxed().shared();
        let replaced = workers.insert(
            key,
            Worker {
                task,
                joined: joined.clone(),
                ready: ready.clone(),
                consumer,
            },
        );
        if let Some(previous) = replaced {
            previous.task.abort();
        }
        (true, ready, joined)
    }

    /// Register an independent native receiver on this route. Cancellation during
    /// registration joins any worker already admitted before returning an error.
    pub async fn listen_guarded(
        &self,
        ticket: &ProjectTicket,
        channel: &str,
        cancelled: impl Future<Output = ()>,
    ) -> Result<Notifications, Error> {
        self.start_listener(
            ticket.project(),
            channel,
            Some(uuid::Uuid::new_v4()),
            Some(ticket),
            cancelled,
        )
        .await?
        .ok_or_else(closed)
    }

    async fn start_listener(
        &self,
        project: &str,
        channel: &str,
        subscriber: Option<uuid::Uuid>,
        ticket: Option<&ProjectTicket>,
        cancelled: impl Future<Output = ()>,
    ) -> Result<Option<Notifications>, Error> {
        tokio::pin!(cancelled);
        let guard = tokio::select! {
            biased;
            _ = &mut cancelled => return Err(closed()),
            guard = self.lifecycle.lock() => guard,
        };
        if *self.stopped.borrow() || ticket.is_some_and(|ticket| !self.owns_ticket(ticket)) {
            return Err(closed());
        }
        let connection = self.connection(project).await?;
        let (events, rx) = mpsc::channel(64);
        let (ready, status) = watch::channel(None);
        let consumer = events.downgrade();
        let worker = connection.listen(channel.to_owned(), ticket.is_some(), events, ready);
        let (owner, mut status, joined) = self.add_listener(
            (project.to_owned(), channel.to_owned(), subscriber),
            status,
            Some(consumer),
            worker,
        );
        drop(guard);
        let result = tokio::select! {
            biased;
            _ = &mut cancelled => Err(closed()),
            ready = status.wait_for(|r| r.is_some()) => {
                ready.map_err(|_| closed()).and_then(|r| r.as_ref().unwrap().clone())
            }
        };
        if let Err(error) = result {
            drop(rx);
            if owner {
                joined.await;
            }
            return Err(error);
        }
        Ok(owner.then_some(Notifications {
            events: rx,
            status,
            joined,
        }))
    }
}
