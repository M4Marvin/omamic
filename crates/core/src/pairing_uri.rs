use crate::protocol::VERSION;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4};

pub const PAIRING_URL_PREFIX: &str = "https://omamic.m4marvin.com/pair#";

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PairingUri {
    pub version: u8,
    pub ip: Ipv4Addr,
    pub port: u16,
    pub fingerprint: String,
    pub name: String,
    pub token: Option<String>,
}

impl PairingUri {
    pub fn endpoint(&self) -> SocketAddr {
        SocketAddr::V4(SocketAddrV4::new(self.ip, self.port))
    }

    pub fn format(&self) -> Result<String, &'static str> {
        validate(self)?;
        let mut out = format!(
            "{PAIRING_URL_PREFIX}v={}&ip={}&port={}&fp={}&name={}",
            self.version,
            self.ip,
            self.port,
            self.fingerprint.to_ascii_lowercase(),
            percent_encode(&self.name)
        );
        if let Some(token) = &self.token {
            out.push_str(&format!("&t={}", token.to_ascii_lowercase()));
        }
        Ok(out)
    }
}

fn valid_ip(ip: Ipv4Addr) -> bool {
    !ip.is_unspecified() && !ip.is_multicast() && !ip.is_broadcast()
}

fn validate(uri: &PairingUri) -> Result<(), &'static str> {
    if uri.version != VERSION {
        return Err("unsupported pairing URI version");
    }
    if !valid_ip(uri.ip) {
        return Err("invalid IPv4 address");
    }
    if uri.port < 1024 {
        return Err("invalid port");
    }
    if uri.fingerprint.len() != 64 || !uri.fingerprint.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid certificate fingerprint");
    }
    if uri.name.is_empty()
        || uri.name.chars().count() > 64
        || uri.name.chars().any(char::is_control)
    {
        return Err("invalid computer name");
    }
    if let Some(token) = &uri.token
        && (token.len() != 32 || !token.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("invalid pairing token");
    }
    Ok(())
}

/// Parses and strictly validates an `omamic` pairing URI (`https://omamic.m4marvin.com/pair#...`
/// or `omamic://pair#...`).
pub fn parse(raw: &str) -> Result<PairingUri, &'static str> {
    let trimmed = raw.trim();
    let (base, params) = if let Some((b, f)) = trimmed.split_once('#') {
        (b, f)
    } else if let Some((b, q)) = trimmed.split_once('?') {
        (b, q)
    } else {
        return Err("missing pairing parameters");
    };

    let base_lower = base.to_ascii_lowercase();
    let base_trimmed = base_lower.trim_end_matches('/');
    if base_trimmed != "https://omamic.m4marvin.com/pair" && base_trimmed != "omamic://pair" {
        return Err("unexpected pairing URI prefix");
    }

    let mut version: Option<u8> = None;
    let mut ip: Option<Ipv4Addr> = None;
    let mut port: Option<u16> = None;
    let mut fp: Option<String> = None;
    let mut name: Option<String> = None;
    let mut token: Option<String> = None;

    for pair in params.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, val) = pair.split_once('=').ok_or("malformed parameter")?;
        match key {
            "v" => {
                if version.is_some() {
                    return Err("duplicate version");
                }
                version = Some(val.parse().map_err(|_| "invalid version")?);
            }
            "ip" => {
                if ip.is_some() {
                    return Err("duplicate ip");
                }
                ip = Some(val.parse().map_err(|_| "invalid ip")?);
            }
            "port" => {
                if port.is_some() {
                    return Err("duplicate port");
                }
                port = Some(val.parse().map_err(|_| "invalid port")?);
            }
            "fp" => {
                if fp.is_some() {
                    return Err("duplicate fingerprint");
                }
                fp = Some(val.to_ascii_lowercase());
            }
            "name" => {
                if name.is_some() {
                    return Err("duplicate name");
                }
                name = Some(percent_decode(val)?);
            }
            "t" => {
                if token.is_some() {
                    return Err("duplicate token");
                }
                token = Some(val.to_ascii_lowercase());
            }
            _ => {}
        }
    }

    let parsed = PairingUri {
        version: version.ok_or("missing version")?,
        ip: ip.ok_or("missing ip")?,
        port: port.ok_or("missing port")?,
        fingerprint: fp.ok_or("missing fingerprint")?,
        name: name.ok_or("missing name")?,
        token,
    };
    validate(&parsed)?;
    Ok(parsed)
}

