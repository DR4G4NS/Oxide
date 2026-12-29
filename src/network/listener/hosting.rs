//! Bound transports and accepted sockets belong to a hosting session.
//! The simulation and the command queue survive stopping that session.
use super::{
    endpoints, Administration, Arc, DashMap, NetworkListener, PendingConnection, SocketAddr,
    TcpListener, UdpSocket, WorldStore,
};
use crate::{network::world::RuntimeCommand, state::CampaignCommand};
use std::io;
use tokio::{sync::oneshot, task::JoinHandle};

/// Bind both protocols before changing maps. A failed bind or a rejected
/// host command drops these sockets without publishing any new state.
pub(crate) struct Bound {
    pub(super) address: SocketAddr,
    tcp: TcpListener,
    udp: Arc<UdpSocket>,
    datagrams: Arc<std::net::UdpSocket>,
}

impl Bound {
    pub(super) async fn bind_game_port(address: SocketAddr) -> io::Result<Self> {
        let (tcp, udp) = endpoints::game_sockets(address).await?;
        let address = tcp.local_addr()?;
        udp.set_broadcast(true)?;
        let datagrams = Arc::new(udp.into_std()?);
        let udp = Arc::new(UdpSocket::from_std(datagrams.try_clone()?)?);
        Ok(Self {
            address,
            tcp,
            udp,
            datagrams,
        })
    }
}

struct Running {
    close: oneshot::Sender<()>,
    tcp: JoinHandle<()>,
    udp: JoinHandle<()>,
    lan: Option<JoinHandle<()>>,
}

pub(crate) struct Service {
    address: SocketAddr,
    running: Option<Running>,
    port_settings: Option<Administration>,
    // ArcNetProvider outlives the sockets it binds. A quick stop/host
    // pair does not grant a second discovery quota in the same window.
    pub(super) discovery: Arc<parking_lot::Mutex<super::DiscoveryWindow>>,
}

impl Service {
    pub(super) fn new(
        bound: Bound,
        store: &WorldStore,
        connections: &Arc<DashMap<i32, PendingConnection>>,
        admin: &Administration,
        port_updates: bool,
    ) -> Self {
        let mut service = Self {
            address: bound.address,
            running: None,
            port_settings: port_updates.then(|| admin.clone()),
            discovery: Arc::new(parking_lot::Mutex::new(super::DiscoveryWindow::new())),
        };
        service.listen(bound, store, connections, admin);
        service
    }

    pub(crate) async fn reserve_game_port(
        &self,
        command: &RuntimeCommand,
    ) -> io::Result<Option<Bound>> {
        if self.running.is_some()
            || !matches!(
                command,
                RuntimeCommand::HostMap { .. }
                    | RuntimeCommand::NextMap
                    | RuntimeCommand::Load(_)
                    | RuntimeCommand::LoadMsav(_)
                    | RuntimeCommand::LoadAutosave
                    | RuntimeCommand::Campaign(
                        CampaignCommand::Play { .. } | CampaignCommand::Launch { .. }
                    )
            )
        {
            return Ok(None);
        }
        let mut address = self.address;
        if let Some(admin) = &self.port_settings {
            address.set_port(admin.hosting().port);
        }
        Bound::bind_game_port(address).await.map(Some)
    }

    pub(crate) fn listen(
        &mut self,
        bound: Bound,
        store: &WorldStore,
        connections: &Arc<DashMap<i32, PendingConnection>>,
        admin: &Administration,
    ) {
        let Bound {
            address,
            tcp,
            udp,
            datagrams,
        } = bound;
        let state = store.load().game_state.clone();
        let quota = self.discovery.clone();
        let packets = NetworkListener::spawn_udp(
            state.clone(),
            admin.clone(),
            udp.clone(),
            connections.clone(),
            quota.clone(),
            store.registrations.clone(),
        );
        let lan = NetworkListener::spawn_multicast_discovery(state, admin.clone(), address, quota);
        let (close, request) = oneshot::channel();
        let accept = NetworkListener::spawn_tcp(
            admin.clone(),
            tcp,
            connections.clone(),
            store.clone(),
            udp,
            datagrams,
            request,
        );
        self.running = Some(Running {
            close,
            tcp: accept,
            udp: packets,
            lan,
        });
        tracing::info!("ArcNet TCP/UDP server listening on {}", address);
    }

    pub(crate) async fn stop(&mut self) {
        let Some(tasks) = self.running.take() else {
            return;
        };
        // Do not retain either socket or acknowledge stop until every
        // listener has released its handles, including clones held by TCP.
        let _ = tasks.close.send(());
        tasks.udp.abort();
        let _ = tasks.udp.await;
        if let Some(lan) = tasks.lan {
            lan.abort();
            let _ = lan.await;
        }
        if let Err(err) = tasks.tcp.await {
            tracing::warn!("TCP listener exited unexpectedly: {err}");
        }
    }
}
