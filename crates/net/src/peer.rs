//! One explicit exchange. No address publication, persistent
//! identity, peer directory or background listener. Welcome is receive-only.
use crate::{Consent, Endpoint, Error, Gate, Operation, Request, Route, Subsystem, TlsTrust};
use iroh::{
    endpoint::{presets, BindOpts, IncomingAddr},
    EndpointAddr, EndpointId, RelayMode, SecretKey,
};
use std::{
    net::{Ipv4Addr, SocketAddrV4},
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
use tokio::sync::{mpsc as channel, oneshot};

const ALPN: &[u8] = b"kassiber/psbt/1";
const PREFIX: &str = "kassiber-psbt:1:";
const LIMIT: usize = 128 * 1024;
pub const MAX_BOOK_BYTES: usize = 64 * 1024 * 1024;
#[derive(Clone, Copy)]
struct Protocol {
    alpn: &'static [u8],
    prefix: &'static str,
    magic: &'static [u8],
    exporter: &'static [u8],
    limit: usize,
}
const PSBT: Protocol = Protocol {
    alpn: ALPN,
    prefix: PREFIX,
    magic: b"psbt\xff",
    exporter: b"EXPORTER-Kassiber-PSBT-v1",
    limit: LIMIT,
};
pub const MAX_QUEUE_BYTES: usize = 16 * 1024 * 1024;
const QUEUE: Protocol = Protocol {
    alpn: b"kassiber/queue/1",
    prefix: "kassiber-queue:1:",
    magic: b"KBQ1",
    exporter: b"EXPORTER-Kassiber-Queue-v1",
    limit: MAX_QUEUE_BYTES,
};
const BOOKS: Protocol = Protocol {
    alpn: b"kassiber/books/1",
    prefix: "kassiber-books:1:",
    magic: b"age-encryption.org/v1\n",
    exporter: b"EXPORTER-Kassiber-Books-v1",
    limit: MAX_BOOK_BYTES,
};
const SETUP: Protocol = Protocol {
    alpn: b"kassiber/setup/2",
    prefix: "kassiber-setup:2:",
    magic: b"KBS2",
    exporter: b"EXPORTER-Kassiber-Setup-v2",
    limit: 0, // Separate, framed transport.
};
const WINDOW: Duration = Duration::from_secs(300);
const LEASE: Duration = Duration::from_secs(8);
type Outcome<T> = Result<T, Box<dyn std::error::Error + Send + Sync>>;

#[derive(Clone, Copy)]
struct Lan {
    ip: Ipv4Addr,
    prefix: u8,
}
impl Lan {
    fn contains(self, other: Ipv4Addr) -> bool {
        let mask = u32::MAX << (32 - self.prefix);
        let host = u32::from(other);
        (other.is_private() || (self.ip.is_loopback() && other.is_loopback()))
            && (host & mask) == (u32::from(self.ip) & mask)
            && host & !mask != 0
            && host & !mask != !mask
    }
}
fn interfaces(gate: &Gate) -> Vec<Lan> {
    if gate.observer != crate::Observer::Disabled {
        #[cfg(any(test, feature = "test-support"))]
        if gate.observer == crate::Observer::LoopbackAllowed {
            return vec![Lan {
                ip: Ipv4Addr::LOCALHOST,
                prefix: 8,
            }];
        }
        return vec![];
    }
    let mut list = Vec::new();
    for nic in netdev::get_interfaces()
        .into_iter()
        .filter(|n| n.is_up() && !n.is_loopback())
    {
        for net in nic.ipv4 {
            let ip = net.addr();
            if ip.is_private() && (8..=30).contains(&net.prefix_len()) {
                list.push(Lan {
                    ip,
                    prefix: net.prefix_len(),
                });
            }
        }
    }
    list.sort_by_key(|l| std::cmp::Reverse(l.prefix));
    list
}

#[cfg(test)]
fn invitation(value: &str) -> Result<(SocketAddrV4, EndpointId), Error> {
    parse_invitation(value, PREFIX)
}

fn parse_invitation(value: &str, prefix: &str) -> Result<(SocketAddrV4, EndpointId), Error> {
    let (host, id) = value
        .strip_prefix(prefix)
        .and_then(|v| v.split_once('/'))
        .ok_or(Error::InvalidEndpoint)?;
    let address = host
        .parse::<SocketAddrV4>()
        .map_err(|_| Error::InvalidEndpoint)?;
    if (!address.ip().is_private() && !address.ip().is_loopback())
        || address.port() < 1024
        || id.len() != 64
        || !id.bytes().all(|b| b.is_ascii_hexdigit())
        || host != address.to_string()
    {
        return Err(Error::InvalidEndpoint);
    }
    Ok((address, id.parse().map_err(|_| Error::InvalidEndpoint)?))
}

/// A transport is chosen for one exchange only. The receiver has to opt into
/// the matching mode independently. Never derive custom infrastructure from
/// an invitation, or fall back from a direct route to a relay.
enum Link {
    Local(Lan),
    Direct(SocketAddrV4),
    Relay {
        mode: RelayMode,
        selected: iroh::RelayUrl,
        custom: bool,
    },
}

fn public_socket(raw: &str) -> Result<SocketAddrV4, Error> {
    let addr: SocketAddrV4 = raw.parse().map_err(|_| Error::InvalidEndpoint)?;
    let ip = *addr.ip();
    let [a, b, c, _] = ip.octets();
    if addr.port() < 1024
        || addr.to_string() != raw
        || ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_documentation()
        || a == 0
        || a >= 224
        || (a == 100 && (64..128).contains(&b))
        || (a == 192 && b == 0 && c == 0)
        || (a == 198 && matches!(b, 18 | 19))
    {
        return Err(Error::InvalidEndpoint);
    }
    Ok(addr)
}

fn relay_endpoint(url: &iroh::RelayUrl) -> Result<Endpoint, Error> {
    Endpoint::new(
        url.host_str().ok_or(Error::InvalidEndpoint)?,
        url.port_or_known_default().ok_or(Error::InvalidEndpoint)?,
    )
}

fn remote_link(
    protocol: Protocol,
    mode: &str,
    address: &str,
    invitation: Option<&str>,
) -> Result<(Link, Option<EndpointAddr>), Error> {
    let invalid = || Error::InvalidEndpoint;
    let (destination, id) = match invitation {
        None => (None, None),
        Some(ticket) => {
            if ticket.len() > 512 {
                return Err(invalid());
            }
            let (kind, body) = ticket
                .strip_prefix(protocol.prefix)
                .and_then(|v| v.strip_prefix("remote:"))
                .and_then(|v| v.split_once(':'))
                .ok_or_else(invalid)?;
            let (host, id) = body.rsplit_once('/').ok_or_else(invalid)?;
            if kind != mode || id.len() != 64 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid());
            }
            (
                Some(host),
                Some(EndpointAddr::new(id.parse().map_err(|_| invalid())?)),
            )
        }
    };
    if mode == "direct" {
        let addr = public_socket(destination.unwrap_or(address))?;
        return Ok((Link::Direct(addr), id.map(|v| v.with_ip_addr(addr.into()))));
    }
    let custom = mode == "custom";
    let (mode, selected) = if custom {
        if address.len() > 255
            || !address.starts_with("https://")
            || !address.is_ascii()
            || address
                .bytes()
                .any(|b| b.is_ascii_whitespace() || b.is_ascii_control())
            || address.contains(['@', '?', '#', '\\'])
            || address[8..].trim_end_matches('/').contains('/')
        {
            return Err(invalid());
        }
        let url: iroh::RelayUrl = address.parse().map_err(|_| invalid())?;
        if url.scheme() != "https"
            || url.path() != "/"
            || destination.is_some_and(|s| s != url.to_string())
        {
            return Err(invalid());
        }
        relay_endpoint(&url)?;
        (RelayMode::custom([url.clone()]), url)
    } else if mode == "auto" {
        let map = RelayMode::Default.relay_map();
        let url = if let Some(raw) = destination {
            let url = raw.parse().map_err(|_| invalid())?;
            if !map.contains(&url) {
                return Err(invalid());
            }
            url
        } else {
            map.urls::<Vec<_>>()
                .into_iter()
                .next()
                .ok_or_else(invalid)?
        };
        (RelayMode::Default, url)
    } else {
        return Err(invalid());
    };
    let target = id.map(|v| v.with_relay_url(selected.clone()));
    Ok((
        Link::Relay {
            mode,
            selected,
            custom,
        },
        target,
    ))
}

