use tokio::sync::watch;

/// Identifies the lifetime of a project connection attempt or listener registration.
#[derive(Clone)]
pub struct ProjectTicket(watch::Receiver<()>, String);

impl ProjectTicket {
    pub fn new(generation: watch::Receiver<()>, project: String) -> Self {
        Self(generation, project)
    }

    pub fn project(&self) -> &str {
        &self.1
    }

    pub fn generation(&self) -> &watch::Receiver<()> {
        &self.0
    }

    pub fn same_generation(&self, other: &Self) -> bool {
        self.0.same_channel(&other.0)
    }
    pub fn is_current(&self) -> bool {
        self.0.has_changed().is_ok()
    }

    /// Wait for this project's route generation to retire, including prior retirement.
    pub async fn retired(&self) {
        let _ = self.0.clone().changed().await;
    }
}
