//! ArcNet registers UDP against the same endpoint as the TCP handshake.
use socket2::{Domain, Protocol, Socket, Type};
use std::{io, net::SocketAddr};
use tokio::net::{TcpListener, UdpSocket};

fn ipv6(addr: SocketAddr, kind: Type, protocol: Protocol) -> io::Result<Socket> {
    let socket = Socket::new(Domain::IPV6, kind, Some(protocol))?;
    // Keep the family explicit, including for the wildcard. A second
    // representation of IPv4 addresses would also split admission quotas.
    socket.set_only_v6(true)?;
    socket.set_nonblocking(true)?;
    #[cfg(unix)]
    if kind == Type::STREAM {
        socket.set_reuse_address(true)?;
    }
    socket.bind(&addr.into())?;
    Ok(socket)
}

pub(super) async fn game_sockets(addr: SocketAddr) -> io::Result<(TcpListener, UdpSocket)> {
    // TCP and UDP have separate ephemeral port pools. Only a request for
    // port zero may pick a different port if the UDP side is occupied.
    let mut retries = 8;
    loop {
        let tcp = if addr.is_ipv6() {
            let socket = ipv6(addr, Type::STREAM, Protocol::TCP)?;
            socket.listen(1024)?;
            TcpListener::from_std(socket.into())?
        } else {
            TcpListener::bind(addr).await?
        };
        let selected = tcp.local_addr()?;
        let udp = if selected.is_ipv6() {
            ipv6(selected, Type::DGRAM, Protocol::UDP)
                .and_then(|socket| UdpSocket::from_std(socket.into()))
        } else {
            UdpSocket::bind(selected).await
        };
        match udp {
            Ok(udp) => return Ok((tcp, udp)),
            Err(error)
                if error.kind() == io::ErrorKind::AddrInUse && addr.port() == 0 && retries > 0 =>
            {
                retries -= 1;
            }
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        network::{
            codec::FRAMEWORK_MESSAGE_ID,
            listener::{DiscoveryWindow, NetworkListener, DISCOVER_HOST},
        },
        state::{administration::Administration, game_state::GameState},
    };
    use std::{path::Path, sync::Arc, time::Duration};

    #[tokio::test]
    async fn automatic_ports_are_shared_and_discovered_on_the_requested_interface() {
        for local in ["127.0.0.1:0", "[::1]:0"] {
            let addr = local.parse().unwrap();
            let (tcp, udp) = game_sockets(addr).await.unwrap();
            let actual = tcp.local_addr().unwrap();
            assert_ne!(actual.port(), 0);
            assert_eq!(actual.ip(), addr.ip());
            assert_eq!(udp.local_addr().unwrap(), actual);
            let admin = Administration::with_file(
                Path::new("target").join(format!("local-endpoint-{}.json", rand::random::<u64>())),
            );
            let state = GameState::new();
            state.start_hosting("maze".into(), crate::state::game_state::GameMode::Survival);
            let listener = NetworkListener::new(0, state, admin).with_bind_address(addr.ip());
            let _task = NetworkListener::spawn_udp(
                listener.state.clone(),
                listener.admin.clone(),
                Arc::new(udp),
                Default::default(),
                Arc::new(parking_lot::Mutex::new(DiscoveryWindow::new())),
                Default::default(),
            );
            let query = UdpSocket::bind(addr).await.unwrap();
            query
                .send_to(&[FRAMEWORK_MESSAGE_ID as u8, DISCOVER_HOST], actual)
                .await
                .unwrap();
            let mut reply = [0u8; 512];
            let (len, peer) =
                tokio::time::timeout(Duration::from_secs(3), query.recv_from(&mut reply))
                    .await
                    .unwrap()
                    .unwrap();
            assert_eq!(peer, actual);
            assert_eq!(&reply[len - 2..len], actual.port().to_be_bytes());
            drop(tcp);
            assert_eq!(
                game_sockets(actual).await.unwrap_err().kind(),
                io::ErrorKind::AddrInUse
            );
        }
    }
}
