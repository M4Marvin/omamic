//! The USB-tether decisions, given what the shell enumerates and resolves.
//! The mechanism (interface enumeration, the raw mDNS lookup) stays in the
//! shell; whether to move the session is decided here, from
//! `SessionService.followUsb` and `UsbRoutes`.
use super::{Computer, Link, Subnet};
use std::net::{IpAddr, SocketAddr};
use std::str::FromStr;

impl Subnet {
    /// Whether a tether subnet contains a socket address.
    pub fn contains_socket(&self, endpoint: SocketAddr) -> bool {
        let IpAddr::V4(ip) = endpoint.ip() else {
            return false;
        };
        let value = u32::from(ip);
        let mask = if self.prefix == 0 {
            0
        } else {
            u32::MAX << (32 - self.prefix)
        };
        (value & mask) == (self.address & mask)
    }

    /// Whether a tether subnet contains an `ip:port` endpoint.
    pub fn contains(&self, endpoint: &str) -> bool {
        let host = endpoint.rsplit_once(':').map_or(endpoint, |(host, _)| host);
        let octets: Vec<&str> = host.split('.').collect();
        if octets.len() != 4 {
            return false;
        }
        let mut value = 0u32;
        for octet in octets {
            let Ok(octet) = octet.parse::<u8>() else {
                return false;
            };
            value = (value << 8) | u32::from(octet);
        }
        let mask = if self.prefix == 0 {
            0
        } else {
            u32::MAX << (32 - self.prefix)
        };
        (value & mask) == (self.address & mask)
    }
}

/// The link the connected endpoint rides, as `ComputerCard` classified it.
pub fn link_of(usb: &crate::ui::UsbView, endpoint: Option<String>) -> Link {
    let Some(subnets) = &usb.subnets else {
        return Link::None;
    };
    if subnets.is_empty() {
        return Link::Wifi;
    }
    let on_tether = endpoint
        .and_then(|endpoint| SocketAddr::from_str(&endpoint).ok())
        .is_some_and(|address| subnets.iter().any(|subnet| subnet.contains_socket(address)));
    if on_tether { Link::Usb } else { Link::Tethered }
}

/// Puts endpoints that answer over USB first, as `UsbRoutes.prefer` did.
pub fn prefer(mut computers: Vec<Computer>, subnets: &[Subnet]) -> Vec<Computer> {
    for computer in &mut computers {
        let mut endpoints = computer.endpoints.clone();
        endpoints.sort_by_key(|endpoint| {
            if subnets.iter().any(|subnet| subnet.contains(endpoint)) {
                0
            } else {
                1
            }
        });
        endpoints.dedup();
        if let Some(endpoint) = endpoints.first() {
            computer.endpoint = endpoint.clone();
        }
        computer.endpoints = endpoints;
    }
    computers
}

#[cfg(test)]
mod tests {
    use super::*;

    fn subnet(address: &str, prefix: u8) -> Subnet {
        let octets: Vec<u8> = address.split('.').map(|o| o.parse().unwrap()).collect();
        Subnet {
            address: u32::from_be_bytes(octets.try_into().unwrap()),
            prefix,
        }
    }

    fn computer(name: &str, endpoints: &[&str]) -> Computer {
        Computer {
            name: name.into(),
            fingerprint: "0".repeat(64),
            endpoint: endpoints[0].into(),
            endpoints: endpoints.iter().map(|e| e.to_string()).collect(),
            version: crate::protocol_version().to_string(),
        }
    }

    #[test]
    fn a_subnet_contains_its_own_addresses_and_not_others() {
        let tether = subnet("192.168.42.10", 24);
        assert!(tether.contains("192.168.42.7:47165"));
        assert!(tether.contains("192.168.42.7"));
        assert!(!tether.contains("192.168.43.7:47165"));
        assert!(!tether.contains("not an address"));
        assert!(!tether.contains("[::1]:47165"));
    }

    #[test]
    fn tether_endpoints_sort_first() {
        let tether = subnet("192.168.42.10", 24);
        let ordered = prefer(
            vec![computer(
                "Studio",
                &["192.168.1.5:47165", "192.168.42.7:47165"],
            )],
            &[tether],
        );
        assert_eq!(ordered[0].endpoint, "192.168.42.7:47165");
        assert_eq!(ordered[0].endpoints[0], "192.168.42.7:47165");
        assert_eq!(ordered[0].endpoints[1], "192.168.1.5:47165");
    }
}
