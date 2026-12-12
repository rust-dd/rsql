use std::sync::Arc;

use futures_util::future::BoxFuture;
use rsql_driver::edit::Binding;
use rsql_driver::maintenance::{ActionOutcome, Maintenance, ObjectAction, ReviewedAction};
use rsql_driver::object::ObjectRef;
use rsql_driver::write::WriteOutcome;
use tokio::sync::watch;

use super::super::PgSession;
use crate::Error;
use crate::actions::{extension, object, object::ActionTarget};

impl Maintenance for PgSession {
    fn review_object_action<'a>(
        &'a self,
        object: &'a ObjectRef,
        action: ObjectAction,
    ) -> BoxFuture<'a, Result<ReviewedAction, Error>> {
        Box::pin(async move {
            let target = ActionTarget::capture(self.client(), object, action).await?;
            Ok(ReviewedAction {
                sql: target.sql.clone(),
                binding: Arc::new(target),
            })
        })
    }

    fn run_object_action(
        self: Box<Self>,
        cancel: watch::Receiver<bool>,
        binding: Binding,
    ) -> BoxFuture<'static, ActionOutcome> {
        Box::pin(async move {
            let mut cancel = cancel;
            let Some(target) = binding.downcast_ref::<ActionTarget>() else {
                let error = Error::QueryFailed("Not a PostgreSQL object action".into());
                return WriteOutcome::Failed(error).into();
            };
            object::run(self, &mut cancel, target).await
        })
    }

    fn run_extension_action(
        self: Box<Self>,
        cancel: watch::Receiver<bool>,
        sql: String,
    ) -> BoxFuture<'static, ActionOutcome> {
        Box::pin(async move {
            let mut cancel = cancel;
            extension::run(self, &mut cancel, &sql).await
        })
    }
}
