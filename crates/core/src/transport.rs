use crate::protocol::{ALPN, MAX_CONTROL, MAX_DATAGRAM, Record};
use rustls::{
    CertificateError, RootCertStore,
    client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier},
    pki_types::{CertificateDer, PrivatePkcs8KeyDer, ServerName, UnixTime},
    server::danger::{ClientCertVerified, ClientCertVerifier},
};
use std::{sync::Arc, time::Duration};

pub type Error = Box<dyn std::error::Error + Send + Sync>;
pub type Result<T> = std::result::Result<T, Error>;

/// Control-stream read classification: distinguishes a clean peer FIN at a
/// record boundary from truncation mid-record and protocol/framing faults.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlError {
    /// Clean stream FIN at a record boundary (`filled == 0`).
    Closed,
    /// Stream FIN mid-record (`filled > 0`: truncated length prefix or payload).
    Truncated,
    /// Rate limit or framing error.
    Protocol(&'static str),
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Closed => f.write_str("control closed"),
            Self::Truncated => f.write_str("control truncated"),
            Self::Protocol(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for ControlError {}

pub fn server_endpoint_v3(
    config: quinn::ServerConfig,
    address: std::net::SocketAddr,
) -> Result<quinn::Endpoint> {
    endpoint(Some(config), address)
}

pub fn client_endpoint_v3(address: std::net::SocketAddr) -> Result<quinn::Endpoint> {
    endpoint(None, address)
}

/// A v3 client endpoint pinned to one desktop certificate (ALPN omamic/3).
pub fn client_endpoint_v3_pinned(
    address: std::net::SocketAddr,
    desktop: Vec<u8>,
    cert: Vec<u8>,
    key: Vec<u8>,
) -> Result<quinn::Endpoint> {
    let mut endpoint = client_endpoint_v3(address)?;
    endpoint.set_default_client_config(client_v3(desktop, cert, key)?);
    Ok(endpoint)
}

/// A v3 client endpoint accepting any single self-signed desktop certificate
/// provisionally (ALPN omamic/3); the caller pins the exact certificate
/// after the handshake before sending pairing secrets.
pub fn client_endpoint_v3_provisional(
    address: std::net::SocketAddr,
    cert: Vec<u8>,
    key: Vec<u8>,
) -> Result<quinn::Endpoint> {
    let mut endpoint = client_endpoint_v3(address)?;
    endpoint.set_default_client_config(provisional_client_v3(cert, key)?);
    Ok(endpoint)
}
fn endpoint(
    server: Option<quinn::ServerConfig>,
    address: std::net::SocketAddr,
) -> Result<quinn::Endpoint> {
    let mut config = quinn::EndpointConfig::default();
    config.supported_versions(vec![1]);
    let socket = bind_udp(address)?;
    Ok(quinn::Endpoint::new(
        config,
        server,
        socket,
        Arc::new(quinn::TokioRuntime),
    )?)
}

/// Binds a media UDP socket: dual-stack for IPv6 wildcards, DSCP EF for the
/// Wi-Fi voice queue, and non-blocking for the async runtime.
pub fn bind_udp(address: std::net::SocketAddr) -> std::io::Result<std::net::UdpSocket> {
    let is_ipv6 = address.is_ipv6();
    let socket = bind(address)?;
    mark_media_socket(&socket, is_ipv6);
    socket.set_nonblocking(true)?;
    Ok(socket)
}

/// Binds the listening socket. An IPv6 wildcard is explicitly dual-stack so
/// IPv4 phones reach the same listener, and a host that refuses dual-stack
/// still gets an IPv4 listener rather than no listener at all.
fn bind(address: std::net::SocketAddr) -> std::io::Result<std::net::UdpSocket> {
    let bind_with = |address: std::net::SocketAddr| -> std::io::Result<std::net::UdpSocket> {
        let domain = if address.is_ipv6() {
            socket2::Domain::IPV6
        } else {
            socket2::Domain::IPV4
        };
        let socket =
            socket2::Socket::new(domain, socket2::Type::DGRAM, Some(socket2::Protocol::UDP))?;
        if address.is_ipv6() {
            socket.set_only_v6(false)?;
        }
        socket.bind(&address.into())?;
        Ok(socket.into())
    };
    match bind_with(address) {
        Ok(socket) => Ok(socket),
        Err(error) if address.is_ipv6() && address.ip().is_unspecified() => {
            let v4 = std::net::SocketAddr::from((std::net::Ipv4Addr::UNSPECIFIED, address.port()));
            bind_with(v4).map_err(|_| error)
        }
        Err(error) => Err(error),
    }
}

/// Asks the network for the Wi-Fi voice queue. Consumer APs may ignore or
/// remark it; where it is honored, audio contends less with bulk traffic.
/// Windows ignores IP_TOS from user space, so it is skipped there. Best
/// effort: a failure only means ordinary best-effort treatment.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn mark_media_socket(socket: &std::net::UdpSocket, is_ipv6: bool) {
    use std::os::fd::AsRawFd;
    // DSCP EF (46) in the six leftmost bits of the traffic-class field.
    const DSCP_EF: libc::c_int = 46 << 2;
    let value = DSCP_EF;
    // IP_TOS returns ENOPROTOOPT on an AF_INET6 socket; the dual-stack
    // listener carries its QoS in IPV6_TCLASS instead.
    let (level, option) = if is_ipv6 {
        (libc::IPPROTO_IPV6, libc::IPV6_TCLASS)
    } else {
        (libc::IPPROTO_IP, libc::IP_TOS)
    };
    // SAFETY: a constant option on a socket this call does not otherwise use.
    unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            level,
            option,
            std::ptr::from_ref(&value).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn mark_media_socket(_: &std::net::UdpSocket, _: bool) {}

fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn algorithms() -> rustls::crypto::WebPkiSupportedAlgorithms {
    rustls::crypto::ring::default_provider().signature_verification_algorithms
}

fn limits() -> Arc<quinn::TransportConfig> {
    let mut c = quinn::TransportConfig::default();
    c.max_concurrent_bidi_streams(1u8.into())
        .max_concurrent_uni_streams(0u8.into());
    c.datagram_receive_buffer_size(Some(32 * MAX_DATAGRAM));
    c.datagram_send_buffer_size(2 * MAX_DATAGRAM);
    c.stream_receive_window((MAX_CONTROL as u32 + 4).into());
    c.receive_window((2 * MAX_CONTROL as u32).into());
    c.send_window(2 * MAX_CONTROL as u64);
    c.max_idle_timeout(Some(
        Duration::from_secs(10)
            .try_into()
            .expect("ten seconds fits a QUIC idle timeout"),
    ));
    c.keep_alive_interval(Some(Duration::from_secs(3)));
    Arc::new(c)
}

/// Whether a certificate rejection is a wall-clock disagreement between the
/// peers rather than a cryptographic one. Pairing pins the exact certificate
/// bytes, so a certificate's notBefore and notAfter carry no trust of their
/// own: a peer whose clock is wrong by hours must still be able to connect,
/// and the expiry of a self-signed certificate says nothing about whether it
/// is the pinned one. Signature possession is still verified by the
/// handshake itself.
fn clamped_clock_time(error: &rustls::Error) -> Option<UnixTime> {
    match error {
        rustls::Error::InvalidCertificate(CertificateError::ExpiredContext {
            not_after, ..
        }) => Some(*not_after),
        rustls::Error::InvalidCertificate(CertificateError::NotValidYetContext {
            not_before,
            ..
        }) => Some(*not_before),
        _ => None,
    }
}

/// Accepts any single self-signed phone certificate and requires TLS proof of
/// its private key, because a phone may ask to pair at any time. This grants
/// nothing: the daemon authorizes the pinned certificate after the handshake,
/// in `serve_connection`, and again on every request.
#[derive(Debug)]
struct PhoneVerifier;
impl ClientCertVerifier for PhoneVerifier {
    fn root_hint_subjects(&self) -> &[rustls::DistinguishedName] {
        &[]
    }
    fn verify_client_cert(
        &self,
        cert: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        now: UnixTime,
    ) -> std::result::Result<ClientCertVerified, rustls::Error> {
        if !chain.is_empty() || cert.len() > 4096 {
            return Err(rustls::Error::General("unauthorized phone".into()));
        }
        let mut roots = RootCertStore::empty();
        roots.add(cert.clone().into_owned())?;
        let verifier = rustls::server::WebPkiClientVerifier::builder_with_provider(
            Arc::new(roots),
            provider(),
        )
        .build()
        .map_err(|e| rustls::Error::General(e.to_string()))?;
        match verifier.verify_client_cert(cert, chain, now) {
            Err(error) => match clamped_clock_time(&error) {
                Some(clamped) if clamped != now => {
                    verifier.verify_client_cert(cert, chain, clamped)
                }
                _ => Err(error),
            },
            result => result,
        }
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &algorithms())
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &algorithms())
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        algorithms().supported_schemes()
    }
}

