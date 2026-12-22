//! mDNS (`_omamic._udp.local.`) advertisement with multi-homed interface filtering.
//!
//! # Transport Tiering Rationale
//!
//! - **Tier 1 — USB Tethering / RNDIS**: Primary wired, zero-config UDP QUIC transport
//!   (~1–2 ms jitter). Ranked first by [`crate::network_ranker`] so its IPv4 address is
//!   advertised ahead of Wi-Fi and Ethernet.
//! - **Why not raw `adb reverse`?** Raw `adb reverse` only forwards TCP, not UDP QUIC
//!   (port 47165), so it cannot carry the `omamic/3` media transport.
//! - **Virtual / VPN Exclusion**: Virtual and overlay adapters (`vEthernet`, `docker0`,
//!   `tailscale0`, `wg*`, etc.) are disabled on the mDNS daemon so stale or unreachable
//!   addresses never poison phone discovery.

use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};
use std::net::{IpAddr, Ipv4Addr};

pub struct Publisher(Option<ServiceDaemon>);

fn service_info(name: &str, id: &str, port: u16) -> omamic_core::transport::Result<ServiceInfo> {
    let host = format!(
        "{}.",
        omamic_core::protocol::mdns_host(id).ok_or("device id")?
    );
    let version = omamic_state::wire::VERSION.to_string();
    let info = ServiceInfo::new(
        "_omamic._udp.local.",
        name,
        &host,
        "",
        port,
        &[("v", version.as_str()), ("id", id)][..],
    )?
    .enable_addr_auto();
    Ok(info)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct InterfaceFilterPlan {
    disable_all_first: bool,
    enable_addrs: Vec<Ipv4Addr>,
    disable_names: Vec<String>,
}

fn build_filter_plan(
    ranked_ipv4s: &[Ipv4Addr],
    excluded_ifaces: &[String],
    bind_override: Option<IpAddr>,
) -> InterfaceFilterPlan {
    let mut enable_addrs = Vec::new();
    let disable_all_first = match bind_override {
        Some(IpAddr::V4(ip)) if !ip.is_unspecified() => {
            if !ip.is_loopback() {
                enable_addrs.push(ip);
            }
            true
        }
        Some(IpAddr::V6(ip)) if !ip.is_unspecified() => {
            let _ = ip;
            true
        }
        _ => {
            for ip in ranked_ipv4s {
                if !ip.is_unspecified() && !ip.is_loopback() && !enable_addrs.contains(ip) {
                    enable_addrs.push(*ip);
                }
            }
            !enable_addrs.is_empty()
        }
    };
    let mut disable_names = Vec::new();
    for name in excluded_ifaces {
        let trimmed = name.trim();
        if !trimmed.is_empty() && !disable_names.iter().any(|existing| existing == trimmed) {
            disable_names.push(trimmed.to_owned());
        }
    }
    InterfaceFilterPlan {
        disable_all_first,
        enable_addrs,
        disable_names,
    }
}

fn apply_filter_plan(
    daemon: &ServiceDaemon,
    plan: &InterfaceFilterPlan,
) -> omamic_core::transport::Result<()> {
    if plan.disable_all_first {
        daemon.disable_interface(IfKind::All)?;
        for ip in &plan.enable_addrs {
            daemon.enable_interface(IfKind::Addr(IpAddr::V4(*ip)))?;
        }
    } else {
        daemon.disable_interface(IfKind::LoopbackV4)?;
        daemon.disable_interface(IfKind::LoopbackV6)?;
    }
    for name in &plan.disable_names {
        daemon.disable_interface(IfKind::Name(name.clone()))?;
    }
    Ok(())
}

impl Publisher {
    /// Starts an mDNS publisher restricted to `ranked_ipv4s` with `excluded_ifaces` disabled.
    pub fn try_new_with_interfaces(
        name: &str,
        id: &str,
        port: u16,
        ranked_ipv4s: &[Ipv4Addr],
        excluded_ifaces: &[String],
    ) -> omamic_core::transport::Result<Self> {
        Self::try_new_with_bind(name, id, port, ranked_ipv4s, excluded_ifaces, None)
    }

    pub fn try_new_with_bind(
        name: &str,
        id: &str,
        port: u16,
        ranked_ipv4s: &[Ipv4Addr],
        excluded_ifaces: &[String],
        bind_override: Option<IpAddr>,
    ) -> omamic_core::transport::Result<Self> {
        if std::env::var_os("OMAMIC_DISABLE_DISCOVERY").is_some() {
            return Ok(Self(None));
        }
        if bind_override.is_some_and(|ip| ip.is_loopback()) {
            return Ok(Self(None));
        }
        let info = service_info(name, id, port)?;
        let daemon = ServiceDaemon::new()?;
        let plan = build_filter_plan(ranked_ipv4s, excluded_ifaces, bind_override);
        if let Err(error) = apply_filter_plan(&daemon, &plan) {
            let _ = daemon.shutdown();
            return Err(error);
        }
        if let Err(error) = daemon.register(info) {
            let _ = daemon.shutdown();
            return Err(error.into());
        }
        Ok(Self(Some(daemon)))
    }

    /// Async wrapper around [`Self::try_new_with_interfaces`].
    pub async fn start_with_interfaces(
        name: &str,
        id: &str,
        port: u16,
        ranked_ipv4s: Vec<Ipv4Addr>,
        excluded_ifaces: Vec<String>,
    ) -> omamic_core::transport::Result<Self> {
        let name = name.to_owned();
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || {
            Self::try_new_with_interfaces(&name, &id, port, &ranked_ipv4s, &excluded_ifaces)
        })
        .await?
    }

    pub async fn start_with_bind(
        name: &str,
        id: &str,
        port: u16,
        bind_override: Option<IpAddr>,
    ) -> omamic_core::transport::Result<Self> {
        if bind_override.is_some_and(|ip| ip.is_loopback()) {
            return Ok(Self(None));
        }
        let (ranked_ipv4s, excluded_ifaces) =
            crate::network_ranker::mdns_filter_inputs(bind_override);
        let name = name.to_owned();
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || {
            Self::try_new_with_bind(
                &name,
                &id,
                port,
                &ranked_ipv4s,
                &excluded_ifaces,
                bind_override,
            )
        })
        .await?
    }

    pub async fn start(name: &str, id: &str, port: u16) -> omamic_core::transport::Result<Self> {
        Self::start_with_bind(name, id, port, None).await
    }
}
impl Drop for Publisher {
    fn drop(&mut self) {
        if let Some(daemon) = &self.0 {
            let _ = daemon.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advertised_txt_version_is_v3() {
        let id = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let info = service_info("Studio", id, 47165).expect("service info");
        assert_eq!(info.get_property_val_str("v"), Some("3"));
    }

    #[test]
    fn filter_plan_enables_ranked_non_loopback_and_disables_virtual_ifaces() {
        let ranked = vec![
            Ipv4Addr::new(192, 168, 42, 10),
            Ipv4Addr::new(192, 168, 1, 20),
            Ipv4Addr::new(192, 168, 42, 10),
            Ipv4Addr::LOCALHOST,
            Ipv4Addr::UNSPECIFIED,
        ];
        let excluded = vec![
            "vEthernet (WSL)".to_owned(),
            "docker0".to_owned(),
            "tailscale0".to_owned(),
            "wg0".to_owned(),
            "docker0".to_owned(),
            "   ".to_owned(),
        ];

        let plan = build_filter_plan(&ranked, &excluded, None);
        assert!(plan.disable_all_first);
        assert_eq!(
            plan.enable_addrs,
            vec![
                Ipv4Addr::new(192, 168, 42, 10),
                Ipv4Addr::new(192, 168, 1, 20),
            ]
        );
        assert_eq!(
            plan.disable_names,
            vec!["vEthernet (WSL)", "docker0", "tailscale0", "wg0"]
        );
    }

    #[test]
    fn filter_plan_without_ranked_ips_still_disables_excluded_ifaces() {
        let excluded = vec!["tailscale0".to_owned(), "docker0".to_owned()];
        let plan = build_filter_plan(&[], &excluded, None);
        assert!(!plan.disable_all_first);
        assert!(plan.enable_addrs.is_empty());
        assert_eq!(plan.disable_names, vec!["tailscale0", "docker0"]);
    }

    #[test]
    fn filter_plan_honors_specific_non_loopback_bind_only() {
        let ranked = vec![
            Ipv4Addr::new(192, 168, 42, 10),
            Ipv4Addr::new(192, 168, 1, 20),
        ];
        let plan = build_filter_plan(
            &ranked,
            &["docker0".to_owned()],
            Some(IpAddr::V4(Ipv4Addr::new(10, 0, 0, 7))),
        );
        assert!(plan.disable_all_first);
        assert_eq!(plan.enable_addrs, vec![Ipv4Addr::new(10, 0, 0, 7)]);
        assert_eq!(plan.disable_names, vec!["docker0"]);
    }

    #[test]
    fn filter_plan_disables_publication_for_loopback_bind() {
        let ranked = vec![Ipv4Addr::new(192, 168, 42, 10)];
        let plan = build_filter_plan(&ranked, &[], Some(IpAddr::V4(Ipv4Addr::LOCALHOST)));
        assert!(plan.disable_all_first);
        assert!(plan.enable_addrs.is_empty());
        assert!(
            Publisher::try_new_with_bind(
                "Studio",
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
                47165,
                &ranked,
                &[],
                Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
            )
            .expect("loopback bind skips publisher")
            .0
            .is_none(),
            "loopback bind must not start an mDNS daemon"
        );
    }

    #[test]
    fn apply_filter_plan_accepts_ranked_and_excluded_interfaces() {
        let daemon = ServiceDaemon::new().expect("service daemon");
        let plan = build_filter_plan(
            &[Ipv4Addr::new(192, 168, 1, 10)],
            &["docker0".to_owned(), "tailscale0".to_owned()],
            None,
        );
        let result = apply_filter_plan(&daemon, &plan);
        let _ = daemon.shutdown();
        assert!(result.is_ok(), "apply_filter_plan failed: {result:?}");
    }
}