pub enum Status {
    Starting,
    Inviting(String),
    Compare(String),
    Waiting,
    Ready,
    Sending,
    Received(Vec<u8>),
    Sent,
    Failed,
}

const BLOCK_WINDOW: Duration = Duration::from_secs(2 * 60 * 60);
const INDEX_HEADER: usize = 4 + 1 + 32 + 4 + 32;
const INDEX_ENTRY: usize = 4 + 32;
const MAX_INDEX: usize = INDEX_HEADER + 65536 * INDEX_ENTRY;
fn block_count(size: usize) -> Option<usize> {
    let entries = size.checked_sub(INDEX_HEADER)?;
    (size <= MAX_INDEX && entries > 0 && entries.is_multiple_of(INDEX_ENTRY))
        .then_some(entries / INDEX_ENTRY)
}
const MAX_BLOCK: usize = 256 * 1024;
type Plan = Box<dyn Fn(&[u8]) -> Option<Vec<u8>> + Send>;
type Accept = Box<dyn Fn(usize, &[u8]) -> bool + Send>;
pub struct Sink {
    pub plan: Plan,
    pub accept: Accept,
}
pub struct Source {
    pub index: Vec<u8>,
    pub read: Box<dyn Fn(usize) -> Option<Vec<u8>> + Send>,
}
enum Command {
    Confirm(Option<Sink>),
    Share(Vec<u8>),
    Queue([u8; 32], Vec<u8>),
    Blocks(Source),
}
pub struct Session {
    protocol: Protocol,
    id: String,
    start: Instant,
    sender: bool,
    status: Status,
    updates: mpsc::Receiver<Status>,
    commands: channel::Sender<Command>,
    cancel: Option<oneshot::Sender<()>>,
    lease: tokio::sync::watch::Sender<Instant>,
    gate: Gate,
}
impl Drop for Session {
    fn drop(&mut self) {
        if let Some(cancel) = self.cancel.take() {
            let _ = cancel.send(());
        }
    }
}

impl Session {
    /// Called only by the explicit invitation / join controls. A menu opening
    /// or a stored preference never calls this function.
    pub fn start(
        gate: Gate,
        invitation_text: Option<&str>,
        local: Option<&str>,
    ) -> Result<Self, Error> {
        Self::open(PSBT, gate, invitation_text, local)
    }

