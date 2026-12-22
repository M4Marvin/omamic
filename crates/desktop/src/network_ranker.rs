//! Multi-homed network interface ranking and virtual adapter hard-exclusion.
//!
//! # Transport Tiering Rationale
//!
//! - **Tier 1 — USB Tethering / RNDIS (`InterfaceTier::UsbTethering`)**:
//!   USB Tethering / RNDIS is our Tier 1 first-class zero-config UDP QUIC
//!   transport (~1–2 ms jitter).
//! - **Why not raw `adb reverse`?**
//!   Raw `adb reverse` only forwards TCP (not UDP QUIC); therefore USB
//!   Tethering / RNDIS is the primary wired UDP QUIC transport.
//! - **Tier 2 — Primary LAN (`InterfaceTier::PrimaryLan`)**:
//!   RFC 1918 wired Ethernet (`eth*`, `enp*`, `eno*`, `ens*`) is preferred over
//!   Wi-Fi (`wl*`, `Wi-Fi`), which is preferred over other RFC 1918 subnets, with
//!   non-RFC1918 non-CGNAT addresses kept only as a lowest-priority fallback.
//! - **Hard Exclusion**:
//!   Loopback, down, unspecified, link-local (`169.254.0.0/16`), tunnel,
//!   CGNAT/VPN overlay (`100.64.0.0/10`), and known virtual/container/VM/VPN
//!   adapters (`vEthernet (WSL)`, `docker0`, `tailscale0`, `wg0`, etc.) are
//!   deterministically excluded unless explicitly selected via `--bind`.

use std::net::{IpAddr, Ipv4Addr};

/// Interface priority tier, ordered from highest preference to lowest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub enum InterfaceTier {
    /// USB Tethering / RNDIS wired UDP QUIC transport (~1–2 ms jitter).
    UsbTethering = 1,
    /// Physical LAN interface (wired Ethernet, Wi-Fi, or fallback IPv4).
    PrimaryLan = 2,
}

/// Snapshot of a single IPv4-capable network interface from the OS or tests.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct InterfaceInfo {
    /// OS interface name (e.g., `enp0s20f0u2`, `wlan0`, `Ethernet`).
    pub name: String,
    /// Hardware or driver description (populated on Windows; empty if unavailable).
    pub description: String,
    /// Assigned IPv4 address.
    pub ipv4: Ipv4Addr,
    /// Whether the interface is administratively and operationally up.
    pub is_up: bool,
    /// Whether the OS marks this interface as a loopback device.
    pub is_loopback: bool,
    /// Whether the OS marks this interface as a tunnel or point-to-point VPN.
    pub is_tunnel: bool,
}

/// Validated and scored interface candidate eligible for LAN/USB QUIC binding.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RankedInterface {
    /// Underlying interface snapshot.
    pub info: InterfaceInfo,
    /// Assigned transport tier.
    pub tier: InterfaceTier,
    /// Higher scores indicate stronger preference within the same tier.
    pub score: u32,
}

/// Deterministic ranking report containing eligible candidates and exclusions.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct InterfaceReport {
    /// Eligible interfaces sorted by `(tier ASC, score DESC, name ASC, ipv4 ASC)`.
    pub ranked: Vec<RankedInterface>,
    /// Interfaces rejected by hard-exclusion rules, with human-readable reasons.
    pub excluded: Vec<ExcludedInterface>,
}

/// Record of an interface rejected by hard-exclusion rules.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ExcludedInterface {
    /// Interface name.
    pub name: String,
    /// IPv4 address observed on the excluded interface.
    pub ipv4: Ipv4Addr,
    /// Exact hard-exclusion reason.
    pub reason: String,
}

const VIRTUAL_NAME_PREFIXES: &[&str] = &[
    "docker",
    "br-",
    "veth",
    "virbr",
    "cni",
    "podman",
    "tailscale",
    "wg",
    "zt",
    "tun",
    "tap",
    "utun",
    "vboxnet",
    "vmnet",
    "kube",
    "flannel",
    "cilium",
    "dummy",
];

