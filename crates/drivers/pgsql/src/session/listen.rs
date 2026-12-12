use futures_util::StreamExt;
use rsql_driver::notify::Notification;
use tokio::sync::{mpsc, watch};
use tokio_postgres::{AsyncMessage, Config, NoTls};

use super::tls::PgSslMode;
use crate::error::{Error, query_failed};

fn closed() -> Error {
    Error::ConnectionFailed("Connection closed".into())
}

/// One LISTEN registration on its own connection, outside the pools.
pub(super) async fn listen(
    config: Config,
    ssl: PgSslMode,
    name: String,
    exact_channel: bool,
    events: mpsc::Sender<Notification>,
    ready: watch::Sender<Option<Result<(), Error>>>,
) {
    let connect = async {
        if let Some(tls) = ssl.connector()? {
            let (client, conn) = config.connect(tls).await.map_err(query_failed)?;
            listen_loop(client, conn, &name, exact_channel, &events, &ready).await
        } else {
            let (client, conn) = config.connect(NoTls).await.map_err(query_failed)?;
            listen_loop(client, conn, &name, exact_channel, &events, &ready).await
        }
    };
    tokio::select! {
        _ = events.closed() => {}
        result = connect => {
            if let Err(error) = result {
                ready.send_replace(Some(Err(error)));
            }
        }
    }
}

async fn listen_loop<S, T>(
    client: tokio_postgres::Client,
    mut conn: tokio_postgres::Connection<S, T>,
    channel: &str,
    exact_channel: bool,
    events: &mpsc::Sender<Notification>,
    ready: &watch::Sender<Option<Result<(), Error>>>,
) -> Result<(), Error>
where
    S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
    T: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin,
{
    let subscribe = async {
        if exact_channel {
            // LISTEN would silently truncate the identifier and subscribe to a different channel.
            let limit = client
                .query_one(
                    "SELECT current_setting('max_identifier_length')::integer",
                    &[],
                )
                .await
                .map_err(query_failed)?
                .get::<_, i32>(0);
            if channel.len() > limit as usize {
                return Err(Error::QueryFailed(format!(
                    "Channel name exceeds the server's {limit}-byte identifier limit"
                )));
            }
        }
        let sql = format!("LISTEN \"{}\"", channel.replace('"', "\"\""));
        client.batch_execute(&sql).await.map_err(query_failed)
    };
    let drive = async {
        let mut stream = futures_util::stream::poll_fn(|cx| conn.poll_message(cx));
        while let Some(msg) = stream.next().await {
            if let AsyncMessage::Notification(n) = msg.map_err(query_failed)? {
                events
                    .send(Notification {
                        channel: n.channel().into(),
                        payload: n.payload().into(),
                    })
                    .await
                    .map_err(|_| closed())?;
            }
        }
        Err(closed())
    };
    tokio::pin!(drive);
    tokio::select! {
        result = &mut drive => return result,
        result = subscribe => result?,
    }
    ready.send_replace(Some(Ok(())));
    drive.await
}