pub fn server_v3(cert: Vec<u8>, key: Vec<u8>) -> Result<quinn::ServerConfig> {
    let mut tls = rustls::ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .with_client_cert_verifier(Arc::new(PhoneVerifier))
        .with_single_cert(
            vec![CertificateDer::from(cert)],
            PrivatePkcs8KeyDer::from(key).into(),
        )?;
    tls.alpn_protocols = vec![ALPN.to_vec()];
    tls.max_early_data_size = 0;
    let mut config = quinn::ServerConfig::with_crypto(Arc::new(
        quinn::crypto::rustls::QuicServerConfig::try_from(tls)?,
    ));
    config.transport_config(limits());
    Ok(config)
}

/// Discovery supplies an address only. This verifies a self-signed certificate
/// and TLS private-key possession; the caller must use only pairing operations
/// until local approval has durably pinned the exact returned certificate.
#[derive(Debug)]
struct ProvisionalDesktopVerifier;
impl ServerCertVerifier for ProvisionalDesktopVerifier {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        name: &ServerName<'_>,
        ocsp: &[u8],
        now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        if !chain.is_empty() || cert.len() > 4096 {
            return Err(rustls::Error::General(
                "invalid provisional certificate".into(),
            ));
        }
        let mut roots = RootCertStore::empty();
        roots.add(cert.clone().into_owned())?;
        let verifier = rustls::client::WebPkiServerVerifier::builder_with_provider(
            Arc::new(roots),
            provider(),
        )
        .build()
        .map_err(|e| rustls::Error::General(e.to_string()))?;
        match verifier.verify_server_cert(cert, chain, name, ocsp, now) {
            Err(error) => match clamped_clock_time(&error) {
                Some(clamped) if clamped != now => {
                    verifier.verify_server_cert(cert, chain, name, ocsp, clamped)
                }
                _ => Err(error),
            },
            result => result,
        }
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &algorithms())
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &algorithms())
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        algorithms().supported_schemes()
    }
}

