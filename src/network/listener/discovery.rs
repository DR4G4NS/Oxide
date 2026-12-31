//! ArcNet sends a compact reply on the game socket. Its separate LAN
//! listener transmits the complete backing array of the same listing.
use super::{Administration, DiscoveryWindow, GameMode, GameState, ServerInfo};
use socket2::{Domain, Protocol, Socket, Type};
use std::{
    io,
    net::{Ipv4Addr, SocketAddrV4},
    sync::{atomic::Ordering, Arc},
    time::Instant,
};
use tokio::net::UdpSocket;
use tracing::{error, info, warn};

pub(super) const PORT: u16 = 20151;
const GROUP: Ipv4Addr = Ipv4Addr::new(227, 2, 7, 7);
const CAPACITY: usize = 500;

fn bind(port: u16) -> io::Result<UdpSocket> {
    let socket = Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP))?;
    // Java MulticastSocket enables SO_REUSEADDR before binding. Several
    // matches on a LAN host can share this port, each retaining its own
    // game port and discovery quota.
    socket.set_reuse_address(true)?;
    socket.bind(&SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, port).into())?;
    socket.set_nonblocking(true)?;
    let _ = socket.set_broadcast(true);
    if let Err(error) = socket.join_multicast_v4(&GROUP, &Ipv4Addr::UNSPECIFIED) {
        warn!("Could not join multicast discovery on the default interface: {error}");
    }
    #[cfg(target_os = "linux")]
    for ip in local_ipv4_interfaces() {
        let _ = socket.join_multicast_v4(&GROUP, &ip);
    }
    UdpSocket::from_std(socket.into())
}

pub(super) async fn serve(
    state: GameState,
    admin: Administration,
    port: u16,
    quota: Arc<parking_lot::Mutex<DiscoveryWindow>>,
) {
    let socket = match bind(PORT) {
        Ok(socket) => socket,
        Err(error) => {
            warn!("Could not bind multicast discovery on port {PORT}: {error}");
            return;
        }
    };
    info!("Multicast LAN discovery listening on {GROUP}:{PORT}");
    serve_lan_discovery(socket, state, admin, port, quota).await;
}

async fn serve_lan_discovery(
    socket: UdpSocket,
    state: GameState,
    admin: Administration,
    port: u16,
    quota: Arc<parking_lot::Mutex<DiscoveryWindow>>,
) {
    let mut buf = [0u8; 512];
    loop {
        let source = match socket.recv_from(&mut buf).await {
            Ok((_, source)) => source,
            Err(error) => {
                error!("Multicast receive error: {error}");
                continue;
            }
        };
        if !state.is_hosting.load(Ordering::Acquire)
            || !quota.lock().allow(source.ip(), Instant::now())
        {
            continue;
        }
        let reply = lan_data(&ServerInfo::from(&admin), &state, &admin, port);
        if let Err(error) = socket.send_to(&reply, source).await {
            warn!("Could not answer multicast discovery from {source}: {error}");
        }
    }
}

fn lan_data(info: &ServerInfo, state: &GameState, admin: &Administration, port: u16) -> Vec<u8> {
    let mut bytes = encode_server_info(info, state, admin, port);
    bytes.resize(CAPACITY, 0);
    bytes
}

impl From<&Administration> for ServerInfo {
    fn from(admin: &Administration) -> Self {
        Self {
            name: admin.server_name(),
            description: admin.server_description(),
            build: admin.server_build(),
            version_type: admin.server_version_type(),
        }
    }
}