const VIRTUAL_SUBSTRINGS: &[&str] = &[
    "vethernet",
    "wsl",
    "default switch",
    "hyper-v",
    "vmware",
    "virtualbox",
    "tailscale",
    "wireguard",
    "zerotier",
    "loopback",
    "nordlynx",
    "proton",
    "mullvad",
    "wintun",
    "tap-windows",
    "teredo",
    "isatap",
];

const USB_SUBSTRINGS: &[&str] = &[
    "remote ndis",
    "usb rndis",
    "rndis",
    "android",
    "usb ethernet",
    "tethering",
];

const WIRED_NAME_PREFIXES: &[&str] = &["eth", "enp", "eno", "ens", "em", "enx"];

/// Returns `true` if `ip` is in an RFC 1918 private range
/// (`10.0.0.0/8`, `172.16.0.0/12`, or `192.168.0.0/16`).
pub fn is_rfc1918(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 10 || (a == 172 && (16..=31).contains(&b)) || (a == 192 && b == 168)
}

/// Returns `true` if `ip` is in the CGNAT / Tailscale overlay range (`100.64.0.0/10`).
pub fn is_cgnat(ip: Ipv4Addr) -> bool {
    let [a, b, ..] = ip.octets();
    a == 100 && (64..=127).contains(&b)
}

fn is_loopback_name(name_lower: &str) -> bool {
    name_lower == "lo"
        || (name_lower.starts_with("lo")
            && name_lower.len() > 2
            && name_lower[2..].bytes().all(|b| b.is_ascii_digit()))
}

fn has_usb_port_tag(name_lower: &str) -> bool {
    name_lower.strip_prefix("enp").is_some_and(|rest| {
        rest.as_bytes()
            .windows(2)
            .any(|w| w[0] == b'u' && w[1].is_ascii_digit())
    })
}

fn is_wifi(name_lower: &str, desc_lower: &str) -> bool {
    name_lower.starts_with("wl")
        || [name_lower, desc_lower].iter().any(|s| {
            s.contains("wi-fi")
                || s.contains("wifi")
                || s.contains("wireless")
                || s.contains("wlan")
                || s.contains("802.11")
        })
}

fn is_wired_lan(name_lower: &str, desc_lower: &str) -> bool {
    WIRED_NAME_PREFIXES
        .iter()
        .any(|prefix| name_lower.starts_with(prefix))
        || name_lower.contains("ethernet")
        || desc_lower.contains("ethernet")
        || name_lower.starts_with("local area connection")
}

/// Returns `Some(reason)` if `info` must be hard-excluded from LAN/USB ranking.
pub fn exclusion_reason(info: &InterfaceInfo) -> Option<&'static str> {
    if !info.is_up {
        return Some("interface down");
    }
    if info.is_loopback || info.ipv4.is_loopback() {
        return Some("loopback");
    }
    if info.ipv4.is_unspecified() {
        return Some("unspecified");
    }
    if info.ipv4.is_link_local() {
        return Some("link-local");
    }
    if info.is_tunnel {
        return Some("tunnel interface");
    }
    if is_cgnat(info.ipv4) {
        return Some("CGNAT/VPN overlay (100.64.0.0/10)");
    }

    let name_lower = info.name.to_ascii_lowercase();
    let desc_lower = info.description.to_ascii_lowercase();

    if is_loopback_name(&name_lower)
        || VIRTUAL_NAME_PREFIXES
            .iter()
            .any(|prefix| name_lower.starts_with(prefix))
        || VIRTUAL_SUBSTRINGS
            .iter()
            .any(|sub| name_lower.contains(sub) || desc_lower.contains(sub))
    {
        return Some("virtual/container/VPN interface");
    }

    None
}

/// Returns `true` when `info` represents a USB Tethering / RNDIS adapter.
pub fn is_usb_tethering(info: &InterfaceInfo) -> bool {
    let name_lower = info.name.to_ascii_lowercase();
    let desc_lower = info.description.to_ascii_lowercase();

    if name_lower.starts_with("usb")
        || name_lower.starts_with("rndis")
        || has_usb_port_tag(&name_lower)
    {
        return true;
    }

    if name_lower.starts_with("enx") && desc_lower.contains("usb") {
        return true;
    }

    USB_SUBSTRINGS
        .iter()
        .any(|sub| name_lower.contains(sub) || desc_lower.contains(sub))
}