pub fn provisional_client_v3(cert: Vec<u8>, key: Vec<u8>) -> Result<quinn::ClientConfig> {
    let tls = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(ProvisionalDesktopVerifier))
        .with_client_auth_cert(
            vec![CertificateDer::from(cert)],
            PrivatePkcs8KeyDer::from(key).into(),
        )?;
    quic_client_with_alpn(tls, ALPN)
}

/// Trusts exactly the pinned desktop certificate and nothing else. The bytes
/// were pinned when pairing was approved, so no chain, name or wall-clock
/// check can add anything: a certificate with a perfect validity window is
/// still not the peer, and the pinned one is still the peer however the
/// clocks disagree. The handshake proves possession of the certificate's
/// private key.
#[derive(Debug)]
struct PinnedDesktopVerifier {
    pinned: Vec<u8>,
}
impl ServerCertVerifier for PinnedDesktopVerifier {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        chain: &[CertificateDer<'_>],
        _name: &ServerName<'_>,
        _ocsp: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        if !chain.is_empty() || cert.as_ref() != self.pinned.as_slice() {
            return Err(rustls::Error::General("not the pinned desktop".into()));
        }
        Ok(ServerCertVerified::assertion())
    }
    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &algorithms())
    }
    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &rustls::DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &algorithms())
    }
    fn supported_verify_schemes(&self) -> Vec<rustls::SignatureScheme> {
        algorithms().supported_schemes()
    }
}

