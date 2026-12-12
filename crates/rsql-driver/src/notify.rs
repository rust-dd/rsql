use futures_util::future::BoxFuture;

use crate::{Error, driver::unsupported};

#[derive(Clone, Debug, serde::Serialize)]
pub struct Notification {
    pub channel: String,
    pub payload: String,
}

/// How far one notification got, so a later failure cannot hide one the server acknowledged.
#[derive(Debug, Default)]
pub struct Delivery {
    pub executing: bool,
    pub reply: Option<Result<(), Error>>,
}

pub trait Notify {
    /// Channel names found in server-side routine sources, sorted.
    fn discover_notify_channels(&self) -> BoxFuture<'_, Result<Vec<String>, Error>> {
        unsupported("Channel discovery")
    }

    /// Sends `payload` on `channel`, recording progress in `delivery` as it goes.
    fn send_notification<'a>(
        &'a self,
        _channel: &'a str,
        _payload: &'a str,
        _delivery: &'a mut Delivery,
    ) -> BoxFuture<'a, Result<(), Error>> {
        unsupported("Notifications")
    }
}
