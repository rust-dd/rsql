use super::{SchemaIdentity, TableMetadata, assemble::Builder, owner::Request};
use rsql_core::{ApplicationServices, Error, erd::ErdEntry};
use std::sync::Arc;

pub(super) async fn load(
    services: Arc<ApplicationServices>,
    request: Request,
) -> Result<Option<Builder>, String> {
    request.check()?;
    services
        .run_metadata(&request.project, request.retired(), async |session| {
            let ticket = services.capture_project_ticket(&request.project)?;
            if !ticket.same_generation(&request.route) {
                return Err(Error::ConnectionFailed("Connection changed".into()));
            }
            let check = || request.check();
            let Some(schema) = session.load_erd(&request.schema, &check).await? else {
                return Ok(None);
            };
            let mut builder = Builder::new(SchemaIdentity {
                oid: schema.oid,
                name: request.schema.clone(),
            });
            for entry in schema.entries {
                match entry {
                    ErdEntry::Table(table) => builder
                        .add(
                            TableMetadata {
                                relation: table.relation,
                                columns: table.columns,
                                constraints: table.constraints,
                            },
                            &check,
                        )
                        .map_err(Error::QueryFailed)?,
                    ErdEntry::Hidden { relation, message } => {
                        builder.visibility_failure(relation, message)
                    }
                }
            }
            Ok(Some(builder))
        })
        .await
        .map_err(|e| e.to_string())
}
