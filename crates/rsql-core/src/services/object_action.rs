pub use rsql_driver::maintenance::{ActionOutcome, ObjectAction};
use rsql_driver::maintenance::{ReviewedAction, object_changed as changed};
use rsql_driver::object::ObjectRef;

use super::{ProjectTicket, WriteOutcome};
use crate::{ApplicationServices, Error};

/// A single-use, route-bound confirmation for one catalog identity.
pub struct ActionReview {
    route: ProjectTicket,
    target: ReviewedAction,
}
impl ActionReview {
    pub fn sql(&self) -> &str {
        &self.target.sql
    }
}
impl ApplicationServices {
    pub async fn review_object_action(
        &self,
        route: &ProjectTicket,
        object: &ObjectRef,
        action: ObjectAction,
        closed: impl Future<Output = ()>,
    ) -> Result<ActionReview, Error> {
        if object.project != route.project() || !self.owns_ticket(route) {
            return Err(changed());
        }
        let target = self
            .run_metadata(&object.project, closed, async |session| {
                if !self.owns_ticket(route) {
                    return Err(changed());
                }
                session.review_object_action(object, action).await
            })
            .await?;
        if !self.owns_ticket(route) {
            return Err(changed());
        }
        Ok(ActionReview {
            route: route.clone(),
            target,
        })
    }
    pub async fn run_object_action(
        &self,
        id: &str,
        review: ActionReview,
        closed: impl Future<Output = ()>,
    ) -> ActionOutcome {
        let ActionReview { route, target } = review;
        let binding = target.binding;
        self.run_exclusive(
            &route,
            id,
            move |session, cancel| session.run_object_action(cancel, binding),
            closed,
        )
        .await
        .unwrap_or_else(|error| WriteOutcome::Failed(error).into())
    }
}