fn score_interface(info: &InterfaceInfo) -> (InterfaceTier, u32) {
    if is_usb_tethering(info) {
        let bonus = if is_rfc1918(info.ipv4) { 50 } else { 0 };
        return (InterfaceTier::UsbTethering, 1000 + bonus);
    }

    if !is_rfc1918(info.ipv4) {
        return (InterfaceTier::PrimaryLan, 100);
    }

    let name_lower = info.name.to_ascii_lowercase();
    let desc_lower = info.description.to_ascii_lowercase();

    let score = if is_wifi(&name_lower, &desc_lower) {
        400
    } else if is_wired_lan(&name_lower, &desc_lower) {
        500
    } else {
        300
    };
    (InterfaceTier::PrimaryLan, score)
}

/// Ranks `interfaces` deterministically, placing rejected adapters in `excluded`.
pub fn rank_interfaces(interfaces: &[InterfaceInfo]) -> InterfaceReport {
    let mut ranked = Vec::new();
    let mut excluded = Vec::new();

    for info in interfaces {
        if let Some(reason) = exclusion_reason(info) {
            excluded.push(ExcludedInterface {
                name: info.name.clone(),
                ipv4: info.ipv4,
                reason: reason.to_string(),
            });
            continue;
        }
        let (tier, score) = score_interface(info);
        ranked.push(RankedInterface {
            info: info.clone(),
            tier,
            score,
        });
    }

    ranked.sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| b.score.cmp(&a.score))
            .then_with(|| a.info.name.cmp(&b.info.name))
            .then_with(|| a.info.ipv4.cmp(&b.info.ipv4))
    });

    InterfaceReport { ranked, excluded }
}

/// Selects the best IPv4 bind/advertisement address from `interfaces`, honoring
/// an explicit non-unspecified `bind_override` (`--bind`) above all exclusions.
pub fn select_best_lan_ipv4(
    interfaces: &[InterfaceInfo],
    bind_override: Option<IpAddr>,
) -> Ipv4Addr {
    if let Some(IpAddr::V4(ip)) = bind_override
        && !ip.is_unspecified()
    {
        return ip;
    }

    rank_interfaces(interfaces)
        .ranked
        .first()
        .map(|entry| entry.info.ipv4)
        .unwrap_or(Ipv4Addr::LOCALHOST)
}

/// Enumerates IPv4 network interfaces on Linux via `libc::getifaddrs`.
#[cfg(target_os = "linux")]
pub fn enumerate_system_interfaces() -> Vec<InterfaceInfo> {
    use std::{ffi::CStr, ptr};

    struct IfAddrsGuard(*mut libc::ifaddrs);

    impl Drop for IfAddrsGuard {
        fn drop(&mut self) {
            if !self.0.is_null() {
                // SAFETY: `self.0` was allocated by `libc::getifaddrs` and has not been freed yet.
                unsafe { libc::freeifaddrs(self.0) };
            }
        }
    }

    let mut head: *mut libc::ifaddrs = ptr::null_mut();
    // SAFETY: `head` is a valid aligned out-pointer for `getifaddrs`.
    if unsafe { libc::getifaddrs(&mut head) } != 0 || head.is_null() {
        return Vec::new();
    }
    let guard = IfAddrsGuard(head);

    let mut interfaces = Vec::new();
    let mut cursor = guard.0;
    while !cursor.is_null() {
        // SAFETY: `cursor` is non-null and points to a valid node in the `getifaddrs` list.
        let ifa = unsafe { &*cursor };
        let next = ifa.ifa_next;

        if !ifa.ifa_addr.is_null() && !ifa.ifa_name.is_null() {
            // SAFETY: `ifa.ifa_addr` is non-null and points to a kernel-populated `sockaddr`.
            let family = unsafe { (*ifa.ifa_addr).sa_family };
            if i32::from(family) == libc::AF_INET {
                let sin_ptr = ifa.ifa_addr.cast::<libc::sockaddr_in>();
                // SAFETY: `sa_family == AF_INET`, so `ifa_addr` holds a `sockaddr_in`.
                let sin = unsafe { ptr::read_unaligned(sin_ptr) };
                let ipv4 = Ipv4Addr::from(sin.sin_addr.s_addr.to_ne_bytes());

                // SAFETY: `ifa.ifa_name` is non-null and NUL-terminated per `getifaddrs(3)`.
                let c_name = unsafe { CStr::from_ptr(ifa.ifa_name) };
                let name = c_name.to_string_lossy().into_owned();

                let flags = ifa.ifa_flags;
                let up_flag = libc::IFF_UP as u32;
                let running_flag = libc::IFF_RUNNING as u32;
                let loopback_flag = libc::IFF_LOOPBACK as u32;
                let p2p_flag = libc::IFF_POINTOPOINT as u32;

                let is_up = (flags & up_flag) != 0 && (flags & running_flag) != 0;
                let is_loopback = (flags & loopback_flag) != 0;
                let is_p2p = (flags & p2p_flag) != 0;

                let mut info = InterfaceInfo {
                    name,
                    description: String::new(),
                    ipv4,
                    is_up,
                    is_loopback,
                    is_tunnel: false,
                };
                if is_p2p && !is_usb_tethering(&info) {
                    info.is_tunnel = true;
                }
                interfaces.push(info);
            }
        }

        cursor = next;
    }

    interfaces
}

