use rsql_core::ApplicationServices;
use rsql_desktop::connection::ConnectionProfile;
pub use rsql_desktop::profile_service::RouteReply;
use std::pin::Pin;

pub type RouteResult<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub trait Routes: Send + Sync {
    fn trust<'a>(&'a self, id: &'a str) -> RouteResult<'a, Result<(), String>>;
    fn request<'a>(
        &'a self,
        p: &'a ConnectionProfile,
        test: bool,
        debug_ssh: bool,
    ) -> RouteResult<'a, RouteReply>;
}

impl Routes for ApplicationServices {
    fn trust<'a>(&'a self, id: &'a str) -> RouteResult<'a, Result<(), String>> {
        Box::pin(async move { self.trust_host_key(id).await.map_err(|e| e.to_string()) })
    }
    fn request<'a>(
        &'a self,
        p: &'a ConnectionProfile,
        test: bool,
        debug_ssh: bool,
    ) -> RouteResult<'a, RouteReply> {
        Box::pin(async move {
            if test {
                p.test(self, debug_ssh).await
            } else {
                RouteReply::plain(p.connect_saved(self).await.map(|_| "Connected".into()))
            }
        })
    }
}