    pub fn start_books(
        gate: Gate,
        invitation: Option<&str>,
        local: Option<&str>,
    ) -> Result<Self, Error> {
        Self::open(BOOKS, gate, invitation, local)
    }

    fn open(
        protocol: Protocol,
        gate: Gate,
        invitation_text: Option<&str>,
        local: Option<&str>,
    ) -> Result<Self, Error> {
        if invitation_text.is_some() == local.is_some()
            || invitation_text.is_some_and(|s| s.len() > 160)
        {
            return Err(Error::InvalidEndpoint);
        }
        let target = invitation_text
            .map(|s| parse_invitation(s, protocol.prefix))
            .transpose()?;
        check_online(&gate)?;
        let lan = interfaces(&gate)
            .into_iter()
            .find(|lan| match target {
                Some((addr, _)) => lan.contains(*addr.ip()),
                None => local == Some(lan.ip.to_string().as_str()),
            })
            .ok_or(Error::InvalidEndpoint)?;
        Self::spawn(
            protocol,
            gate,
            Link::Local(lan),
            target.map(|(addr, id)| EndpointAddr::new(id).with_ip_addr(addr.into())),
        )
    }

    pub fn book_link(
        gate: Gate,
        setup: bool,
        mode: &str,
        address: &str,
        invitation: Option<&str>,
    ) -> Result<Self, Error> {
        let protocol = if setup { SETUP } else { BOOKS };
        Self::link(protocol, gate, mode, address, invitation)
    }

    pub fn queue_link(
        gate: Gate,
        mode: &str,
        address: &str,
        invitation: Option<&str>,
    ) -> Result<Self, Error> {
        Self::link(QUEUE, gate, mode, address, invitation)
    }
    fn link(
        protocol: Protocol,
        gate: Gate,
        mode: &str,
        address: &str,
        invitation: Option<&str>,
    ) -> Result<Self, Error> {
        if mode == "lan" {
            return Self::open(
                protocol,
                gate,
                invitation,
                invitation.is_none().then_some(address),
            );
        }
        let (link, target) = remote_link(protocol, mode, address, invitation)?;
        check_online(&gate)?;
        if gate.observer != crate::Observer::Disabled {
            return Err(Error::InvalidEndpoint);
        }
        Self::spawn(protocol, gate, link, target)
    }

    /// Explicit local interface selection before starting a listener.
    pub fn networks(gate: &Gate) -> Result<Vec<String>, Error> {
        check_online(gate)?;
        Ok(interfaces(gate)
            .into_iter()
            .map(|l| l.ip.to_string())
            .collect())
    }

