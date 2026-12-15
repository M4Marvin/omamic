//! The phone's side of omamic and the API its app calls. UniFFI generates
//! the app's side of that API on the v3 wire (`omamic/3`).
//!
//! The modules are public so a Rust UI can call the same API in process;
//! the UniFFI surface is unchanged.

#[cfg(target_os = "android")]
mod android;
pub mod audio;
pub mod engine;
pub mod failure;
pub mod helpers;
#[cfg(not(target_os = "android"))]
mod host;
pub mod oboe_actor;

#[cfg(target_os = "android")]
use android as platform;
#[cfg(not(target_os = "android"))]
use host as platform;

use std::net::SocketAddr;

pub use engine::{
    AudioSettings, ConnectionView, DirectionView, PairingRequest, PairingView, PhoneEngine,
    PhoneStateSnapshot, Route, changes_audio_path, is_capture_source,
};
pub use failure::Failure;
pub use helpers::*;

uniffi::setup_scaffolding!();

uniffi::custom_type!(SocketAddr, String, {
    remote,
    lower: |address| address.to_string(),
    try_lift: |text| Ok(text.parse()?),
});

/// What the computer advertises as `v` over mDNS.
#[uniffi::export]
pub fn protocol_version() -> u8 {
    omamic_state::wire::VERSION
}

/// The port a computer listens on unless it advertises another.
#[uniffi::export]
pub fn default_port() -> u16 {
    omamic_state::wire::DEFAULT_PORT
}

/// The mDNS host name of the computer with this certificate fingerprint.
#[uniffi::export]
pub fn mdns_host(fingerprint: String) -> Option<String> {
    omamic_core::protocol::mdns_host(&fingerprint)
}

#[derive(Clone, Debug, PartialEq, Eq, uniffi::Record)]
pub struct PairingTarget {
    pub ip: String,
    pub port: u16,
    pub endpoint: SocketAddr,
    pub fingerprint: String,
    pub name: String,
    /// Present only in a QR pairing URI; enables token-bound auto-approval.
    pub token: Option<String>,
}

/// Parses and validates a canonical v3 pairing URI, delegating to the
/// single source of truth in `omamic_state::pairing_uri`.
#[uniffi::export]
pub fn parse_pairing_uri(raw: String) -> Option<PairingTarget> {
    let parsed = omamic_state::pairing_uri::parse(&raw).ok()?;
    Some(PairingTarget {
        ip: parsed.ip().to_string(),
        port: parsed.port(),
        endpoint: parsed.endpoint(),
        fingerprint: parsed.fingerprint().to_string(),
        name: parsed.name().as_str().to_string(),
        token: parsed.token().map(|token| token.to_hex()),
    })
}

/// Whether an address could name a listening computer: a reachable unicast
/// IPv4 address (port optional, defaulting to the protocol port).
fn reachable(address: &SocketAddr) -> bool {
    use std::net::IpAddr;
    if address.port() == 0 {
        return false;
    }
    match address.ip() {
        IpAddr::V4(ip) => !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast(),
        IpAddr::V6(_) => false,
    }
}

/// What a person may type to pair by address: an IPv4 address and,
/// optionally, a port. `None` until it names a computer that could exist.
#[uniffi::export]
pub fn manual_endpoint(input: String) -> Option<SocketAddr> {
    fn number<T: std::str::FromStr>(digits: &str, longest: usize) -> Option<T> {
        if digits.is_empty()
            || digits.len() > longest
            || !digits.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        digits.parse().ok()
    }
    let input = input.trim();
    let (host, port) = match input.split_once(':') {
        Some((host, port)) => (host, number(port, 10)?),
        None => (input, omamic_state::wire::DEFAULT_PORT),
    };
    let mut octets = [0u8; 4];
    let mut parts = host.split('.');
    for octet in &mut octets {
        *octet = number(parts.next()?, 3)?;
    }
    if parts.next().is_some() || octets[0] == 0 || octets[0] >= 224 {
        return None;
    }
    let address = SocketAddr::from((octets, port));
    (port >= 1024 && reachable(&address)).then_some(address)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_address_must_name_a_computer_that_could_exist() {
        let endpoint = |text: &str| manual_endpoint(text.into()).map(|a| a.to_string());
        assert_eq!(
            endpoint("192.168.1.10").as_deref(),
            Some("192.168.1.10:47165")
        );
        assert_eq!(
            endpoint(" 192.168.1.10:5000 ").as_deref(),
            Some("192.168.1.10:5000")
        );
        for refused in [
            "",
            "192.168.1",
            "192.168.1.10.2",
            "192.168.1.10:70000",
            "192.168.1.10:0",
            "192.168.1.10:80",
            "0.1.2.3",
            "224.0.0.251",
            "255.255.255.255",
            "[::1]:5000",
            "studio.local",
        ] {
            assert_eq!(endpoint(refused), None, "{refused}");
        }
    }

    #[test]
    fn pairing_uri_delegates_to_state_parser() {
        let uri = "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.42&port=47165&fp=0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef&name=PC&t=0123456789abcdef0123456789abcdef";
        let target = parse_pairing_uri(uri.into()).expect("valid v3 uri");
        assert_eq!(target.ip, "192.168.1.42");
        assert_eq!(target.port, 47165);
        assert_eq!(
            target.token.as_deref(),
            Some("0123456789abcdef0123456789abcdef")
        );
        assert!(parse_pairing_uri(uri.replace("v=3", "v=2")).is_none());
        assert_eq!(protocol_version(), 3);
        assert_eq!(default_port(), omamic_state::wire::DEFAULT_PORT);
    }
}