pub fn encode_server_info(
    info: &ServerInfo,
    state: &GameState,
    admin: &Administration,
    port: u16,
) -> Vec<u8> {
    let mut out = Vec::with_capacity(CAPACITY);
    write_discovery_string(&mut out, &info.name, 100);
    if let Some(title) = state.map_title.read().as_ref() {
        write_discovery_string(&mut out, title, 64);
    } else {
        write_discovery_string(&mut out, &state.map_name.read(), 64);
    }
    out.extend_from_slice(&(state.players_count.load(Ordering::Relaxed) as i32).to_be_bytes());
    out.extend_from_slice(&(state.wave.load(Ordering::Relaxed) as i32).to_be_bytes());
    out.extend_from_slice(&info.build.to_be_bytes());
    write_discovery_string(&mut out, &info.version_type, 32);
    let (mode, mode_name) = state
        .discovery_mode
        .read()
        .clone()
        .unwrap_or_else(|| (*state.mode.read(), String::new()));
    out.push(match mode {
        GameMode::Survival => 0,
        GameMode::Sandbox => 1,
        GameMode::Attack => 2,
        GameMode::Pvp => 3,
        GameMode::Editor => 4,
    });
    out.extend_from_slice(&(admin.get_player_limit() as i32).to_be_bytes());
    let description = if info.description == "off" {
        ""
    } else {
        &info.description
    };
    write_discovery_string(&mut out, description, 100);
    write_discovery_string(&mut out, &mode_name, 50);
    out.extend_from_slice(&(port as i16).to_be_bytes());
    out
}

fn write_discovery_string(out: &mut Vec<u8>, value: &str, max: usize) {
    // NetworkIO limits the encoded bytes, even at a split UTF-8 character.
    // The receiving JAR replaces a truncated final sequence on decoding.
    let end = value.len().min(max).min(u8::MAX as usize);
    out.push(end as u8);
    out.extend_from_slice(&value.as_bytes()[..end]);
}