    fn spawn(
        protocol: Protocol,
        gate: Gate,
        link: Link,
        target: Option<EndpointAddr>,
    ) -> Result<Self, Error> {
        let key = SecretKey::generate();
        let id = key.public().to_string();
        let sender = target.is_none();
        let endpoint = match &link {
            Link::Local(lan) => match target.as_ref().and_then(|a| a.ip_addrs().next()) {
                Some(addr) => Endpoint::new(&addr.ip().to_string(), addr.port())?,
                None => Endpoint {
                    host: lan.ip.to_string(),
                    port: 0,
                },
            },
            Link::Direct(addr) => Endpoint::new(&addr.ip().to_string(), addr.port())?,
            Link::Relay { selected, .. } => relay_endpoint(selected)?,
        };
        let request = Request::new(Subsystem::Sync, endpoint, TlsTrust::BundledRoots)
            .with_action_binding(*key.public().as_bytes());
        let consent = Consent::explicit_trigger(&request);
        let route = gate.authorize(request, Some(consent))?;
        gate.observe(&route.request, &route.request.endpoint, Operation::Connect);
        let (cmd, rx) = channel::channel(2);
        let (tx, updates) = mpsc::channel();
        let (cancel, stop) = oneshot::channel();
        let start = Instant::now();
        let (lease, watch) = tokio::sync::watch::channel(start);
        std::thread::Builder::new()
            .name("device-exchange".into())
            .spawn(move || {
                let run = || -> Outcome<()> {
                    let rt = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()?;
                    rt.block_on(async {
                        let guard = async {
                            loop {
                                tokio::time::sleep(Duration::from_millis(250)).await;
                                if watch.borrow().elapsed() >= LEASE || route.check().is_err() {
                                    break;
                                }
                            }
                        };
                        let exchange = transfer(protocol, link, key, target, &route, rx, &tx);
                        tokio::select! {
                            biased;
                            _ = stop => Ok(()),
                            _ = guard => Err("session closed".into()),
                            result = tokio::time::timeout(if protocol.magic==SETUP.magic {BLOCK_WINDOW} else {WINDOW}, exchange) => result?,
                        }
                    })
                };
                if run().is_err() {
                    let _ = tx.send(Status::Failed);
                }
            })
            .map_err(|_| Error::InvalidEndpoint)?;
        Ok(Self {
            protocol,
            id,
            start,
            sender,
            status: Status::Starting,
            updates,
            commands: cmd,
            cancel: Some(cancel),
            lease,
            gate,
        })
    }
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn seconds(&self) -> u64 {
        (if self.protocol.magic == SETUP.magic
            && matches!(
                self.status,
                Status::Sending | Status::Received(_) | Status::Sent
            )
        {
            BLOCK_WINDOW
        } else {
            WINDOW
        })
        .as_secs()
        .saturating_sub(self.start.elapsed().as_secs())
    }
    pub fn idle_remaining(&self) -> Duration {
        LEASE.saturating_sub(self.lease.borrow().elapsed())
    }
    pub fn poll(&mut self) -> &Status {
        if self.cancel.is_none()
            || self.seconds() == 0
            || check_online(&self.gate).is_err()
            || self.lease.borrow().elapsed() >= LEASE
        {
            if let Some(cancel) = self.cancel.take() {
                let _ = cancel.send(());
            }
            self.status = Status::Failed;
        } else {
            self.lease.send_replace(Instant::now());
            while let Ok(next) = self.updates.try_recv() {
                self.status = next;
            }
        }
        &self.status
    }
    pub fn confirm(&mut self, code: &str) -> Result<(), Error> {
        self.confirm_inner(code, None)
    }
    pub fn receive_blocks(&mut self, code: &str, sink: Sink) -> Result<(), Error> {
        self.confirm_inner(code, Some(sink))
    }
    fn confirm_inner(&mut self, code: &str, sink: Option<Sink>) -> Result<(), Error> {
        if (!self.sender && self.protocol.magic == SETUP.magic) != sink.is_some()
            || !matches!(self.poll(),Status::Compare(shown) if shown==code)
        {
            return Err(Error::InvalidEndpoint);
        }
        self.commands
            .try_send(Command::Confirm(sink))
            .map_err(|_| Error::InvalidEndpoint)?;
        self.status = Status::Waiting;
        Ok(())
    }
    pub fn share_blocks(&mut self, source: Source) -> Result<(), Error> {
        if !self.sender
            || self.protocol.magic != SETUP.magic
            || !matches!(self.poll(), Status::Ready)
            || !source.index.starts_with(SETUP.magic)
            || block_count(source.index.len()).is_none()
        {
            return Err(Error::InvalidEndpoint);
        }
        self.commands
            .try_send(Command::Blocks(source))
            .map_err(|_| Error::InvalidEndpoint)?;
        self.status = Status::Sending;
        Ok(())
    }
    pub fn exchange_queue(&mut self, scope: [u8; 32], data: Vec<u8>) -> Result<(), Error> {
        if self.protocol.magic != QUEUE.magic
            || data.is_empty()
            || data.len() > MAX_QUEUE_BYTES
            || !matches!(self.poll(), Status::Ready)
        {
            return Err(Error::InvalidEndpoint);
        }
        self.commands
            .try_send(Command::Queue(scope, data))
            .map_err(|_| Error::InvalidEndpoint)?;
        self.status = Status::Sending;
        Ok(())
    }
    pub fn share(&mut self, data: Vec<u8>) -> Result<(), Error> {
        if !self.sender
            || !matches!(self.poll(), Status::Ready)
            || self.protocol.magic == SETUP.magic
            || self.protocol.magic == QUEUE.magic
            || data.len() > self.protocol.limit
            || !data.starts_with(self.protocol.magic)
        {
            return Err(Error::InvalidEndpoint);
        }
        self.commands
            .try_send(Command::Share(data))
            .map_err(|_| Error::InvalidEndpoint)?;
        self.status = Status::Sending;
        Ok(())
    }
}
fn check_online(gate: &Gate) -> Result<(), Error> {
    if crate::no_egress() {
        return Err(Error::NoEgress);
    }
    match (gate.offline)() {
        crate::Offline::Online => Ok(()),
        crate::Offline::Offline => Err(Error::Offline),
        crate::Offline::Unavailable => Err(Error::OfflineUnavailable),
    }
}

// Iroh prefers the hybrid exchange but also advertises classical groups.
// Restrict both sides of this exchange without changing any other TLS client.
fn peer_crypto() -> Outcome<Arc<rustls::crypto::CryptoProvider>> {
    let mut provider = iroh::tls::default_provider();
    let groups = &mut Arc::make_mut(&mut provider).kx_groups;
    groups.retain(|group| group.name() == rustls::NamedGroup::X25519MLKEM768);
    if groups.is_empty() {
        return Err("hybrid key exchange unavailable".into());
    }
    Ok(provider)
}