pub fn client_v3(desktop: Vec<u8>, cert: Vec<u8>, key: Vec<u8>) -> Result<quinn::ClientConfig> {
    let tls = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedDesktopVerifier { pinned: desktop }))
        .with_client_auth_cert(
            vec![CertificateDer::from(cert)],
            PrivatePkcs8KeyDer::from(key).into(),
        )?;
    quic_client_with_alpn(tls, ALPN)
}

fn quic_client_with_alpn(
    mut tls: rustls::ClientConfig,
    alpn: &[u8],
) -> Result<quinn::ClientConfig> {
    tls.alpn_protocols = vec![alpn.to_vec()];
    tls.enable_early_data = false;
    let mut config = quinn::ClientConfig::new(Arc::new(
        quinn::crypto::rustls::QuicClientConfig::try_from(tls)?,
    ));
    config.transport_config(limits());
    Ok(config)
}

pub fn peer_certificate(c: &quinn::Connection) -> Result<Vec<u8>> {
    let identity = c.peer_identity().ok_or("no phone identity")?;
    let chain = identity
        .downcast::<Vec<CertificateDer<'static>>>()
        .map_err(|_| "identity type")?;
    if chain.len() != 1 {
        return Err("identity chain".into());
    }
    Ok(chain[0].to_vec())
}

const CONTROL_READ_TIMEOUT: Duration = Duration::from_secs(5);

/// Whether the first (handshake) record has been read yet. The first
/// record carries a bounded wait-for-first-byte deadline; later records
/// are idle-safe until their first byte arrives.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ReadPhase {
    FirstRecord,
    Streaming,
}

/// One stream, one outstanding request; 32 incoming records/second, no pipelining.
pub struct Control {
    pub send: quinn::SendStream,
    pub recv: quinn::RecvStream,
    window: tokio::time::Instant,
    count: u32,
    input: Box<[u8]>,
    filled: usize,
    started: Option<tokio::time::Instant>,
    poisoned: bool,
    phase: ReadPhase,
}
impl Control {
    pub fn new((send, recv): (quinn::SendStream, quinn::RecvStream)) -> Self {
        Self {
            send,
            recv,
            window: tokio::time::Instant::now(),
            count: 0,
            input: vec![0; MAX_CONTROL + 4].into_boxed_slice(),
            filled: 0,
            started: None,
            poisoned: false,
            phase: ReadPhase::FirstRecord,
        }
    }
    fn poison(&mut self) {
        self.poisoned = true;
        self.filled = 0;
        self.started = None;
    }
    pub async fn write(&mut self, record: &Record) -> Result<()> {
        // `Record::encode` already applies the length prefix and the
        // MAX_CONTROL bound; delegate to the generic frame writer.
        let framed = record.encode()?;
        self.write_frame(&framed[4..]).await
    }

    /// Writes one length-prefixed raw frame (the v3 seam): payloads over
    /// `MAX_CONTROL` are rejected locally before anything is written.
    pub async fn write_frame(&mut self, payload: &[u8]) -> Result<()> {
        if self.poisoned {
            return Err(Box::new(ControlError::Protocol("control stream poisoned")));
        }
        if payload.len() > MAX_CONTROL {
            return Err("control too large".into());
        }
        let mut framed = Vec::with_capacity(payload.len() + 4);
        framed.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        framed.extend_from_slice(payload);
        match tokio::time::timeout(Duration::from_secs(5), self.send.write_all(&framed)).await {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => {
                self.poison();
                Err(error.into())
            }
            Err(elapsed) => {
                self.poison();
                Err(elapsed.into())
            }
        }
    }

    pub async fn read(&mut self) -> Result<Record> {
        let payload = self.read_frame().await?;
        match Record::decode(&payload) {
            Ok(record) => Ok(record),
            Err(error) => {
                self.poison();
                Err(error.into())
            }
        }
    }

    /// Reads one length-prefixed raw frame (the v3 seam), enforcing the
    /// same MAX_CONTROL bound, rate limit, and poison rules as `read`.
    pub async fn read_frame(&mut self) -> Result<Vec<u8>> {
        // The first record is the handshake/RPC that establishes the
        // session: bound the wait before its first byte, but leave later
        // reads idle-safe (a connected phone may say nothing for minutes).
        let first_byte = match self.phase {
            ReadPhase::FirstRecord => Some(tokio::time::Instant::now() + CONTROL_READ_TIMEOUT),
            ReadPhase::Streaming => None,
        };
        self.read_frame_before(first_byte).await
    }