/// Enumerates IPv4 network interfaces on Windows via `GetAdaptersAddresses`.
#[cfg(windows)]
pub fn enumerate_system_interfaces() -> Vec<InterfaceInfo> {
    use std::{mem, ptr};
    use windows_sys::Win32::{
        Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_SUCCESS},
        NetworkManagement::{
            IpHelper::{
                GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST,
                GetAdaptersAddresses, IF_TYPE_SOFTWARE_LOOPBACK, IF_TYPE_TUNNEL,
                IP_ADAPTER_ADDRESSES_LH,
            },
            Ndis::IfOperStatusUp,
        },
        Networking::WinSock::{AF_INET, SOCKADDR_IN},
    };

    fn pwstr_to_string(ptr: windows_sys::core::PWSTR) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        loop {
            // SAFETY: `ptr` is non-null and `len` stays within the NUL-terminated UTF-16 buffer.
            let elem = unsafe { ptr.add(len) };
            // SAFETY: `elem` points to a valid `u16` at or before the NUL terminator.
            if unsafe { *elem } == 0 {
                break;
            }
            len += 1;
        }
        // SAFETY: `ptr` is valid for `len` `u16` code units prior to the NUL terminator.
        let slice = unsafe { std::slice::from_raw_parts(ptr, len) };
        String::from_utf16_lossy(slice)
    }

    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut buf_len: u32 = 16 * 1024;
    let mut buf = vec![0u64; (buf_len as usize).div_ceil(mem::size_of::<u64>())];

    let mut status = ERROR_BUFFER_OVERFLOW;
    for _ in 0..4 {
        // SAFETY: `buf` is 8-byte aligned and provides `buf_len` writable bytes for `GetAdaptersAddresses`.
        status = unsafe {
            GetAdaptersAddresses(
                u32::from(AF_INET),
                flags,
                ptr::null(),
                buf.as_mut_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>(),
                &mut buf_len,
            )
        };
        if status != ERROR_BUFFER_OVERFLOW {
            break;
        }
        buf.resize((buf_len as usize).div_ceil(mem::size_of::<u64>()), 0);
    }

    if status != ERROR_SUCCESS {
        return Vec::new();
    }

    let mut interfaces = Vec::new();
    let mut adapter_ptr = buf.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
    while !adapter_ptr.is_null() {
        // SAFETY: `adapter_ptr` points to a valid `IP_ADAPTER_ADDRESSES_LH` node inside `buf`.
        let adapter = unsafe { &*adapter_ptr };
        let name = pwstr_to_string(adapter.FriendlyName);
        let description = pwstr_to_string(adapter.Description);
        let is_up = adapter.OperStatus == IfOperStatusUp;
        let is_loopback = adapter.IfType == IF_TYPE_SOFTWARE_LOOPBACK;
        let adapter_is_tunnel = adapter.IfType == IF_TYPE_TUNNEL;

        let mut unicast_ptr = adapter.FirstUnicastAddress;
        while !unicast_ptr.is_null() {
            // SAFETY: `unicast_ptr` points to a valid `IP_ADAPTER_UNICAST_ADDRESS_LH` inside `buf`.
            let unicast = unsafe { &*unicast_ptr };
            let sock_addr = unicast.Address;
            if !sock_addr.lpSockaddr.is_null()
                && sock_addr.iSockaddrLength >= mem::size_of::<SOCKADDR_IN>() as i32
            {
                let sin_ptr = sock_addr.lpSockaddr.cast::<SOCKADDR_IN>();
                // SAFETY: `iSockaddrLength >= size_of::<SOCKADDR_IN>()`, so reading `SOCKADDR_IN` is in bounds.
                let sin = unsafe { ptr::read_unaligned(sin_ptr) };
                if sin.sin_family == AF_INET {
                    // SAFETY: `sin_family == AF_INET`, so `S_un_b` holds the 4 IPv4 octets.
                    let bytes = unsafe { sin.sin_addr.S_un.S_un_b };
                    let ipv4 = Ipv4Addr::new(bytes.s_b1, bytes.s_b2, bytes.s_b3, bytes.s_b4);
                    let mut info = InterfaceInfo {
                        name: name.clone(),
                        description: description.clone(),
                        ipv4,
                        is_up,
                        is_loopback,
                        is_tunnel: false,
                    };
                    if adapter_is_tunnel && !is_usb_tethering(&info) {
                        info.is_tunnel = true;
                    }
                    interfaces.push(info);
                }
            }
            unicast_ptr = unicast.Next;
        }

        adapter_ptr = adapter.Next;
    }

    interfaces
}

