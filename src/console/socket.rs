//! Optional single-operator TCP console. Vanilla has no authentication on
//! this channel. Resolve only loopback literals and the built-in localhost.
use super::{command::ServerCommand, handler::ConsoleHandler, journal::Mirror};
use std::{io, net::SocketAddr};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::{TcpListener, TcpStream},
    sync::broadcast,
};
use tracing::{info, warn};

const MAX_LINE: u64 = 65_536;

impl ConsoleHandler {
    /// Resolves only if the operator requests a clean shutdown. Cancelling
    /// the serving future drops the current peer and the listener together.
    pub async fn run_socket(&self, mirror: &Mirror) {
        let mut settings = self.admin.operator_settings();
        loop {
            let (endpoint, enabled) = {
                let config = settings.borrow_and_update();
                (config.endpoint(), config.socket_input)
            };
            let change = settings.wait_for(|next| next.endpoint() != endpoint);
            if let Some(addr) = endpoint {
                tokio::select! {
                    biased;
                    _ = change => continue,
                    result = self.serve_console(addr, mirror) => match result {
                        Ok(()) => return,
                        Err(err) => warn!("Cannot serve the command socket on {addr}: {err}"),
                    }
                }
                // Retry only on reconfiguration. An occupied command port
                // should never interfere with the game listener.
                let _ = settings.changed().await;
            } else {
                if enabled {
                    warn!("Ignoring non-local command socket address");
                }
                let _ = change.await;
            }
        }
    }

    async fn serve_console(&self, addr: SocketAddr, mirror: &Mirror) -> io::Result<()> {
        let listener = TcpListener::bind(addr).await?;
        info!(
            "Local command socket listening on {}",
            listener.local_addr()?
        );
        loop {
            let (client, peer) = listener.accept().await?;
            if !peer.ip().is_loopback() {
                continue;
            }
            let _ = client.set_nodelay(true);
            info!("Local operator connected from {peer}");
            match self.use_console(client, mirror.live.subscribe()).await {
                Ok(true) => return Ok(()),
                Ok(false) => info!("Local operator disconnected"),
                Err(error) => warn!("Closing command socket connection: {error}"),
            }
        }
    }

    async fn use_console(
        &self,
        mut client: TcpStream,
        mut messages: broadcast::Receiver<std::sync::Arc<str>>,
    ) -> io::Result<bool> {
        let (input, mut output) = client.split();
        let commands = async {
            let mut reader = BufReader::new(input);
            let mut line = String::new();
            loop {
                line.clear();
                let len = (&mut reader)
                    .take(MAX_LINE + 1)
                    .read_line(&mut line)
                    .await?;
                if len == 0 {
                    return Ok(false);
                }
                if len as u64 > MAX_LINE {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "operator command too long",
                    ));
                }
                if let Some(command) = ServerCommand::parse(&line) {
                    if self.handle_command(command).await {
                        return Ok(true);
                    }
                }
            }
        };
        let replies = async {
            loop {
                let line = messages.recv().await.map_err(io::Error::other)?;
                output.write_all(line.as_bytes()).await?;
                output.write_all(b"\n").await?;
            }
        };
        tokio::select! {
            result = commands => result,
            result = replies => result,
        }
    }
}
