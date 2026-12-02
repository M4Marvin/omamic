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

pub fn server_endpoint(
    config: quinn::ServerConfig,
    address: std::net::SocketAddr,
) -> Result<quinn::Endpoint> {
    endpoint(Some(config), address)
}

pub fn client_endpoint(address: std::net::SocketAddr) -> Result<quinn::Endpoint> {
    endpoint(None, address)
}
fn endpoint(
    server: Option<quinn::ServerConfig>,
    address: std::net::SocketAddr,
) -> Result<quinn::Endpoint> {
    let mut config = quinn::EndpointConfig::default();
    config.supported_versions(vec![1]);
    let socket = std::net::UdpSocket::bind(address)?;
    mark_media_socket(&socket);
    Ok(quinn::Endpoint::new(
        config,
        server,
        socket,
        Arc::new(quinn::TokioRuntime),
    )?)
}

/// Asks the network for the Wi-Fi voice queue. Consumer APs may ignore or
/// remark it; where it is honored, audio contends less with bulk traffic.
/// Windows ignores IP_TOS from user space, so it is skipped there. Best
/// effort: a failure only means ordinary best-effort treatment.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn mark_media_socket(socket: &std::net::UdpSocket) {
    use std::os::fd::AsRawFd;
    // DSCP EF (46) in the six leftmost bits of the TOS field.
    const DSCP_EF: libc::c_int = 46 << 2;
    let value = DSCP_EF;
    // SAFETY: a constant option on a socket this call does not otherwise use.
    unsafe {
        libc::setsockopt(
            socket.as_raw_fd(),
            libc::IPPROTO_IP,
            libc::IP_TOS,
            std::ptr::from_ref(&value).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
    }
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn mark_media_socket(_: &std::net::UdpSocket) {}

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
fn clock_drift(error: &rustls::Error) -> bool {
    matches!(
        error,
        rustls::Error::InvalidCertificate(
            CertificateError::Expired
                | CertificateError::ExpiredContext { .. }
                | CertificateError::NotValidYet
                | CertificateError::NotValidYetContext { .. }
        )
    )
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
        if !chain.is_empty() {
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
            Err(error) if clock_drift(&error) => Ok(ClientCertVerified::assertion()),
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

pub fn server(cert: Vec<u8>, key: Vec<u8>) -> Result<quinn::ServerConfig> {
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
            Err(error) if clock_drift(&error) => Ok(ServerCertVerified::assertion()),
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

pub fn provisional_client(cert: Vec<u8>, key: Vec<u8>) -> Result<quinn::ClientConfig> {
    let tls = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(ProvisionalDesktopVerifier))
        .with_client_auth_cert(
            vec![CertificateDer::from(cert)],
            PrivatePkcs8KeyDer::from(key).into(),
        )?;
    quic_client(tls)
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

pub fn client(desktop: Vec<u8>, cert: Vec<u8>, key: Vec<u8>) -> Result<quinn::ClientConfig> {
    let tls = rustls::ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(PinnedDesktopVerifier { pinned: desktop }))
        .with_client_auth_cert(
            vec![CertificateDer::from(cert)],
            PrivatePkcs8KeyDer::from(key).into(),
        )?;
    quic_client(tls)
}

fn quic_client(mut tls: rustls::ClientConfig) -> Result<quinn::ClientConfig> {
    tls.alpn_protocols = vec![ALPN.to_vec()];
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

/// One stream, one outstanding request; 32 incoming records/second, no pipelining.
pub struct Control {
    pub send: quinn::SendStream,
    pub recv: quinn::RecvStream,
    window: tokio::time::Instant,
    count: u32,
    input: Box<[u8]>,
    filled: usize,
    started: Option<tokio::time::Instant>,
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
        }
    }
    pub async fn write(&mut self, record: &Record) -> Result<()> {
        let bytes = record.encode()?;
        tokio::time::timeout(Duration::from_secs(5), self.send.write_all(&bytes)).await??;
        Ok(())
    }
    pub async fn read(&mut self) -> Result<Record> {
        // The first record is the handshake/RPC that establishes the session.
        // Bound the wait before its first byte, but leave later reads idle-safe:
        // a connected phone may say nothing for minutes between requests.
        let first_byte =
            (self.count == 0).then(|| tokio::time::Instant::now() + CONTROL_READ_TIMEOUT);
        self.read_before(first_byte).await
    }
    /// Reads one record with a deadline that also covers the arrival of its
    /// first byte. Once any byte arrives, the rest of the record shares that
    /// same deadline.
    pub async fn read_with_timeout(&mut self, timeout: Duration) -> Result<Record> {
        self.read_before(Some(tokio::time::Instant::now() + timeout))
            .await
    }
    async fn read_before(&mut self, first_byte: Option<tokio::time::Instant>) -> Result<Record> {
        // Preserve partial input across select! cancellation (read_exact would
        // otherwise lose partial framing when media/destination demand wins).
        self.fill_to(4, first_byte).await?;
        let size =
            u32::from_be_bytes(self.input[..4].try_into().expect("four-byte prefix")) as usize;
        if size == 0 || size > MAX_CONTROL {
            return Err("control length".into());
        }
        self.fill_to(size + 4, first_byte).await?;
        if self.window.elapsed() >= Duration::from_secs(1) {
            self.window = tokio::time::Instant::now();
            self.count = 0;
        }
        self.count += 1;
        if self.count > 32 {
            return Err("control rate".into());
        }
        let record = Record::decode(&self.input[4..size + 4])?;
        self.filled = 0;
        self.started = None;
        Ok(record)
    }
    async fn fill_to(
        &mut self,
        end: usize,
        first_byte: Option<tokio::time::Instant>,
    ) -> Result<()> {
        while self.filled < end {
            let read = self.recv.read(&mut self.input[self.filled..end]);
            let n = if let Some(started) = self.started {
                tokio::time::timeout_at(started + CONTROL_READ_TIMEOUT, read).await??
            } else if let Some(deadline) = first_byte {
                tokio::time::timeout_at(deadline, read).await??
            } else {
                read.await?
            }
            .ok_or("control closed")?;
            self.started.get_or_insert_with(tokio::time::Instant::now);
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
        }
    }
}
impl MediaSender {
    /// Frames not submitted because every preallocated slot was still in flight.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    pub async fn send(&mut self, connection: &quinn::Connection, packet: &[u8]) -> Result<bool> {
        if packet.len()
            > connection
                .max_datagram_size()
                .unwrap_or(0)
                .min(MAX_DATAGRAM)
        {
            return Err("path datagram limit".into());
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