/// Fallback interface enumeration for unsupported platforms.
#[cfg(not(any(target_os = "linux", windows)))]
pub fn enumerate_system_interfaces() -> Vec<InterfaceInfo> {
    Vec::new()
}

/// Returns the full ranked/excluded interface report for the current host.
pub fn system_interface_report() -> InterfaceReport {
    rank_interfaces(&enumerate_system_interfaces())
}

/// Returns the best LAN/USB IPv4 address on the current host, honoring `bind_override`.
pub fn best_lan_ipv4(bind_override: Option<IpAddr>) -> Ipv4Addr {
    select_best_lan_ipv4(&enumerate_system_interfaces(), bind_override)
}

/// Returns all ranked non-excluded IPv4 addresses on the current host in priority order.
pub fn ranked_ipv4s() -> Vec<Ipv4Addr> {
    system_interface_report()
        .ranked
        .into_iter()
        .map(|entry| entry.info.ipv4)
        .collect()
}

/// Returns the names of hard-excluded interfaces, excluding any NIC that also has a ranked address.
pub fn excluded_interface_names_from_report(report: &InterfaceReport) -> Vec<String> {
    let mut names = Vec::new();
    for entry in &report.excluded {
        let has_ranked_address = report
            .ranked
            .iter()
            .any(|ranked| ranked.info.name == entry.name);
        if !has_ranked_address && !names.iter().any(|name| name == &entry.name) {
            names.push(entry.name.clone());
        }
    }
    names
}

/// Returns the names of all hard-excluded interfaces on the current host.
pub fn excluded_interface_names() -> Vec<String> {
    excluded_interface_names_from_report(&system_interface_report())
}

/// Returns the mDNS publication inputs for an optional explicit bind address.
pub fn mdns_filter_inputs(bind_override: Option<IpAddr>) -> (Vec<Ipv4Addr>, Vec<String>) {
    mdns_filter_inputs_from(&enumerate_system_interfaces(), bind_override)
}

