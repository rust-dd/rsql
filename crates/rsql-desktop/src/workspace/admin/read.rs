use super::*;
use rsql_core::{ApplicationServices, Error};
use std::sync::Arc;
use tokio::sync::watch;

#[derive(Clone)]
pub(super) enum Query {
    Roles,
    Enums,
    Installed,
    Available,
    Settings,
    Database(String),
    Table(String),
}

pub(super) enum Rows {
    Roles(Vec<PgRole>),
    Enums(Vec<EnumType>),
    Installed(Vec<super::extensions::Extension>),
    Available(Vec<super::extensions::Extension>),
    Settings(Vec<Setting>),
    Database(Vec<DbGrant>),
    Table(Vec<TableGrant>),
}

pub(super) async fn load(
    services: Arc<ApplicationServices>,
    capture: catalog::Capture,
    query: Query,
    mut request: watch::Receiver<()>,
    mut stop: watch::Receiver<bool>,
) -> Result<Rows, String> {
    let mut generation = capture.generation.clone();
    let cancelled = async {
        tokio::select! {
            _ = request.changed() => (),
            _ = generation.changed() => (),
            _ = capture.route.retired() => (),
            _ = stop.wait_for(|v| *v) => (),
        }
    };
    services
        .run_metadata(&capture.project, cancelled, async |session| {
            if !capture.route.is_current() || !matches!(capture.generation.has_changed(), Ok(false))
            {
                return Err(Error::ConnectionFailed("Connection changed".into()));
            }
            Ok(match query {
                Query::Roles => Rows::Roles(session.load_roles().await?),
                Query::Installed => Rows::Installed(
                    session
                        .load_extensions()
                        .await?
                        .into_iter()
                        .map(super::extensions::Extension::installed)
                        .collect::<Result<_, _>>()?,
                ),
                Query::Available => Rows::Available(
                    session
                        .load_available_extensions()
                        .await?
                        .into_iter()
                        .map(super::extensions::Extension::available)
                        .collect::<Result<_, _>>()?,
                ),
                Query::Enums => Rows::Enums(session.load_enum_types().await?),
                Query::Settings => Rows::Settings(
                    session
                        .load_settings()
                        .await?
                        .into_iter()
                        .map(Setting::try_from)
                        .collect::<Result<Vec<_>, _>>()?,
                ),
                Query::Database(name) => Rows::Database(session.load_database_grants(&name).await?),
                Query::Table(name) => Rows::Table(session.load_table_grants(&name).await?),
            })
        })
        .await
        .map_err(|e| e.to_string())
}
