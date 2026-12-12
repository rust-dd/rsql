pub use rsql_driver::maintenance::ExtensionAction;
use rsql_driver::maintenance::unsupported_action;

use super::{ProjectTicket, WriteOutcome, object_action::ActionOutcome};
use crate::ApplicationServices;

/// One immutable statement reviewed for a specific connection generation.
pub struct ExtensionReview {
    route: ProjectTicket,
    sql: Option<String>,
}

impl ExtensionReview {
    pub fn sql(&self) -> &str {
        self.sql.as_deref().unwrap_or_default()
    }
}

impl ApplicationServices {
    /// Freezes the statement for `action` on `name` as `route`'s driver writes it.
    pub fn review_extension_action(
        &self,
        action: ExtensionAction,
        route: &ProjectTicket,
        name: &str,
    ) -> ExtensionReview {
        ExtensionReview {
            route: route.clone(),
            sql: self
                .driver(route.project())
                .and_then(|driver| driver.extension_statement(action, name)),
        }
    }

    pub async fn run_extension_action(
        &self,
        id: &str,
        review: ExtensionReview,
        closed: impl Future<Output = ()>,
    ) -> ActionOutcome {
        let ExtensionReview { route, sql } = review;
        self.run_exclusive(
            &route,
            id,
            move |session, cancel| match sql {
                Some(sql) => session.run_extension_action(cancel, sql),
                None => unsupported_action("Extension actions"),
            },
            closed,
        )
        .await
        .unwrap_or_else(|error| WriteOutcome::Failed(error).into())
    }
}