async fn transfer(
    protocol: Protocol,
    link: Link,
    key: SecretKey,
    target: Option<EndpointAddr>,
    route: &Route,
    mut commands: channel::Receiver<Command>,
    events: &mpsc::Sender<Status>,
) -> Outcome<()> {
    route.check()?;
    let builder = iroh::Endpoint::builder(presets::Minimal)
        .crypto_provider(peer_crypto()?)
        .secret_key(key)
        .clear_address_lookup()
        .portmapper_config(iroh::endpoint::PortmapperConfig::Disabled)
        .alpns(if target.is_none() {
            vec![protocol.alpn.to_vec()]
        } else {
            vec![]
        });
    let builder = match &link {
        Link::Local(lan) => builder
            .relay_mode(RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr_with_opts(
                (lan.ip, 0),
                BindOpts::default()
                    .set_prefix_len(lan.prefix)
                    .set_is_default_route(false),
            )?,
        Link::Direct(addr) => builder
            .relay_mode(RelayMode::Disabled)
            .clear_ip_transports()
            .bind_addr((
                Ipv4Addr::UNSPECIFIED,
                if target.is_none() { addr.port() } else { 0 },
            ))?,
        Link::Relay { mode, .. } => builder.relay_mode(mode.clone()),
    };
    let ep = builder.bind().await?;
    let sockets = ep.bound_sockets();
    if let Link::Local(lan) = &link {
        if sockets.len() != 1
            || sockets[0].ip() != lan.ip
            || ep.addr().relay_urls().next().is_some()
        {
            return Err("unexpected binding".into());
        }
    }
    route.check()?;
    let (conn, endpoint) = if let Some(remote) = target.as_ref() {
        let endpoint = route.request.endpoint.clone();
        route
            .gate
            .ledger
            .record(&route.request, &endpoint, Operation::Connect, 0);
        let conn = ep.connect(remote.clone(), protocol.alpn).await?;
        if conn.remote_id() != remote.id {
            return Err("wrong peer".into());
        }
        (conn, endpoint)
    } else {
        let ticket = match &link {
            Link::Local(_) => format!("{}{}/{}", protocol.prefix, sockets[0], ep.id()),
            Link::Direct(addr) => {
                if sockets.len() != 1 || sockets[0].port() != addr.port() {
                    return Err("unexpected binding".into());
                }
                format!("{}remote:direct:{addr}/{}", protocol.prefix, ep.id())
            }
            Link::Relay { custom, mode, .. } => {
                tokio::time::timeout(Duration::from_secs(30), ep.online()).await?;
                let addr = ep.addr();
                let relay = addr.relay_urls().next().ok_or("no relay")?;
                if !mode.relay_map().contains(relay) {
                    return Err("unexpected relay".into());
                }
                let name = if *custom { "custom" } else { "auto" };
                format!("{}remote:{name}:{relay}/{}", protocol.prefix, ep.id())
            }
        };
        events.send(Status::Inviting(ticket))?;
        let incoming = ep.accept().await.ok_or("closed")?;
        let peer = match incoming.remote_addr() {
            IncomingAddr::Ip(addr) => {
                if let Link::Local(lan) = &link {
                    let std::net::IpAddr::V4(ip) = addr.ip() else {
                        return Err("wrong network".into());
                    };
                    if !lan.contains(ip) {
                        return Err("wrong network".into());
                    }
                }
                Endpoint::new(&addr.ip().to_string(), addr.port())?
            }
            IncomingAddr::Relay { url, .. } => {
                let Link::Relay { mode, .. } = &link else {
                    return Err("direct only".into());
                };
                if !mode.relay_map().contains(&url) {
                    return Err("unexpected relay".into());
                }
                relay_endpoint(&url)?
            }
            _ => return Err("unexpected route".into()),
        };
        route.check()?;
        route
            .gate
            .ledger
            .record(&route.request, &peer, Operation::Connect, 0);
        (incoming.await?, peer)
    };
    let (sender, receiver) = if target.is_none() {
        (ep.id(), conn.remote_id())
    } else {
        (conn.remote_id(), ep.id())
    };
    let context = [sender.as_bytes().as_slice(), receiver.as_bytes().as_slice()].concat();
    let mut tag = [0; 6];
    conn.export_keying_material(&mut tag, protocol.exporter, &context)
        .map_err(|_| "no code")?;
    events.send(Status::Compare(format!(
        "{:02X}{:02X} {:02X}{:02X} {:02X}{:02X}",
        tag[0], tag[1], tag[2], tag[3], tag[4], tag[5]
    )))?;
    let flow = async {
        let command = tokio::select! {
            _ = conn.closed() => return Err("peer disconnected".into()),
            cmd = commands.recv() => cmd,
        };
        let Some(Command::Confirm(sink)) = command else {
            return Err("unconfirmed".into());
        };
        route.check()?;
        if protocol.magic == QUEUE.magic {
            // Neither side sends its queue until both confirm, both release
            // and the two session-specific book bindings agree.
            let host = target.is_none();
            let (mut out, mut input) = if host {
                conn.accept_bi().await?
            } else {
                conn.open_bi().await?
            };
            out.write_all(b"OK").await?;
            let mut ok = [0; 2];
            input.read_exact(&mut ok).await?;
            if &ok != b"OK" {
                return Err("unconfirmed".into());
            }
            events.send(Status::Ready)?;
            let cmd = tokio::select! {
                _ = conn.closed() => return Err("peer disconnected".into()),
                cmd = commands.recv() => cmd,
            };
            let Some(Command::Queue(scope, bytes)) = cmd else {
                return Err("cancelled".into());
            };
            // Role separation also prevents a peer from echoing our proof.
            let proof = |role: bool| -> Outcome<[u8; 32]> {
                let mut tag = [0; 32];
                let label = if role {
                    b"EXPORTER-Kassiber-Queue-Host-v1".as_slice()
                } else {
                    b"EXPORTER-Kassiber-Queue-Guest-v1".as_slice()
                };
                conn.export_keying_material(&mut tag, label, &scope)
                    .map_err(|_| "no binding")?;
                Ok(tag)
            };
            route.check()?;
            out.write_all(&proof(host)?).await?;
            let mut remote = [0; 32];
            input.read_exact(&mut remote).await?;
            if remote != proof(!host)? {
                return Err("scope mismatch".into());
            }
            route.check()?;
            route
                .gate
                .observe(&route.request, &endpoint, Operation::Write);
            let send = async {
                out.write_all(&(bytes.len() as u32).to_be_bytes()).await?;
                out.write_all(&bytes).await?;
                route
                    .gate
                    .ledger
                    .record(&route.request, &endpoint, Operation::Write, bytes.len());
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(())
            };
            let receive = async {
                let mut len = [0; 4];
                input.read_exact(&mut len).await?;
                let size = u32::from_be_bytes(len) as usize;
                if !(1..=MAX_QUEUE_BYTES).contains(&size) {
                    return Err("bad length".into());
                }
                let mut payload = vec![0; size];
                input.read_exact(&mut payload).await?;
                Ok::<_, Box<dyn std::error::Error + Send + Sync>>(payload)
            };
            let (_, payload) = tokio::try_join!(send, receive)?;
            route.check()?;
            out.write_all(b"ACK").await?;
            out.finish()?;
            if input.read_to_end(3).await? != b"ACK" {
                return Err("no acknowledgement".into());
            }
            let _ = tokio::time::timeout(Duration::from_secs(2), out.stopped()).await;
            return Ok(Status::Received(payload));
        }
        if target.is_none() {
            let (mut output, mut ack) = conn.accept_bi().await?;
            let mut ok = [0; 2];
            ack.read_exact(&mut ok).await?;
            if &ok != b"OK" {
                return Err("unconfirmed".into());
            }
            events.send(Status::Ready)?;
            let command = tokio::select! {
                _ = conn.closed() => return Err("peer disconnected".into()),
                cmd = commands.recv() => cmd,
            };
            route.check()?;
            route
                .gate
                .observe(&route.request, &endpoint, Operation::Write);
            let mut sent = 0;
            match command {
                Some(Command::Share(bytes)) if protocol.magic != SETUP.magic => {
                    output.write_all(&bytes).await?;
                    sent = bytes.len();
                }
                Some(Command::Blocks(source)) if protocol.magic == SETUP.magic => {
                    let index = &source.index;
                    output
                        .write_all(&(index.len() as u32).to_be_bytes())
                        .await?;
                    output.write_all(index).await?;
                    sent += index.len() + 4;
                    // One decision per offered block. A peer can never request a
                    // hash, path or position outside the released snapshot.
                    let mut need = vec![0; block_count(index.len()).ok_or("bad index")?];
                    ack.read_exact(&mut need).await?;
                    for (i, flag) in need.into_iter().enumerate() {
                        if flag == 0 {
                            continue;
                        }
                        if flag != 1 {
                            return Err("bad request".into());
                        }
                        route.check()?;
                        let bytes = (source.read)(i).ok_or("missing block")?;
                        if bytes.is_empty() || bytes.len() > MAX_BLOCK {
                            return Err("bad block".into());
                        }
                        output
                            .write_all(&(bytes.len() as u32).to_be_bytes())
                            .await?;
                        output.write_all(&bytes).await?;
                        sent += 4 + bytes.len();
                    }
                }
                _ => return Err("cancelled".into()),
            }
            route
                .gate
                .ledger
                .record(&route.request, &endpoint, Operation::Write, sent);
            output.finish()?;
            if ack.read_to_end(3).await? != b"ACK" {
                return Err("no acknowledgement".into());
            }
            Ok::<_, Box<dyn std::error::Error + Send + Sync>>(Status::Sent)
        } else {
            let (mut ack, mut input) = conn.open_bi().await?;
            ack.write_all(b"OK").await?;
            let bytes = if let Some(sink) = sink {
                let mut len = [0; 4];
                input.read_exact(&mut len).await?;
                let size = u32::from_be_bytes(len) as usize;
                let count = block_count(size).ok_or("invalid index")?;
                let mut index = vec![0; size];
                input.read_exact(&mut index).await?;
                let need = (sink.plan)(&index).ok_or("invalid manifest")?;
                if need.len() != count {
                    return Err("invalid plan".into());
                }
                route.check()?;
                events.send(Status::Sending)?;
                ack.write_all(&need).await?;
                for (i, flag) in need.into_iter().enumerate() {
                    if flag == 0 {
                        continue;
                    }
                    route.check()?;
                    input.read_exact(&mut len).await?;
                    let n = u32::from_be_bytes(len) as usize;
                    if !(1..=MAX_BLOCK).contains(&n) {
                        return Err("bad block".into());
                    }
                    let mut data = vec![0; n];
                    input.read_exact(&mut data).await?;
                    if !(sink.accept)(i, &data) {
                        return Err("corrupt block".into());
                    }
                }
                if !input.read_to_end(1).await?.is_empty() {
                    return Err("trailing bytes".into());
                }
                Vec::new()
            } else {
                let data = input.read_to_end(protocol.limit).await?;
                if !data.starts_with(protocol.magic) {
                    return Err("wrong payload".into());
                }
                data
            };
            route.check()?;
            ack.write_all(b"ACK").await?;
            ack.finish()?;
            let _ = tokio::time::timeout(Duration::from_secs(2), ack.stopped()).await;
            Ok(Status::Received(bytes))
        }
    };
    let status = flow.await;
    conn.close(0u32.into(), b"");
    // Give Iroh a chance to deliver the close even when a scope check
    // failed before our last frame left the endpoint.
    if let Ok(status) = status {
        events.send(status)?;
        ep.close().await;
        return Ok(());
    }
    ep.close().await;
    Err("exchange failed".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Ledger, Offline};

    #[test]
    fn peer_provider_offers_only_hybrid_key_exchange() {
        let provider = peer_crypto().unwrap();
        assert_eq!(provider.kx_groups.len(), 1);
        assert_eq!(
            provider.kx_groups[0].name(),
            rustls::NamedGroup::X25519MLKEM768
        );
    }

    // Both endpoints use the same ALPN and valid Iroh identities.
    // Neither side may reach the comparison step over a classical channel.
    #[tokio::test(flavor = "current_thread")]
    async fn invitation_and_join_refuse_classical_peers_before_comparison() {
        async fn refuse(inviter: bool) {
            let gate = Gate::new(|| Offline::Online, Ledger::default()).with_test_observer(false);
            let classic = iroh::Endpoint::builder(presets::Minimal)
                .crypto_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .clear_address_lookup()
                .relay_mode(RelayMode::Disabled)
                .clear_ip_transports()
                .bind_addr_with_opts(
                    (Ipv4Addr::LOCALHOST, 0),
                    BindOpts::default()
                        .set_prefix_len(8)
                        .set_is_default_route(false),
                )
                .unwrap()
                .alpns(vec![ALPN.to_vec()])
                .bind()
                .await
                .unwrap();
            let mut session = if inviter {
                let mut host = Session::start(gate, None, Some("127.0.0.1")).unwrap();
                let (addr, id) = loop {
                    match host.poll() {
                        Status::Starting => tokio::time::sleep(Duration::from_millis(10)).await,
                        Status::Inviting(ticket) => break invitation(ticket).unwrap(),
                        _ => panic!("missing local invitation"),
                    }
                };
                let target = EndpointAddr::new(id).with_ip_addr(addr.into());
                assert!(classic.connect(target, ALPN).await.is_err());
                host
            } else {
                let ticket = format!("{PREFIX}{}/{}", classic.bound_sockets()[0], classic.id());
                let guest = Session::start(gate, Some(&ticket), None).unwrap();
                assert!(classic.accept().await.unwrap().await.is_err());
                guest
            };
            loop {
                match session.poll() {
                    Status::Failed => break,
                    Status::Starting | Status::Inviting(_) => {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                    _ => panic!("classical peer reached the pairing flow"),
                }
            }
            classic.close().await;
        }
        for inviter in [true, false] {
            tokio::time::timeout(Duration::from_secs(6), refuse(inviter))
                .await
                .expect("expected an explicit handshake rejection");
        }
    }

    #[test]
    fn accepting_a_ticket_is_local_and_non_lan_destinations_are_refused() {
        let gate = Gate::new(|| Offline::Online, Ledger::default()).with_test_observer(false);
        let id = SecretKey::generate().public();
        let ticket = |host: &str| format!("{PREFIX}{host}/{id}");
        let _ = Session::networks(&gate);
        let books = format!("{}127.0.0.1:34000/{id}", BOOKS.prefix);
        assert!(Session::start(gate.clone(), Some(&books), None).is_err());
        assert!(
            Session::start_books(gate.clone(), Some(&ticket("127.0.0.1:34000")), None).is_err()
        );
        assert_ne!(BOOKS.alpn, PSBT.alpn);
        assert_ne!(BOOKS.exporter, PSBT.exporter);
        assert!(invitation(&ticket("192.168.10.5:34000")).is_ok());
        for host in [
            "192.168.10.5:34000",
            "127.0.0.0:1234",
            "127.255.255.255:1234",
            "127.0.0.1:53",
            "localhost:4444",
            "8.8.8.8:4444",
            "[::1]:4444",
        ] {
            assert!(Session::start(gate.clone(), Some(&ticket(host)), None).is_err());
        }
        let lan = Lan {
            ip: Ipv4Addr::new(192, 168, 10, 5),
            prefix: 24,
        };
        assert!(lan.contains(Ipv4Addr::new(192, 168, 10, 6)));
        assert!(!lan.contains(Ipv4Addr::new(192, 168, 11, 6)));
        assert!(gate.attempts().records.is_empty());
    }
    #[test]
    fn no_listener_when_offline_or_unavailable() {
        for mode in [Offline::Offline, Offline::Unavailable] {
            let gate = Gate::new(move || mode, Ledger::default()).with_test_observer(false);
            assert!(Session::networks(&gate).is_err());
            assert!(Session::queue_link(gate.clone(), "lan", "127.0.0.1", None).is_err());
            assert!(Session::start_books(gate.clone(), None, Some("127.0.0.1")).is_err());
            assert!(Session::start(gate.clone(), None, Some("127.0.0.1")).is_err());
            assert!(gate.attempts().records.is_empty());
        }
    }
    #[test]
    fn queues_require_both_releases_and_a_matching_book_before_payloads() {
        #[track_caller]
        fn wait(s: &mut Session, ready: impl Fn(&Status) -> bool) {
            let start = Instant::now();
            while !ready(s.poll()) {
                assert!(start.elapsed() < Duration::from_secs(8));
                std::thread::sleep(Duration::from_millis(10))
            }
        }
        for same in [false, true] {
            let gate = Gate::new(|| Offline::Online, Ledger::default()).with_test_observer(false);
            let written = || {
                gate.attempts()
                    .records
                    .iter()
                    .any(|r| r.operation == Operation::Write)
            };
            let mut a = Session::queue_link(gate.clone(), "lan", "127.0.0.1", None).unwrap();
            wait(&mut a, |s| matches!(s, Status::Inviting(_)));
            let Status::Inviting(ticket) = a.poll() else {
                panic!()
            };
            assert!(Session::start(gate.clone(), Some(ticket), None).is_err());
            assert!(Session::start_books(gate.clone(), Some(ticket), None).is_err());
            let mut b = Session::queue_link(gate.clone(), "lan", "", Some(ticket)).unwrap();
            wait(&mut a, |s| matches!(s, Status::Compare(_)));
            wait(&mut b, |s| matches!(s, Status::Compare(_)));
            let Status::Compare(code) = b.poll() else {
                panic!()
            };
            let code = code.clone();
            a.confirm(&code).unwrap();
            assert!(a.exchange_queue([1; 32], vec![1]).is_err());
            b.confirm(&code).unwrap();
            for side in [&mut a, &mut b] {
                wait(side, |s| matches!(s, Status::Ready));
                assert!(side.share(b"KBQ1".to_vec()).is_err());
            }
            a.exchange_queue([1; 32], vec![10; 1024 * 1024]).unwrap();
            assert!(!written());
            b.exchange_queue(if same { [1; 32] } else { [2; 32] }, vec![20; 1024 * 1024])
                .unwrap();
            for (s, value) in [(&mut a, 20), (&mut b, 10)] {
                wait(s, |s| matches!(s, Status::Failed | Status::Received(_)));
                if same {
                    let Status::Received(bytes) = s.poll() else {
                        panic!()
                    };
                    assert_eq!(bytes.len(), 1024 * 1024);
                    assert!(bytes.iter().all(|b| *b == value))
                } else {
                    assert!(matches!(s.poll(), Status::Failed))
                }
            }
            assert_eq!(written(), same);
        }
    }

    #[test]
    fn expired_lease_or_window_is_terminal_even_with_queued_updates() {
        for lease_expired in [true, false] {
            let gate = Gate::new(|| Offline::Online, Ledger::default()).with_test_observer(false);
            let (tx, updates) = mpsc::channel();
            let (commands, _rx) = channel::channel(2);
            let (cancel, stop) = oneshot::channel();
            let now = Instant::now();
            let (lease, _watch) =
                tokio::sync::watch::channel(if lease_expired { now - LEASE } else { now });
            let mut s = Session {
                protocol: PSBT,
                id: String::new(),
                start: if lease_expired { now } else { now - WINDOW },
                sender: true,
                status: Status::Starting,
                updates,
                commands,
                cancel: Some(cancel),
                lease,
                gate,
            };
            tx.send(Status::Ready).unwrap();
            assert!(matches!(s.poll(), Status::Failed));
            assert!(stop.blocking_recv().is_ok());
            assert!(s.share(b"psbt\xff".to_vec()).is_err());
            assert!(matches!(s.poll(), Status::Failed));
        }
    }
}

#[cfg(test)]
mod book_routes {
    use super::*;
    #[test]
    fn internet_requires_an_explicit_matching_route_and_never_opens_on_parse() {
        let id = SecretKey::generate().public();
        let relay = RelayMode::Default
            .relay_map()
            .urls::<Vec<_>>()
            .pop()
            .unwrap();
        let custom: iroh::RelayUrl = "https://relay.example.org".parse().unwrap();
        let gate = Gate::new(|| crate::Offline::Online, crate::Ledger::default())
            .with_test_observer(false);
        for (mode, addr) in [
            ("auto", relay.to_string()),
            ("custom", custom.to_string()),
            ("direct", "8.8.8.8:45450".to_owned()),
        ] {
            let ticket = format!("{}remote:{mode}:{addr}/{id}", SETUP.prefix);
            let queue_ticket = ticket.replace(SETUP.prefix, QUEUE.prefix);
            assert!(remote_link(QUEUE, mode, &addr, Some(&queue_ticket)).is_ok());
            assert!(remote_link(QUEUE, mode, &addr, Some(&ticket)).is_err());
            let (_, peer) = remote_link(SETUP, mode, &addr, Some(&ticket)).unwrap();
            assert_eq!(peer.unwrap().id, id);
            assert!(remote_link(BOOKS, mode, &addr, Some(&ticket)).is_err());
            assert!(Session::book_link(gate.clone(), true, "lan", "", Some(&ticket)).is_err());
            assert!(Session::book_link(gate.clone(), true, mode, &addr, Some(&ticket)).is_err());
            assert!(Session::book_link(gate.clone(), true, mode, &addr, None).is_err());
            for other in ["other", "auto", "direct", "custom"] {
                if other != mode {
                    assert!(remote_link(SETUP, other, &addr, Some(&ticket)).is_err())
                }
            }
        }
        let forged = format!("{}remote:auto:{custom}/{id}", SETUP.prefix);
        assert!(remote_link(SETUP, "auto", "", Some(&forged)).is_err());
        let ticket = format!("{}remote:custom:{custom}/{id}", SETUP.prefix);
        assert!(remote_link(SETUP, "custom", "https://other.example.org", Some(&ticket)).is_err());
        for addr in [
            "https://",
            "http://example.org",
            "https://a@b.com",
            "https://a.org/path",
            "https://a.org?q",
            "https://a.org#abc",
        ] {
            assert!(remote_link(SETUP, "custom", addr, None).is_err());
        }
        for addr in [
            "10.0.0.1:1024",
            "127.0.0.1:9999",
            "100.64.1.1:1234",
            "169.254.1.2:3000",
            "8.8.8.8:53",
            "localhost:8080",
            "0.0.0.0:4000",
        ] {
            assert!(public_socket(addr).is_err());
        }
        assert!(gate.attempts().records.is_empty());
    }
}