/// Computes mDNS publication inputs from an explicit interface snapshot.
pub fn mdns_filter_inputs_from(
    interfaces: &[InterfaceInfo],
    bind_override: Option<IpAddr>,
) -> (Vec<Ipv4Addr>, Vec<String>) {
    let report = rank_interfaces(interfaces);
    let mut ranked: Vec<Ipv4Addr> = report.ranked.iter().map(|entry| entry.info.ipv4).collect();
    let mut excluded = excluded_interface_names_from_report(&report);
    if let Some(IpAddr::V4(ip)) = bind_override
        && !ip.is_unspecified()
    {
        ranked = if ip.is_loopback() {
            Vec::new()
        } else {
            vec![ip]
        };
        let bound_names: Vec<&str> = interfaces
            .iter()
            .filter(|info| info.ipv4 == ip)
            .map(|info| info.name.as_str())
            .collect();
        excluded.retain(|name| !bound_names.contains(&name.as_str()));
    }
    (ranked, excluded)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nic(name: &str, description: &str, ip: [u8; 4]) -> InterfaceInfo {
        InterfaceInfo {
            name: name.to_string(),
            description: description.to_string(),
            ipv4: Ipv4Addr::from(ip),
            is_up: true,
            is_loopback: false,
            is_tunnel: false,
        }
    }

    #[test]
    fn rfc1918_and_cgnat_boundaries() {
        assert!(is_rfc1918(Ipv4Addr::new(10, 0, 0, 1)));
        assert!(is_rfc1918(Ipv4Addr::new(10, 255, 255, 255)));
        assert!(!is_rfc1918(Ipv4Addr::new(172, 15, 255, 255)));
        assert!(is_rfc1918(Ipv4Addr::new(172, 16, 0, 1)));
        assert!(is_rfc1918(Ipv4Addr::new(172, 31, 255, 254)));
        assert!(!is_rfc1918(Ipv4Addr::new(172, 32, 0, 1)));
        assert!(is_rfc1918(Ipv4Addr::new(192, 168, 0, 1)));
        assert!(!is_rfc1918(Ipv4Addr::new(192, 167, 1, 1)));
        assert!(!is_rfc1918(Ipv4Addr::new(8, 8, 8, 8)));

        assert!(!is_cgnat(Ipv4Addr::new(100, 63, 255, 255)));
        assert!(is_cgnat(Ipv4Addr::new(100, 64, 0, 1)));
        assert!(is_cgnat(Ipv4Addr::new(100, 127, 255, 254)));
        assert!(!is_cgnat(Ipv4Addr::new(100, 128, 0, 1)));
    }

    #[test]
    fn tier1_usb_rndis_beats_wifi_and_ethernet() {
        let interfaces = vec![
            nic("wlan0", "Intel Wi-Fi 6 AX200", [192, 168, 1, 50]),
            nic("enp3s0", "Realtek PCIe GbE", [192, 168, 1, 20]),
            nic("usb0", "", [192, 168, 42, 10]),
            nic("enp0s20f0u2", "", [192, 168, 43, 10]),
            nic(
                "Ethernet 4",
                "Remote NDIS Compatible Device",
                [192, 168, 137, 1],
            ),
        ];

        let report = rank_interfaces(&interfaces);
        assert!(report.excluded.is_empty());
        assert_eq!(report.ranked.len(), 5);

        // First three must all be Tier 1 USB tethering, sorted deterministically by name ASC.
        for item in &report.ranked[0..3] {
            assert_eq!(item.tier, InterfaceTier::UsbTethering);
            assert_eq!(item.score, 1050);
        }
        assert_eq!(report.ranked[0].info.name, "Ethernet 4");
        assert_eq!(report.ranked[1].info.name, "enp0s20f0u2");
        assert_eq!(report.ranked[2].info.name, "usb0");

        // Wired Ethernet (500) must beat Wi-Fi (400).
        assert_eq!(report.ranked[3].tier, InterfaceTier::PrimaryLan);
        assert_eq!(report.ranked[3].score, 500);
        assert_eq!(report.ranked[3].info.name, "enp3s0");

        assert_eq!(report.ranked[4].tier, InterfaceTier::PrimaryLan);
        assert_eq!(report.ranked[4].score, 400);
        assert_eq!(report.ranked[4].info.name, "wlan0");

        assert_eq!(
            select_best_lan_ipv4(&interfaces, None),
            Ipv4Addr::new(192, 168, 137, 1)
        );
    }

    #[test]
    fn hard_exclusions_reject_virtual_vpn_link_local_down_and_loopback() {
        let mut down_nic = nic("eth1", "Ethernet", [192, 168, 1, 99]);
        down_nic.is_up = false;

        let mut loopback_flag = nic("custom0", "", [10, 0, 0, 2]);
        loopback_flag.is_loopback = true;

        let mut tunnel_flag = nic("corp0", "", [10, 8, 0, 2]);
        tunnel_flag.is_tunnel = true;

        let interfaces = vec![
            nic(
                "vEthernet (WSL)",
                "Hyper-V Virtual Ethernet Adapter",
                [172, 24, 160, 1],
            ),
            nic(
                "vEthernet (Default Switch)",
                "Hyper-V Virtual Ethernet Adapter",
                [172, 29, 32, 1],
            ),
            nic("docker0", "", [172, 17, 0, 1]),
            nic("br-deadbeef1234", "", [172, 18, 0, 1]),
            nic("veth1234abc", "", [172, 18, 0, 2]),
            nic("tailscale0", "", [100, 100, 10, 5]),
            nic("wg0", "", [10, 66, 66, 2]),
            nic("virbr0", "", [192, 168, 122, 1]),
            nic(
                "Ethernet 2",
                "Hyper-V Virtual Switch Extension Adapter",
                [192, 168, 99, 1],
            ),
            nic(
                "Ethernet 3",
                "VirtualBox Host-Only Ethernet Adapter",
                [192, 168, 56, 1],
            ),
            nic("eth0", "Link local fallback", [169, 254, 1, 2]),
            nic("eth9", "CGNAT interface", [100, 64, 0, 5]),
            nic("lo", "", [127, 0, 0, 1]),
            nic("eth_unspec", "", [0, 0, 0, 0]),
            nic("podman0", "", [10, 88, 0, 1]),
            nic("cni0", "", [10, 244, 0, 1]),
            nic("utun3", "", [10, 99, 0, 1]),
            nic("Ethernet 5", "NordLynx Tunnel", [10, 5, 0, 2]),
            down_nic,
            loopback_flag,
            tunnel_flag,
        ];

        let report = rank_interfaces(&interfaces);
        assert!(
            report.ranked.is_empty(),
            "expected all adapters excluded, got {:?}",
            report.ranked
        );
        assert_eq!(report.excluded.len(), interfaces.len());
        assert_eq!(select_best_lan_ipv4(&interfaces, None), Ipv4Addr::LOCALHOST);
    }

    #[test]
    fn windows_local_area_connection_is_not_falsely_excluded_as_loopback() {
        let interfaces = vec![
            nic(
                "Local Area Connection",
                "Remote NDIS Compatible Device",
                [192, 168, 137, 5],
            ),
            nic(
                "Local Area Connection 2",
                "Realtek PCIe GbE Family Controller",
                [192, 168, 1, 15],
            ),
        ];

        let report = rank_interfaces(&interfaces);
        assert!(report.excluded.is_empty());
        assert_eq!(report.ranked.len(), 2);
        assert_eq!(report.ranked[0].tier, InterfaceTier::UsbTethering);
        assert_eq!(report.ranked[0].info.name, "Local Area Connection");
        assert_eq!(report.ranked[1].tier, InterfaceTier::PrimaryLan);
        assert_eq!(report.ranked[1].score, 500);
    }

    #[test]
    fn explicit_bind_override_bypasses_exclusion() {
        let interfaces = vec![
            nic("tailscale0", "", [100, 64, 0, 5]),
            nic("docker0", "", [172, 17, 0, 1]),
        ];

        // Excluded overlay IP must still be honored when explicitly passed via --bind.
        let chosen =
            select_best_lan_ipv4(&interfaces, Some(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 5))));
        assert_eq!(chosen, Ipv4Addr::new(100, 64, 0, 5));

        // Arbitrary bind IP not even present in system interface list is also honored.
        let arbitrary =
            select_best_lan_ipv4(&interfaces, Some(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 1))));
        assert_eq!(arbitrary, Ipv4Addr::LOCALHOST);

        // Unspecified 0.0.0.0 override falls back to normal ranking.
        let lan = vec![nic("eth0", "", [192, 168, 50, 10])];
        let from_unspec = select_best_lan_ipv4(&lan, Some(IpAddr::V4(Ipv4Addr::UNSPECIFIED)));
        assert_eq!(from_unspec, Ipv4Addr::new(192, 168, 50, 10));
    }

    #[test]
    fn offline_isolated_lan_resolves_without_internet() {
        let interfaces = vec![
            nic("lo", "", [127, 0, 0, 1]),
            nic("docker0", "", [172, 17, 0, 1]),
            nic("eth0", "Offline LAN", [192, 168, 50, 10]),
        ];

        let selected = select_best_lan_ipv4(&interfaces, None);
        assert_eq!(selected, Ipv4Addr::new(192, 168, 50, 10));
        assert_ne!(selected, Ipv4Addr::LOCALHOST);
    }

    #[test]
    fn enx_requires_usb_description_and_scores_fallback_public_lowest() {
        let interfaces = vec![
            nic("eth0", "WAN", [203, 0, 113, 10]),
            nic("enx00e04c360001", "PCIe Adapter", [192, 168, 2, 10]),
            nic("enx00e04c360002", "USB 10/100/1000 LAN", [192, 168, 3, 10]),
            nic("custom_lan", "Custom", [10, 0, 0, 5]),
        ];

        let report = rank_interfaces(&interfaces);
        assert_eq!(report.ranked.len(), 4);
        assert_eq!(report.ranked[0].info.name, "enx00e04c360002");
        assert_eq!(report.ranked[0].tier, InterfaceTier::UsbTethering);
        assert_eq!(report.ranked[1].info.name, "enx00e04c360001");
        assert_eq!(report.ranked[1].score, 500);
        assert_eq!(report.ranked[2].info.name, "custom_lan");
        assert_eq!(report.ranked[2].score, 300);
        assert_eq!(report.ranked[3].info.name, "eth0");
        assert_eq!(report.ranked[3].score, 100);
    }

    #[test]
    fn multi_address_interface_with_ranked_ip_is_not_disabled_for_link_local_secondary() {
        let interfaces = vec![
            nic("enp3s0", "Realtek PCIe GbE", [192, 168, 1, 20]),
            nic("enp3s0", "Realtek PCIe GbE", [169, 254, 10, 2]),
            nic("docker0", "", [172, 17, 0, 1]),
        ];

        let report = rank_interfaces(&interfaces);
        assert_eq!(report.ranked.len(), 1);
        assert_eq!(report.ranked[0].info.name, "enp3s0");
        assert_eq!(report.excluded.len(), 2);
        assert_eq!(
            excluded_interface_names_from_report(&report),
            vec!["docker0"],
            "ranked enp3s0 must stay enabled despite its link-local secondary address"
        );
    }

    #[test]
    fn mdns_filter_inputs_follow_bind_override_and_keep_bound_excluded_nic_enabled() {
        let interfaces = vec![
            nic("tailscale0", "", [100, 64, 0, 5]),
            nic("eth0", "", [192, 168, 1, 20]),
        ];

        let (ranked, excluded) = mdns_filter_inputs_from(&interfaces, None);
        assert_eq!(ranked, vec![Ipv4Addr::new(192, 168, 1, 20)]);
        assert_eq!(excluded, vec!["tailscale0"]);

        let (ranked, excluded) =
            mdns_filter_inputs_from(&interfaces, Some(IpAddr::V4(Ipv4Addr::new(100, 64, 0, 5))));
        assert_eq!(ranked, vec![Ipv4Addr::new(100, 64, 0, 5)]);
        assert!(
            !excluded.iter().any(|name| name == "tailscale0"),
            "explicitly bound interface must not be disabled by name"
        );
    }

    #[test]
    fn system_enumeration_smoke_test() {
        let ifaces = enumerate_system_interfaces();
        let report = rank_interfaces(&ifaces);
        for excluded in &report.excluded {
            assert!(!excluded.reason.is_empty());
        }
        // Ranked list must already satisfy deterministic ordering.
        let mut expected = report.ranked.clone();
        expected.sort_by(|a, b| {
            a.tier
                .cmp(&b.tier)
                .then_with(|| b.score.cmp(&a.score))
                .then_with(|| a.info.name.cmp(&b.info.name))
                .then_with(|| a.info.ipv4.cmp(&b.info.ipv4))
        });
        assert_eq!(report.ranked, expected);
    }
}