pub fn percent_encode(input: &str) -> String {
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

pub fn percent_decode(input: &str) -> Result<String, &'static str> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err("truncated percent escape");
                }
                let hi = hex_val(bytes[i + 1]).ok_or("invalid percent escape")?;
                let lo = hex_val(bytes[i + 2]).ok_or("invalid percent escape")?;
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

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_universal_https_and_custom_scheme_uris() {
        let fp = "0123456789abcdef".repeat(4);
        let original = PairingUri {
            version: VERSION,
            ip: Ipv4Addr::new(192, 168, 1, 42),
            port: 47165,
            fingerprint: fp.clone(),
            name: "Marv's PC (Home)".into(),
            token: None,
        };
        let encoded = original.format().unwrap();
        assert_eq!(
            encoded,
            format!(
                "https://omamic.m4marvin.com/pair#v=2&ip=192.168.1.42&port=47165&fp={fp}&name=Marv%27s%20PC%20%28Home%29"
            )
        );
        assert_eq!(parse(&encoded), Ok(original.clone()));

        let custom = encoded.replace("https://omamic.m4marvin.com/pair#", "omamic://pair#");
        assert_eq!(parse(&custom), Ok(original));
    }

    #[test]
    fn rejects_invalid_and_tampered_pairing_uris() {
        let fp = "a".repeat(64);
        let valid = format!(
            "https://omamic.m4marvin.com/pair#v=2&ip=192.168.1.10&port=47165&fp={fp}&name=Studio"
        );
        assert!(parse(&valid).is_ok());
        // The superseded v1 wire format is rejected, not silently accepted.
        assert!(parse(&valid.replace("v=2", "v=1")).is_err());
        assert!(parse(&valid.replace("v=2", "v=3")).is_err());

        for bad in [
            "",
            "https://evil.example/pair#v=2&ip=192.168.1.10&port=47165&fp=00&name=PC",
            &valid.replace("ip=192.168.1.10", "ip=0.0.0.0"),
            &valid.replace("ip=192.168.1.10", "ip=224.0.0.1"),
            &valid.replace("ip=192.168.1.10", "ip=255.255.255.255"),
            &valid.replace("port=47165", "port=80"),
            &valid.replace(&fp, "deadbeef"),
            &valid.replace("name=Studio", "name="),
            &valid.replace("name=Studio", "name=bad%0Aname"),
            "https://omamic.m4marvin.com/pair#v=2&ip=192.168.1.10&port=47165&fp=zz",
        ] {
            assert!(parse(bad).is_err(), "expected error for {bad}");
        }
    }

    #[test]
    fn a_version_1_uri_is_rejected_now_that_the_wire_is_version_2() {
        let fp = "a".repeat(64);
        let legacy = format!(
            "https://omamic.m4marvin.com/pair#v=1&ip=192.168.1.10&port=47165&fp={fp}&name=Studio"
        );
        assert!(parse(&legacy).is_err());
        // Formatting is pinned to the current wire version too.
        let uri = PairingUri {
            version: 1,
            ip: Ipv4Addr::new(192, 168, 1, 10),
            port: 47165,
            fingerprint: fp,
            name: "Studio".into(),
            token: None,
        };
        assert!(uri.format().is_err());
    }

    #[test]
    fn pairing_uri_roundtrip_with_token() {
        let uri = PairingUri {
            version: VERSION,
            ip: Ipv4Addr::new(192, 168, 1, 42),
            port: 47165,
            fingerprint: "a".repeat(64),
            name: "Studio".into(),
            token: Some("0123456789ABCDEF0123456789abcdef".into()),
        };
        let encoded = uri.format().unwrap();
        assert!(encoded.contains("&t=0123456789abcdef0123456789abcdef"));
        let parsed = parse(&encoded).unwrap();
        assert_eq!(
            parsed.token,
            Some("0123456789abcdef0123456789abcdef".into())
        );
    }

    #[test]
    fn pairing_uri_rejects_duplicate_keys() {
        let fp = "a".repeat(64);
        let dup_fp = format!(
            "https://omamic.m4marvin.com/pair#v=2&ip=192.168.1.10&port=47165&fp={fp}&fp={fp}&name=Studio"
        );
        assert!(parse(&dup_fp).is_err());
        let dup_token = format!(
            "https://omamic.m4marvin.com/pair#v=2&ip=192.168.1.10&port=47165&fp={fp}&name=Studio&t={}&t={}",
            "0".repeat(32),
            "1".repeat(32)
        );
        assert!(parse(&dup_token).is_err());
    }

    #[test]
    fn pairing_uri_preserves_plus_in_name() {
        let fp = "a".repeat(64);
        let raw = format!(
            "https://omamic.m4marvin.com/pair#v=2&ip=192.168.1.10&port=47165&fp={fp}&name=C++PC"
        );
        assert_eq!(parse(&raw).unwrap().name, "C++PC");
        let uri = PairingUri {
            version: VERSION,
            ip: Ipv4Addr::new(192, 168, 1, 10),
            port: 47165,
            fingerprint: fp,
            name: "C++PC".into(),
            token: None,
        };
        assert!(uri.format().unwrap().contains("name=C%2B%2BPC"));
        assert_eq!(parse(&uri.format().unwrap()).unwrap().name, "C++PC");
    }
}
