//! Strict canonical pairing URI (v3). Exactly one spelling is accepted:
//! `https://omamic.m4marvin.com/pair#v=3&ip=…&port=…&fp=…&name=…[&t=…]` with
//! parameters in that order, lowercase hex, canonical percent-encoding, and
//! no leading `+`, no empty pairs, no unknown or duplicate keys. The legacy
//! `omamic://pair#` alias and `?` form are rejected, so both round-trip
//! identities hold exactly: `parse(format(x)) == Ok(x)` and, for every
//! accepted `s`, `format(parse(s)) == s`.
use crate::types::{DisplayName, Fingerprint};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};

pub const PAIRING_URL_PREFIX: &str = "https://omamic.m4marvin.com/pair#";
/// Hard cap checked before any allocation.
pub const MAX_URI_LEN: usize = 1024;
/// Legacy rule: ports below 1024 are not accepted.
pub const MIN_PORT: u16 = 1024;

/// A pairing token: 16 bytes rendered as 32 lowercase hex characters.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PairingToken([u8; 16]);
impl PairingToken {
    pub fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }
    pub fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
    /// Strict: exactly 32 lowercase hex characters.
    pub fn parse_hex(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != 32 {
            return None;
        }
        let mut out = [0u8; 16];
        for (index, slot) in out.iter_mut().enumerate() {
            let hi = lowercase_hex(bytes[index * 2])?;
            let lo = lowercase_hex(bytes[index * 2 + 1])?;
            *slot = (hi << 4) | lo;
        }
        Some(Self(out))
    }
    pub fn to_hex(&self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
}
impl std::fmt::Display for PairingToken {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.to_hex())
    }
}
fn lowercase_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

/// A validated pairing URI. Every field is checked by `new`, and `parse`
/// accepts only the canonical spelling `format` produces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingUri {
    ip: Ipv4Addr,
    port: u16,
    fingerprint: Fingerprint,
    name: DisplayName,
    token: Option<PairingToken>,
}

fn valid_ip(ip: Ipv4Addr) -> bool {
    !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast()
}

impl PairingUri {
    pub fn new(
        ip: Ipv4Addr,
        port: u16,
        fingerprint: Fingerprint,
        name: DisplayName,
        token: Option<PairingToken>,
    ) -> Option<Self> {
        if !valid_ip(ip) || port < MIN_PORT {
            return None;
        }
        Some(Self {
            ip,
            port,
            fingerprint,
            name,
            token,
        })
    }
    pub fn ip(&self) -> Ipv4Addr {
        self.ip
    }
    pub fn port(&self) -> u16 {
        self.port
    }
    pub fn fingerprint(&self) -> Fingerprint {
        self.fingerprint
    }
    pub fn name(&self) -> &DisplayName {
        &self.name
    }
    pub fn token(&self) -> Option<PairingToken> {
        self.token
    }
    pub fn endpoint(&self) -> SocketAddr {
        SocketAddr::V4(SocketAddrV4::new(self.ip, self.port))
    }
    /// The one canonical spelling. Infallible: construction already
    /// validated every field.
    pub fn format(&self) -> String {
        let mut out = format!(
            "{PAIRING_URL_PREFIX}v={}&ip={}&port={}&fp={}&name={}",
            crate::wire::VERSION,
            self.ip,
            self.port,
            self.fingerprint,
            percent_encode(self.name.as_str())
        );
        if let Some(token) = &self.token {
            out.push_str(&format!("&t={token}"));
        }
        out
    }
}
impl std::fmt::Display for PairingUri {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.format())
    }
}