#[cfg(target_os = "linux")]
fn local_ipv4_interfaces() -> Vec<Ipv4Addr> {
    let mut addrs = Vec::new();
    if let Ok(content) = std::fs::read_to_string("/proc/net/fib_trie") {
        let lines: Vec<_> = content.lines().collect();
        for (i, line) in lines.iter().enumerate() {
            if line.contains("/32 host LOCAL") && i > 0 {
                let prev = lines[i - 1].trim();
                if let Some(ip_str) = prev.strip_prefix("|-- ") {
                    if let Ok(ip) = ip_str.parse::<Ipv4Addr>() {
                        if !ip.is_loopback() && !ip.is_unspecified() && !addrs.contains(&ip) {
                            addrs.push(ip);
                        }
                    }
                }
            }
        }
    }
    addrs
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, path::Path, time::Duration};

    #[test]
    fn discovery_limits_each_encoded_field_and_pads_only_the_lan_reply() {
        let state = GameState::new();
        let path = Path::new("target").join(format!("discovery-{}.json", rand::random::<u64>()));
        let admin = Administration::with_file(path.clone());
        admin.set_player_limit(20);
        let mut data = Vec::new();
        let modes = [
            GameMode::Survival,
            GameMode::Sandbox,
            GameMode::Attack,
            GameMode::Pvp,
            GameMode::Editor,
        ];
        for mode in modes {
            for trial in 0..=6 {
                let field = |limit: usize, normal: &str| {
                    if trial == 0 {
                        normal.to_owned()
                    } else {
                        format!("{}🌋☃", "x".repeat(limit + 1 - trial))
                    }
                };
                let info = ServerInfo {
                    name: field(100, "Oxide"),
                    description: field(100, "off"),
                    version_type: field(32, "official"),
                    ..Default::default()
                };
                state.start_hosting(field(64, "maze"), mode);
                state.wave.store(123, Ordering::Relaxed);
                state.players_count.store(7, Ordering::Relaxed);
                *state.discovery_mode.write() = Some((mode, field(50, "")));
                let port = [7123, 1, 6567, 32767, 32768, 49153, 65535][trial];
                let udp = encode_server_info(&info, &state, &admin, port);
                let lan = lan_data(&info, &state, &admin, port);
                assert_eq!(lan.len(), 500);
                assert!(lan.starts_with(&udp));
                assert!(lan[udp.len()..].iter().all(|b| *b == 0));
                if trial == 2 {
                    assert_eq!(&udp[99..103], &[b'x', 0xf0, 64, b'x']);
                }
                for reply in [udp, lan] {
                    data.extend((reply.len() as u16).to_be_bytes());
                    data.extend(reply);
                }
            }
        }
        fs::remove_file(path).unwrap();
        if let Some(dir) = std::env::var_os("OXIDE_RPC_FIXTURES") {
            fs::write(Path::new(&dir).join("discovery.bin"), data).unwrap();
        }
    }

    #[tokio::test]
    async fn simultaneous_matches_can_listen_on_the_same_discovery_port() {
        let one = bind(0).unwrap();
        let port = one.local_addr().unwrap().port();
        let other = bind(port).unwrap();
        assert_eq!(other.local_addr().unwrap(), one.local_addr().unwrap());
    }

    #[tokio::test]
    async fn game_and_discovery_sockets_share_the_per_address_quota() {
        use crate::network::listener::NetworkListener;

        let local = SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0);
        let game = Arc::new(UdpSocket::bind(local).await.unwrap());
        let multiplayer = game.local_addr().unwrap();
        let lan = bind(0).unwrap();
        let endpoint = SocketAddrV4::new(Ipv4Addr::LOCALHOST, lan.local_addr().unwrap().port());
        let state = GameState::new();
        state.start_hosting("maze".into(), GameMode::Survival);
        let admin = Administration::with_file(
            Path::new("target").join(format!("discovery-{}.json", rand::random::<u64>())),
        );
        let listener = NetworkListener::new(multiplayer.port(), state.clone(), admin.clone());
        let quota = Arc::new(parking_lot::Mutex::new(DiscoveryWindow::new()));
        let expected =
            encode_server_info(&listener.server_info, &state, &admin, multiplayer.port());
        let _task = NetworkListener::spawn_udp(
            listener.state.clone(),
            listener.admin.clone(),
            game,
            Default::default(),
            quota.clone(),
            Default::default(),
        );
        let lan_task = tokio::spawn(serve_lan_discovery(
            lan,
            state.clone(),
            admin,
            multiplayer.port(),
            quota,
        ));
        let mut buf = [0u8; 1024];
        state.stop_hosting();
        let quiet = UdpSocket::bind(local).await.unwrap();
        for destination in [multiplayer, endpoint.into()] {
            quiet.send_to(&[254, 1], destination).await.unwrap();
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(150), quiet.recv_from(&mut buf))
                .await
                .is_err()
        );
        // A stopped listener must not spend the next round's discovery quota.
        state.start_hosting("maze".into(), GameMode::Survival);
        for step in 0..6 {
            let client = UdpSocket::bind(local).await.unwrap();
            let destination = if step % 2 == 0 {
                multiplayer
            } else {
                endpoint.into()
            };
            client.send_to(&[254, 1], destination).await.unwrap();
            if step == 5 {
                assert!(tokio::time::timeout(
                    Duration::from_millis(100),
                    client.recv_from(&mut buf)
                )
                .await
                .is_err());
                continue;
            }
            let (n, from) =
                tokio::time::timeout(Duration::from_secs(2), client.recv_from(&mut buf))
                    .await
                    .unwrap()
                    .unwrap();
            assert_eq!(from, destination);
            assert_eq!(
                n,
                if step % 2 == 0 {
                    expected.len()
                } else {
                    CAPACITY
                }
            );
            assert_eq!(&buf[..expected.len()], expected);
            assert!(buf[expected.len()..n].iter().all(|&b| b == 0));
        }
        lan_task.abort();
    }

    #[test]
    fn quota_starts_at_first_query_after_idle_time() {
        let mut quota = DiscoveryWindow::new();
        let ip = Ipv4Addr::LOCALHOST.into();
        let first = quota.started + Duration::from_millis(950);
        for _ in 0..5 {
            assert!(quota.allow(ip, first));
        }
        assert!(!quota.allow(ip, first + Duration::from_millis(51)));
        assert!(quota.allow(ip, first + Duration::from_millis(1001)));
    }
}