    /// Reads one record with a deadline that also covers the arrival of its
    /// first byte. Once any byte arrives, the rest of the record shares that
    /// same deadline.
    pub async fn read_with_timeout(&mut self, timeout: Duration) -> Result<Record> {
        let payload = self
            .read_frame_before(Some(tokio::time::Instant::now() + timeout))
            .await?;
        match Record::decode(&payload) {
            Ok(record) => Ok(record),
            Err(error) => {
                self.poison();
                Err(error.into())
            }
        }
    }

    async fn read_frame_before(
        &mut self,
        first_byte: Option<tokio::time::Instant>,
    ) -> Result<Vec<u8>> {
        if self.poisoned {
            return Err(Box::new(ControlError::Protocol("control stream poisoned")));
        }
        // Preserve partial input across select! cancellation (read_exact would
        // otherwise lose partial framing when media/destination demand wins).
        self.fill_to(4, first_byte).await?;
        let size =
            u32::from_be_bytes(self.input[..4].try_into().expect("four-byte prefix")) as usize;
        if size == 0 || size > MAX_CONTROL {
            self.poison();
            return Err(Box::new(ControlError::Protocol("control length")));
        }
        self.fill_to(size + 4, first_byte).await?;
        let payload = self.input[4..size + 4].to_vec();
        self.filled = 0;
        self.started = None;
        self.phase = ReadPhase::Streaming;
        Ok(payload)
    }

    async fn fill_to(
        &mut self,
        end: usize,
        first_byte: Option<tokio::time::Instant>,
    ) -> Result<()> {
        while self.filled < end {
            let record_deadline = self.started.map(|started| started + CONTROL_READ_TIMEOUT);
            let effective = match (record_deadline, first_byte) {
                (Some(record_deadline), Some(explicit)) => Some(record_deadline.min(explicit)),
                (Some(record_deadline), None) => Some(record_deadline),
                (None, Some(explicit)) => Some(explicit),
                (None, None) => None,
            };
            let read = self.recv.read(&mut self.input[self.filled..end]);
            let outcome = if let Some(deadline) = effective {
                tokio::time::timeout_at(deadline, read).await
            } else {
                Ok(read.await)
            };
            let n = match outcome {
                Err(elapsed) => {
                    // Any read timeout poisons: the peer's framing cadence
                    // can no longer be trusted within this stream.
                    self.poison();
                    return Err(elapsed.into());
                }
                Ok(Err(error)) => {
                    self.poison();
                    return Err(error.into());
                }
                Ok(Ok(None)) => {
                    let partial = self.filled > 0;
                    self.poison();
                    return Err(Box::new(if partial {
                        ControlError::Truncated
                    } else {
                        ControlError::Closed
                    }));
                }
                Ok(Ok(Some(n))) => n,
            };
            if n > 0 && self.started.is_none() {
                // First byte of a new record: anchor the rate-limit window
                // here, not at record completion, so byte-trickling across
                // a window boundary cannot bypass the 32 records/s limit.
                let now = tokio::time::Instant::now();
                if now.duration_since(self.window) >= Duration::from_secs(1) {
                    self.window = now;
                    self.count = 0;
                }
                self.count += 1;
                if self.count > 32 {
                    self.poison();
                    return Err(Box::new(ControlError::Protocol("control rate")));
                }
                self.started = Some(now);
            }
            self.filled += n;
        }
        Ok(())
    }
}

const MEDIA_SLOTS: usize = 8;

struct SlotBuffer(Arc<bytes::BytesMut>);
impl AsRef<[u8]> for SlotBuffer {
    fn as_ref(&self) -> &[u8] {
        self.0.as_ref()
    }
}

struct MediaSlot {
    buffer: Arc<bytes::BytesMut>,
}