/// Parses only the strict canonical form; see the module docs.
pub fn parse(raw: &str) -> Result<PairingUri, &'static str> {
    if raw.len() > MAX_URI_LEN {
        return Err("pairing URI too long");
    }
    let rest = raw
        .strip_prefix(PAIRING_URL_PREFIX)
        .ok_or("unexpected pairing URI prefix")?;
    if rest.is_empty() {
        return Err("missing pairing parameters");
    }
    let pairs: Vec<&str> = rest.split('&').collect();
    if pairs.iter().any(|pair| pair.is_empty()) {
        return Err("empty pairing parameter");
    }
    let expected: &[&str] = if pairs.len() == 5 {
        &["v", "ip", "port", "fp", "name"]
    } else if pairs.len() == 6 {
        &["v", "ip", "port", "fp", "name", "t"]
    } else {
        return Err("unexpected pairing parameters");
    };
    let values: Vec<&str> = pairs
        .iter()
        .zip(expected)
        .map(|(pair, key)| {
            let (found, value) = pair.split_once('=').ok_or("malformed parameter")?;
            if found != *key {
                return Err("unexpected pairing parameter");
            }
            if value.contains('=') {
                return Err("non-canonical pairing parameter");
            }
            Ok(value)
        })
        .collect::<Result<_, _>>()?;
    // Version is canonical text, so "+3", "03" and "2" all fail here.
    if values[0] != crate::wire::VERSION.to_string() {
        return Err("unsupported pairing URI version");
    }
    let ip: Ipv4Addr = values[1].parse().map_err(|_| "invalid ip")?;
    if values[1] != ip.to_string() || !valid_ip(ip) {
        return Err("invalid ip");
    }
    let port: u16 = values[2].parse().map_err(|_| "invalid port")?;
    if values[2] != port.to_string() || port < MIN_PORT {
        return Err("invalid port");
    }
    let fingerprint = Fingerprint::parse_hex(values[3]).ok_or("invalid fingerprint")?;
    let decoded_name = percent_decode(values[4])?;
    if percent_encode(&decoded_name) != values[4] {
        return Err("non-canonical name encoding");
    }
    let name = DisplayName::new(decoded_name).ok_or("invalid computer name")?;
    let token = if values.len() == 6 {
        Some(PairingToken::parse_hex(values[5]).ok_or("invalid pairing token")?)
    } else {
        None
    };
    PairingUri::new(ip, port, fingerprint, name, token).ok_or("invalid pairing URI")
}

pub(crate) fn percent_encode(input: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(HEX[(byte >> 4) as usize] as char);
            out.push(HEX[(byte & 0x0F) as usize] as char);
        }
    }
    out
}

