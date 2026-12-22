use crate::oid::Oid;
use futures_util::future::BoxFuture;
use rsql_driver::edit::{Binding, Edit, MutationReport, MutationRequest};
use rsql_driver::object::ObjectId;
use rsql_driver::write::WriteOutcome;
use tokio::sync::watch;

use super::super::{PgSession, run_write};
use crate::Error;
use crate::postgres::mutation::{EditBinding, apply_proven_mutations};
use crate::postgres::provenance::relation_matches;

impl Edit for PgSession {
    fn relation_matches<'a>(
        &'a self,
        name: &'a str,
        id: &'a ObjectId,
    ) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(relation_matches(self.client(), name, id.oid()))
    }

    fn binding_current<'a>(&'a self, binding: &'a Binding) -> BoxFuture<'a, Result<bool, Error>> {
        Box::pin(async move {
            let binding = binding
                .downcast_ref::<EditBinding>()
                .ok_or_else(|| Error::QueryFailed("Not a PostgreSQL edit binding".into()))?;
            binding.is_current(self.client()).await
        })
    }

    fn apply_mutations(
        self: Box<Self>,
        cancel: watch::Receiver<bool>,
        timeout_ms: Option<u32>,
        request: MutationRequest,
    ) -> BoxFuture<'static, WriteOutcome<MutationReport>> {
        Box::pin(async move {
            let mut cancel = cancel;
            let MutationRequest {
                expected,
                mapped,
                current_relation,
                mutations,
                confirm,
            } = request;
            run_write(self, &mut cancel, timeout_ms, async |tx, _notices| {
                apply_proven_mutations(
                    tx,
                    &expected,
                    &mapped,
                    &current_relation,
                    &mutations,
                    |binding| confirm(binding),
                )
                .await
            })
            .await
        })
    }
}