/// Fixed-capacity datagram sender. Each slot owns one preallocated buffer and
/// is reusable as soon as Quinn releases its last view of that buffer.
pub struct MediaSender {
    slots: [MediaSlot; MEDIA_SLOTS],
    dropped: u64,
    oversized: u64,
}
impl Default for MediaSender {
    fn default() -> Self {
        Self {
            slots: std::array::from_fn(|_| {
                let mut buffer = bytes::BytesMut::with_capacity(MAX_DATAGRAM);
                buffer.resize(MAX_DATAGRAM, 0);
                MediaSlot {
                    buffer: Arc::new(buffer),
                }
            }),
            dropped: 0,
            oversized: 0,
        }
    }
}
impl MediaSender {
    /// Frames not submitted because every preallocated slot was still in flight.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Packets dropped for exceeding the path datagram limit.
    pub fn oversized(&self) -> u64 {
        self.oversized
    }

    /// Records a frame dropped before `send` because the path limit cannot
    /// carry even the smallest encode (see `Encoder::fits`). Counted exactly
    /// like an oversize drop inside `send`, so telemetry/adaptation react.
    pub fn note_oversized(&mut self) {
        self.dropped = self.dropped.saturating_add(1);
        self.oversized = self.oversized.saturating_add(1);
    }

    pub async fn send(&mut self, connection: &quinn::Connection, packet: &[u8]) -> Result<bool> {
        if packet.len()
            > connection
                .max_datagram_size()
                .unwrap_or(0)
                .min(MAX_DATAGRAM)
        {
            // Oversize for the current path is congestion, not a fatal
            // transport error: drop the frame and let encoder.adapt react.
            self.dropped = self.dropped.saturating_add(1);
            self.oversized = self.oversized.saturating_add(1);
            return Ok(false);
        }
        // Capture callbacks can contain several codec frames. On a single-thread
        // runtime the connection driver cannot drain the first slots until we
        // yield; treating that scheduling delay as congestion drops clean audio.
        if self
            .slots
            .iter()
            .all(|slot| Arc::strong_count(&slot.buffer) != 1)
        {
            tokio::task::yield_now().await;
        }
        let Some(slot) = self
            .slots
            .iter_mut()
            .find(|slot| Arc::strong_count(&slot.buffer) == 1)
        else {
            self.dropped = self.dropped.saturating_add(1);
            return Ok(false);
        };
        let buffer = Arc::get_mut(&mut slot.buffer).expect("slot has no outstanding views");
        buffer[..packet.len()].copy_from_slice(packet);
        let bytes = bytes::Bytes::from_owner(SlotBuffer(slot.buffer.clone())).slice(..packet.len());
        connection.send_datagram(bytes)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wildcard_listener_also_answers_ipv4() {
        let socket = bind_udp("[::]:0".parse().unwrap()).unwrap();
        let port = socket.local_addr().unwrap().port();
        let phone = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        // A dual-stack listener accepts an IPv4 datagram; the reply proves the
        // peer address maps back to the sending socket.
        phone
            .send_to(b"omamic", ("127.0.0.1", port))
            .expect("ipv4 reachable through the ipv6 wildcard");
        let mut buffer = [0u8; 16];
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let (read, peer) = socket.recv_from(&mut buffer).unwrap();
        assert_eq!(&buffer[..read], b"omamic");
        socket.send_to(b"pong", peer).unwrap();
        phone
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let read = phone.recv(&mut buffer).unwrap();
        assert_eq!(&buffer[..read], b"pong");
    }

    #[test]
    fn phone_verifier_rejects_oversized_cert_over_4096_bytes() {
        let cert = CertificateDer::from(vec![0u8; 4097]);
        let result = PhoneVerifier.verify_client_cert(&cert, &[], UnixTime::now());
        assert!(result.is_err());
    }

    #[test]
    fn provisional_verifier_rejects_expired_cert_with_wrong_san() {
        let mut params = rcgen::CertificateParams::new(vec!["omamic.local".into()]).unwrap();
        params.not_after = time::OffsetDateTime::now_utc() - time::Duration::hours(1);
        let key = rcgen::KeyPair::generate().unwrap();
        let cert = params.self_signed(&key).unwrap();
        let der = cert.der().clone();
        let name = ServerName::try_from("other.local").unwrap();
        let result =
            ProvisionalDesktopVerifier.verify_server_cert(&der, &[], &name, &[], UnixTime::now());
        assert!(
            result.is_err(),
            "wrong SAN must fail even after clock clamp"
        );
    }
}