fn percent_decode(input: &str) -> Result<String, &'static str> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err("truncated percent escape");
                }
                let hi = hex_value(bytes[i + 1]).ok_or("invalid percent escape")?;
                let lo = hex_value(bytes[i + 2]).ok_or("invalid percent escape")?;
                out.push((hi << 4) | lo);
                i += 3;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|_| "invalid utf-8 in name")
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn sample() -> PairingUri {
        PairingUri::new(
            Ipv4Addr::new(192, 168, 1, 42),
            47165,
            Fingerprint::parse_hex(&"0123456789abcdef".repeat(4)).unwrap(),
            DisplayName::new("Marv's PC (Home)").unwrap(),
            None,
        )
        .unwrap()
    }

    #[test]
    fn canonical_round_trip_is_exact() {
        let uri = sample();
        let encoded = uri.format();
        assert_eq!(
            encoded,
            format!(
                "https://omamic.m4marvin.com/pair#v=3&ip=192.168.1.42&port=47165&fp={}&name=Marv%27s%20PC%20%28Home%29",
                "0123456789abcdef".repeat(4)
            )
        );
        let parsed = parse(&encoded).unwrap();
        assert_eq!(parsed, uri);
        assert_eq!(parsed.format(), encoded);
    }

    #[test]
    fn adversarial_spellings_are_rejected() {
        let uri = sample();
        let valid = uri.format();
        let fp = "0123456789abcdef".repeat(4);
        let mut cases: Vec<String> = vec![
            valid.replace("v=3", "v=+3"),
            valid.replace("v=3", "v=2"),
            valid.replace("v=3", "v=03"),
            valid.replace("port=47165", "port=+47165"),
            valid.replace("port=47165", "port=047165"),
            valid.replace("port=47165", "port=1023"),
            valid.replace("port=47165", "port=65536"),
            valid.replace("port=47165", "port=0"),
            valid.replace("ip=192.168.1.42", "ip=0.0.0.0"),
            valid.replace("ip=192.168.1.42", "ip=224.0.0.1"),
            valid.replace("ip=192.168.1.42", "ip=255.255.255.255"),
            valid.replace(&fp, &fp.to_uppercase()),
            format!("{valid}&x=1"),
            format!("{valid}&fp={fp}"),
            valid.replace("&ip=", "&&ip="),
            format!("{valid}&"),
            format!("{valid}/"),
            valid.replace("name=Marv%27s%20PC%20%28Home%29", "name=Marv&s PC"),
            valid.replace("name=Marv%27s%20PC%20%28Home%29", "name=C++PC"),
            valid.replace("name=Marv%27s%20PC%20%28Home%29", "name=C%2b%2bPC"),
            valid.replace("name=Marv%27s%20PC%20%28Home%29", "name=%0A"),
            valid.replace("name=Marv%27s%20PC%20%28Home%29", "name="),
            format!(" {valid}"),
            format!("{valid} "),
            valid.replace("https://omamic.m4marvin.com/pair#", "omamic://pair#"),
            valid.replace("pair#", "pair?"),
            valid.replace("pair#", "PAIR#"),
            "x".repeat(MAX_URI_LEN + 1),
        ];
        cases.push(format!("{valid}&t={}", "a".repeat(31)));
        cases.push(format!("{valid}&t={}", "a".repeat(33)));
        cases.push(format!("{valid}&t={}", "A".repeat(32)));
        cases.push(format!("{valid}&t={}&t={}", "b".repeat(32), "c".repeat(32)));
        for bad in &cases {
            assert!(parse(bad).is_err(), "expected rejection: {bad}");
        }
        // The same token in lowercase canonical form is accepted.
        assert!(parse(&format!("{valid}&t={}", "0123456789abcdef".repeat(2))).is_ok());
    }

    fn name_text() -> impl Strategy<Value = DisplayName> {
        prop::collection::vec(
            prop_oneof![
                Just('a'),
                Just('Z'),
                Just('0'),
                Just(' '),
                Just('&'),
                Just('%'),
                Just('+'),
                Just('='),
                Just('?'),
                Just('/'),
                Just('\''),
                Just('é'),
            ],
            1..=64,
        )
        .prop_map(|chars| {
            DisplayName::new(chars.into_iter().collect::<String>())
                .expect("generated name is valid")
        })
    }
    fn valid_ip_strategy() -> impl Strategy<Value = Ipv4Addr> {
        any::<Ipv4Addr>().prop_filter("reachable unicast", |ip| valid_ip(*ip))
    }

    proptest! {
        #[test]
        fn valid_uris_round_trip_exactly(
            ip in valid_ip_strategy(),
            port in 1024u16..=65535,
            fingerprint in any::<[u8; 32]>().prop_map(Fingerprint),
            name in name_text(),
            token in proptest::option::weighted(0.99, any::<[u8; 16]>())
        ) {
            let uri = PairingUri::new(
                ip,
                port,
                fingerprint,
                name,
                token.map(PairingToken),
            )
            .expect("generated uri is valid");
            let encoded = uri.format();
            prop_assert_eq!(parse(&encoded).unwrap(), uri);
            prop_assert_eq!(parse(&encoded).unwrap().format(), encoded);
        }

        #[test]
        fn accepted_strings_are_canonical(
            text in prop::collection::vec(
                prop_oneof![Just('a'), Just('F'), Just('0'), Just('&'), Just('='), Just('%'), Just('+'), Just('/'), Just('#'), Just('é')],
                0..300,
            )
            .prop_map(|chars| chars.into_iter().collect::<String>())
        ) {
            if let Ok(parsed) = parse(&text) {
                prop_assert_eq!(parsed.format(), text);
            }
        }
    }
}
