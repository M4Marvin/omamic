use crate::network_ranker::{InterfaceReport, InterfaceTier, system_interface_report};
use omamic_core::protocol::PORT;
use socket2::{Domain, Protocol, SockAddr, Socket, Type};
use std::fmt::Write as _;
use std::io::{self, ErrorKind, IsTerminal};
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::process::ExitCode;
use std::time::{Duration, Instant};

const MDNS_MULTICAST_IP: Ipv4Addr = Ipv4Addr::new(224, 0, 0, 251);
const MDNS_PORT: u16 = 5353;
const MDNS_PROBE_TIMEOUT: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Check {
    pub label: &'static str,
    pub verdict: Verdict,
    pub detail: String,
    pub fix: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct SoakReport {
    pub backend: &'static str,
    pub duration_ms: u64,
    pub callbacks: u64,
    pub stalls: u64,
    pub avg_quantum_frames: u32,
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct DoctorReport {
    pub version: &'static str,
    pub platform: &'static str,
    pub ok: bool,
    pub pass_count: usize,
    pub warn_count: usize,
    pub fail_count: usize,
    pub checks: Vec<Check>,
    pub soak: Option<SoakReport>,
}

impl DoctorReport {
    pub fn new(platform: &'static str, checks: Vec<Check>, soak: Option<SoakReport>) -> Self {
        let mut pass_count = 0usize;
        let mut warn_count = 0usize;
        let mut fail_count = 0usize;
        for check in &checks {
            match check.verdict {
                Verdict::Pass => pass_count += 1,
                Verdict::Warn => warn_count += 1,
                Verdict::Fail => fail_count += 1,
            }
        }
        Self {
            version: env!("CARGO_PKG_VERSION"),
            platform,
            ok: fail_count == 0,
            pass_count,
            warn_count,
            fail_count,
            checks,
            soak,
        }
    }

    pub fn format_human(&self, color: bool) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "omamic doctor (v{} \u{00b7} {})",
            self.version, self.platform
        );
        for check in &self.checks {
            let tag = match (check.verdict, color) {
                (Verdict::Pass, true) => "\x1b[38;2;114;196;140m[PASS]\x1b[0m",
                (Verdict::Warn, true) => "\x1b[33m[WARN]\x1b[0m",
                (Verdict::Fail, true) => "\x1b[31m[FAIL]\x1b[0m",
                (Verdict::Pass, false) => "[PASS]",
                (Verdict::Warn, false) => "[WARN]",
                (Verdict::Fail, false) => "[FAIL]",
            };
            let _ = writeln!(out, "{tag} {}: {}", check.label, check.detail);
            if let Some(fix) = &check.fix {
                let _ = writeln!(out, "       Fix: {fix}");
            }
        }
        let status_note = if self.ok {
            " \u{2014} everything checks out"
        } else {
            ""
        };
        let _ = writeln!(
            out,
            "summary: {} passed, {} warned, {} failed{status_note}",
            self.pass_count, self.warn_count, self.fail_count
        );
        out
    }

    pub fn emit(&self, json: bool) -> ExitCode {
        if json {
            match serde_json::to_string_pretty(self) {
                Ok(rendered) => println!("{rendered}"),
                Err(error) => eprintln!("failed to serialize doctor report: {error}"),
            }
        } else {
            let use_color = std::io::stdout().is_terminal()
                && std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty());
            print!("{}", self.format_human(use_color));
        }
        if self.fail_count > 0 {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        }
    }
}

impl Check {
    pub fn pass(label: &'static str, detail: impl Into<String>) -> Self {
        Self {
            label,
            verdict: Verdict::Pass,
            detail: detail.into(),
            fix: None,
        }
    }

    pub fn warn(label: &'static str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            label,
            verdict: Verdict::Warn,
            detail: detail.into(),
            fix: Some(fix.into()),
        }
    }

    pub fn fail(label: &'static str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
        Self {
            label,
            verdict: Verdict::Fail,
            detail: detail.into(),
            fix: Some(fix.into()),
        }
    }

    #[cfg(test)]
    pub fn failed(&self) -> bool {
        matches!(self.verdict, Verdict::Fail)
    }

    pub fn models() -> Self {
        #[derive(serde::Deserialize)]
        struct ModelSpec {
            label: String,
            file: String,
            sha256: String,
        }
        let label = "noise suppression models";
        let fix = "reinstall omamic from the release page; it bundles the verified models";
        let manifest: std::collections::BTreeMap<String, ModelSpec> =
            serde_json::from_str(include_str!("../../../../packaging/models.json"))
                .expect("packaging/models.json is valid");
        let (mut present, mut missing, mut corrupt) = (Vec::new(), Vec::new(), Vec::new());
        for spec in manifest.values() {
            match crate::audio::voice::model_file(&spec.file) {
                Some(path) => {
                    let verified = std::fs::read(&path)
                        .map(|bytes| sha256_hex(&bytes) == spec.sha256)
                        .unwrap_or(false);
                    if verified {
                        present.push(spec.label.clone());
                    } else {
                        corrupt.push(spec.label.clone());
                    }
                }
                None => missing.push(spec.label.clone()),
            }
        }
        if !corrupt.is_empty() {
            Check::fail(
                label,
                format!(
                    "{} model failed its checksum (corrupt or outdated)",
                    corrupt.join(", ")
                ),
                fix,
            )
        } else if !missing.is_empty() {
            Check::warn(
                label,
                format!(
                    "{} model is not installed; only RNNoise is available",
                    missing.join(", ")
                ),
                fix,
            )
        } else {
            Check::pass(
                label,
                format!("{} installed and verified", present.join(", ")),
            )
        }
    }

    #[cfg(test)]
    pub fn print(&self) {
        let tag = match self.verdict {
            Verdict::Pass => "[OK]",
            Verdict::Warn => "[WARN]",
            Verdict::Fail => "[FAIL]",
        };
        println!("{tag:<6} {}: {}", self.label, self.detail);
        if let Some(fix) = &self.fix {
            println!("       Fix: {fix}");
        }
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn check_network_nics() -> Check {
    evaluate_network_nics(&system_interface_report())
}

pub fn evaluate_network_nics(report: &InterfaceReport) -> Check {
    let label = "network interfaces";
    if !report.ranked.is_empty() {
        let formatted: Vec<String> = report
            .ranked
            .iter()
            .map(|entry| {
                let tier = match entry.tier {
                    InterfaceTier::UsbTethering => "USB",
                    InterfaceTier::PrimaryLan => "LAN",
                };
                format!("{} ({}, {tier})", entry.info.name, entry.info.ipv4)
            })
            .collect();
        return Check::pass(label, formatted.join(", "));
    }

    let virtual_or_vpn: Vec<String> = report
        .excluded
        .iter()
        .filter(|entry| {
            entry.reason.contains("virtual")
                || entry.reason.contains("VPN")
                || entry.reason.contains("tunnel")
                || entry.reason.contains("CGNAT")
        })
        .map(|entry| format!("{} ({})", entry.name, entry.ipv4))
        .collect();

    if !virtual_or_vpn.is_empty() {
        return Check::warn(
            label,
            format!(
                "only virtual/VPN interfaces are active ({}); no physical LAN or USB tethering IPv4 found",
                virtual_or_vpn.join(", ")
            ),
            "connect to the same Wi-Fi/Ethernet as your phone or enable USB tethering (or pass --bind <IP> for VPN)",
        );
    }

    Check::fail(
        label,
        "no usable LAN or USB IPv4 interface found",
        "connect to Wi-Fi, Ethernet, or USB tethering and re-run `omamic doctor`",
    )
}

pub fn check_udp_port_and_mdns(daemon_running: bool) -> Vec<Check> {
    let bind_result = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, PORT)).map(drop);
    let port_check = classify_udp_port_bind(bind_result, daemon_running);
    let mdns_check = run_mdns_multicast_selftest();
    vec![port_check, mdns_check]
}

fn classify_udp_port_bind(result: io::Result<()>, daemon_running: bool) -> Check {
    let label = "UDP port 47165";
    match result {
        Ok(()) => Check::pass(label, format!("UDP {PORT} is available to bind")),
        Err(error) if error.kind() == ErrorKind::AddrInUse && daemon_running => {
            Check::pass(label, format!("UDP {PORT} bound by active omamic daemon"))
        }
        Err(error) if error.kind() == ErrorKind::AddrInUse => Check::fail(
            label,
            format!("UDP {PORT} is already in use by another process"),
            format!("stop the conflicting process using UDP {PORT} or pass `--bind <IP>`"),
        ),
        Err(error) => Check::fail(
            label,
            format!("failed to bind UDP {PORT}: {error}"),
            "check local socket permissions or firewall settings",
        ),
    }
}

fn build_mdns_probe_packet(tx_id: u16) -> Vec<u8> {
    let [id_hi, id_lo] = tx_id.to_be_bytes();
    let mut pkt = Vec::with_capacity(38);
    // Standard DNS query header: ID, Flags=0, QDCOUNT=1, AN/NS/AR=0.
    pkt.extend_from_slice(&[id_hi, id_lo, 0x00, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0]);
    // QNAME: _omamic._udp.local.
    for segment in [
        b"_omamic".as_slice(),
        b"_udp".as_slice(),
        b"local".as_slice(),
    ] {
        pkt.push(segment.len() as u8);
        pkt.extend_from_slice(segment);
    }
    pkt.push(0);
    // QTYPE = PTR (12), QCLASS = IN (1).
    pkt.extend_from_slice(&[0x00, 0x0c, 0x00, 0x01]);
    pkt
}

fn run_mdns_multicast_selftest() -> Check {
    let label = "mDNS multicast";
    let guidance =
        "pair by IP in the omamic app if multicast mDNS is blocked or restricted on this network";

    let socket = match Socket::new(Domain::IPV4, Type::DGRAM, Some(Protocol::UDP)) {
        Ok(sock) => sock,
        Err(error) => {
            return Check::warn(
                label,
                format!("could not open mDNS probe socket ({error})"),
                guidance,
            );
        }
    };

    if let Err(error) = socket.set_reuse_address(true) {
        return Check::warn(
            label,
            format!("could not configure SO_REUSEADDR on mDNS probe socket ({error})"),
            guidance,
        );
    }
    #[cfg(unix)]
    {
        let _ = socket.set_reuse_port(true);
    }

    let bind_5353 = SockAddr::from(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, MDNS_PORT));
    let bound_5353 = match socket.bind(&bind_5353) {
        Ok(()) => true,
        Err(error) if error.kind() == ErrorKind::AddrInUse => {
            let ephemeral = SockAddr::from(SocketAddrV4::new(Ipv4Addr::UNSPECIFIED, 0));
            if let Err(bind_err) = socket.bind(&ephemeral) {
                return Check::warn(
                    label,
                    format!("UDP 5353 in use and fallback probe bind failed ({bind_err})"),
                    guidance,
                );
            }
            false
        }
        Err(error) => {
            return Check::warn(
                label,
                format!("failed to bind UDP {MDNS_PORT} for mDNS self-test ({error})"),
                guidance,
            );
        }
    };

    if let Err(error) = socket.set_multicast_loop_v4(true) {
        return Check::warn(
            label,
            format!("could not enable IPv4 multicast loopback ({error})"),
            guidance,
        );
    }
    let _ = socket.set_multicast_ttl_v4(1);

    if let Err(error) = socket.join_multicast_v4(&MDNS_MULTICAST_IP, &Ipv4Addr::UNSPECIFIED) {
        return Check::warn(
            label,
            format!("multicast join {MDNS_MULTICAST_IP}:{MDNS_PORT} failed ({error})"),
            guidance,
        );
    }

    let udp: UdpSocket = socket.into();
    let tx_id = (std::process::id() as u16) ^ 0x4f4d;
    let probe = build_mdns_probe_packet(tx_id);
    let target = SocketAddr::V4(SocketAddrV4::new(MDNS_MULTICAST_IP, MDNS_PORT));

    if let Err(error) = udp.send_to(&probe, target) {
        return Check::warn(
            label,
            format!("mDNS multicast probe send failed ({error})"),
            guidance,
        );
    }

    if !bound_5353 {
        return Check::pass(
            label,
            "UDP 5353 held by system mDNS; multicast group 224.0.0.251 join and send succeeded",
        );
    }

    let deadline = Instant::now() + MDNS_PROBE_TIMEOUT;
    let mut buf = [0u8; 256];
    let mut received_probe = false;
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        if remaining.is_zero() {
            break;
        }
        let _ = udp.set_read_timeout(Some(remaining));
        match udp.recv_from(&mut buf) {
            Ok((len, _)) if buf[..len] == probe => {
                received_probe = true;
                break;
            }
            Ok(_) => continue,
            Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => {
                break;
            }
            Err(_) => break,
        }
    }

    if received_probe {
        Check::pass(
            label,
            "mDNS multicast loopback (224.0.0.251:5353) probe sent and received",
        )
    } else {
        Check::warn(
            label,
            "mDNS multicast probe timed out; no loopback reply on 224.0.0.251:5353",
            guidance,
        )
    }
}

#[cfg(any(windows, test))]
pub fn evaluate_ducking_preference(value: Option<u32>) -> Check {
    let label = "communications ducking";
    let fix = "run `omamic doctor --fix` or set Sound -> Communications -> \"Do nothing\"";
    match value {
        Some(3) => Check::pass(
            label,
            "Windows communications ducking is set to \"Do nothing\"",
        ),
        Some(other) => Check::warn(
            label,
            format!(
                "Windows communications ducking is set to {other}; Windows slashes volume 50-80% during calls"
            ),
            fix,
        ),
        None => Check::warn(
            label,
            "Windows communications ducking preference is unset; Windows may slash volume 50-80% during calls",
            fix,
        ),
    }
}

#[cfg(any(windows, test))]
pub fn evaluate_mic_privacy_full(
    hkcu_main: Option<&str>,
    hkcu_nonpackaged: Option<&str>,
    hklm_main: Option<&str>,
    hklm_nonpackaged: Option<&str>,
) -> Check {
    let label = "microphone privacy";
    let denied = |value: Option<&str>| value.is_some_and(|v| v.trim().eq_ignore_ascii_case("Deny"));
    if denied(hkcu_main)
        || denied(hkcu_nonpackaged)
        || denied(hklm_main)
        || denied(hklm_nonpackaged)
    {
        Check::fail(
            label,
            "Windows Microphone Privacy blocks desktop apps from accessing microphones",
            r#"Enable "Let desktop apps access your microphone" in Settings -> Privacy & security -> Microphone (run: start ms-settings:privacy-microphone)"#,
        )
    } else {
        Check::pass(
            label,
            "desktop apps are allowed to access microphones (HKCU & HKLM)",
        )
    }
}

#[cfg(any(windows, test))]
#[allow(clippy::too_many_arguments)]
pub fn evaluate_vbcable_health(
    driver_registered: bool,
    cable_input_present: bool,
    cable_input_enabled: bool,
    cable_output_present: bool,
    cable_output_enabled: bool,
    cable_output_muted: bool,
    cable_output_volume: Option<f32>,
    cable_input_is_default_playback: bool,
    sample_rate_hz: Option<u32>,
    cable_output_sample_rate_hz: Option<u32>,
) -> Vec<Check> {
    let mut checks = Vec::new();
    if !cable_input_present || !cable_output_present {
        if driver_registered {
            checks.push(Check::fail(
                "VB-CABLE driver",
                "Reboot required to finish activating VB-CABLE",
                "reboot Windows so the VB-CABLE audio endpoints finish registering",
            ));
        } else {
            checks.push(Check::fail(
                "VB-CABLE driver",
                "VB-CABLE virtual audio driver is not installed",
                "install VB-CABLE from https://vb-audio.com/Cable/ or re-run the omamic installer",
            ));
        }
        return checks;
    }

    checks.push(Check::pass(
        "VB-CABLE driver",
        "VB-CABLE active (CABLE Input & CABLE Output endpoints present)",
    ));

    if !cable_input_enabled {
        checks.push(Check::fail(
            "VB-CABLE input endpoint",
            "CABLE Input playback device is disabled",
            "enable CABLE Input in Windows Sound settings (run: mmsys.cpl)",
        ));
    }

    if cable_input_is_default_playback {
        checks.push(Check::warn(
            "VB-CABLE default playback",
            "CABLE Input is set as the Windows default playback device",
            "run `omamic doctor --fix` or restore your speakers/headphones as the default playback device",
        ));
    }

    if !cable_output_enabled {
        checks.push(Check::fail(
            "VB-CABLE output endpoint",
            "CABLE Output recording device is disabled",
            "enable CABLE Output in Windows Sound settings (run: mmsys.cpl)",
        ));
    } else if cable_output_muted {
        checks.push(Check::warn(
            "VB-CABLE output endpoint",
            "CABLE Output is muted; calling apps will hear silence",
            "unmute CABLE Output in Windows Sound settings (run: mmsys.cpl)",
        ));
    } else if let Some(volume) = cable_output_volume
        && volume < 0.5
    {
        checks.push(Check::warn(
            "VB-CABLE output endpoint",
            format!("CABLE Output volume is low ({:.0}%)", volume * 100.0),
            "raise CABLE Output level to 100% in Windows Sound settings (run: mmsys.cpl)",
        ));
    }

    if let Some(rate) = sample_rate_hz
        && rate != 48_000
    {
        checks.push(Check::warn(
            "VB-CABLE sample rate",
            format!(
                "CABLE Input is running at {rate} Hz instead of 48000 Hz (works via AUTOCONVERTPCM; 48 kHz recommended for lowest latency)"
            ),
            "set CABLE Input default format to 48000 Hz in Windows Sound settings (run: mmsys.cpl)",
        ));
    }
    if let Some(rate) = cable_output_sample_rate_hz
        && rate != 48_000
    {
        checks.push(Check::warn(
            "VB-CABLE capture rate",
            format!(
                "CABLE Output capture format is {rate} Hz instead of 48000 Hz"
            ),
            "set CABLE Output default format to 48000 Hz in Windows Sound settings (run: mmsys.cpl)",
        ));
    }

    checks
}

#[cfg(any(windows, test))]
pub fn evaluate_firewall_state(
    udp_47165_ok: bool,
    udp_5353_ok: bool,
    exe_path_matches: bool,
    profiles_covered: bool,
    active_profiles: &str,
    exe_path: &str,
) -> Check {
    let label = "firewall";
    if udp_47165_ok && udp_5353_ok && exe_path_matches && profiles_covered {
        return Check::pass(
            label,
            format!(
                "Windows Firewall rules allow UDP {PORT} and UDP 5353 for {exe_path} (active profiles: {active_profiles})"
            ),
        );
    }

    let mut missing = Vec::new();
    if !udp_47165_ok {
        missing.push(format!("UDP {PORT}"));
    }
    if !udp_5353_ok {
        missing.push("UDP 5353".to_owned());
    }
    if !missing.is_empty() {
        return Check::warn(
            label,
            format!(
                "Windows Firewall rule missing for {} ({exe_path}; active profiles: {active_profiles})",
                missing.join(" & ")
            ),
            format!(
                "run: netsh advfirewall firewall add rule name=\"omamic (UDP 47165)\" dir=in action=allow program=\"{exe_path}\" protocol=UDP localport=47165 profile=private,domain && netsh advfirewall firewall add rule name=\"omamic mDNS (UDP 5353)\" dir=in action=allow program=\"{exe_path}\" protocol=UDP localport=5353 profile=private,domain"
            ),
        );
    }

    if !exe_path_matches {
        return Check::warn(
            label,
            format!(
                "Windows Firewall rules do not match current executable ({exe_path}; active profiles: {active_profiles})"
            ),
            format!(
                "run: netsh advfirewall firewall set rule name=\"omamic (UDP 47165)\" new program=\"{exe_path}\""
            ),
        );
    }

    Check::warn(
        label,
        format!(
            "Windows Firewall rules do not cover active profile(s): {active_profiles} (rules must include the active Private/Domain/Public profile)"
        ),
        "run: powershell -NoProfile -Command \"Set-NetFirewallRule -DisplayName 'omamic*' -Profile Any\"".to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network_ranker::{ExcludedInterface, InterfaceInfo, RankedInterface};

    fn nic_entry(name: &str, ip: [u8; 4], tier: InterfaceTier, score: u32) -> RankedInterface {
        RankedInterface {
            info: InterfaceInfo {
                name: name.to_owned(),
                description: String::new(),
                ipv4: Ipv4Addr::from(ip),
                is_up: true,
                is_loopback: false,
                is_tunnel: false,
            },
            tier,
            score,
        }
    }

    #[test]
    fn report_json_and_human_formatting_include_expected_fields() {
        let checks = vec![
            Check::pass("audio server", "PipeWire + WirePlumber running"),
            Check::warn("firewall", "ufw rules unreadable", "sudo ufw status"),
            Check::fail("service", "not running", "systemctl --user start omamic"),
        ];
        let soak = SoakReport {
            backend: "PipeWire",
            duration_ms: 2001,
            callbacks: 94,
            stalls: 0,
            avg_quantum_frames: 1024,
        };
        let report = DoctorReport::new("linux", checks, Some(soak));
        assert!(!report.ok);
        assert_eq!(report.pass_count, 1);
        assert_eq!(report.warn_count, 1);
        assert_eq!(report.fail_count, 1);

        let json_str = serde_json::to_string_pretty(&report).unwrap();
        let value: serde_json::Value = serde_json::from_str(&json_str).unwrap();
        assert_eq!(value["platform"], "linux");
        assert_eq!(value["ok"], false);
        assert_eq!(value["pass_count"], 1);
        assert_eq!(value["warn_count"], 1);
        assert_eq!(value["fail_count"], 1);
        assert_eq!(value["checks"][0]["verdict"], "pass");
        assert_eq!(value["checks"][1]["verdict"], "warn");
        assert_eq!(value["checks"][2]["verdict"], "fail");
        assert_eq!(value["soak"]["callbacks"], 94);

        let plain = report.format_human(false);
        assert!(plain.contains("[PASS] audio server"));
        assert!(plain.contains("[WARN] firewall"));
        assert!(plain.contains("[FAIL] service"));
        assert!(plain.contains("Fix: sudo ufw status"));
        assert!(plain.contains("summary: 1 passed, 1 warned, 1 failed"));

        let colored = report.format_human(true);
        assert!(colored.contains("\x1b[38;2;114;196;140m[PASS]\x1b[0m"));
        assert!(colored.contains("\x1b[33m[WARN]\x1b[0m"));
        assert!(colored.contains("\x1b[31m[FAIL]\x1b[0m"));
    }

    #[test]
    fn check_helpers_failed_and_print_behave_consistently() {
        let ok = Check::pass("a", "ok");
        let bad = Check::fail("b", "bad", "fix it");
        assert!(!ok.failed());
        assert!(bad.failed());
        ok.print();
        bad.print();
    }

    #[test]
    fn network_nics_distinguishes_ranked_virtual_only_and_offline() {
        let ranked = InterfaceReport {
            ranked: vec![
                nic_entry(
                    "enp0s20f0u2",
                    [192, 168, 43, 10],
                    InterfaceTier::UsbTethering,
                    1050,
                ),
                nic_entry("wlan0", [192, 168, 1, 50], InterfaceTier::PrimaryLan, 400),
            ],
            excluded: vec![],
        };
        let pass = evaluate_network_nics(&ranked);
        assert_eq!(pass.verdict, Verdict::Pass);
        assert!(pass.detail.contains("192.168.43.10, USB"));
        assert!(pass.detail.contains("192.168.1.50, LAN"));

        let vpn_only = InterfaceReport {
            ranked: vec![],
            excluded: vec![
                ExcludedInterface {
                    name: "tailscale0".into(),
                    ipv4: Ipv4Addr::new(100, 100, 10, 5),
                    reason: "CGNAT/VPN overlay (100.64.0.0/10)".into(),
                },
                ExcludedInterface {
                    name: "docker0".into(),
                    ipv4: Ipv4Addr::new(172, 17, 0, 1),
                    reason: "virtual/container/VPN interface".into(),
                },
            ],
        };
        let warn = evaluate_network_nics(&vpn_only);
        assert_eq!(warn.verdict, Verdict::Warn);
        assert!(warn.detail.contains("tailscale0"));

        let empty = InterfaceReport {
            ranked: vec![],
            excluded: vec![ExcludedInterface {
                name: "lo".into(),
                ipv4: Ipv4Addr::LOCALHOST,
                reason: "loopback".into(),
            }],
        };
        let fail = evaluate_network_nics(&empty);
        assert_eq!(fail.verdict, Verdict::Fail);
    }

    #[test]
    fn udp_port_bind_classification_respects_daemon_state() {
        assert_eq!(classify_udp_port_bind(Ok(()), false).verdict, Verdict::Pass);
        let addr_in_use = Err(io::Error::new(ErrorKind::AddrInUse, "busy"));
        assert_eq!(
            classify_udp_port_bind(addr_in_use, true).verdict,
            Verdict::Pass
        );
        let addr_in_use_idle = Err(io::Error::new(ErrorKind::AddrInUse, "busy"));
        assert_eq!(
            classify_udp_port_bind(addr_in_use_idle, false).verdict,
            Verdict::Fail
        );
    }

    #[test]
    fn windows_ducking_evaluator_checks_do_nothing_value() {
        assert_eq!(evaluate_ducking_preference(Some(3)).verdict, Verdict::Pass);
        let warn_80 = evaluate_ducking_preference(Some(1));
        assert_eq!(warn_80.verdict, Verdict::Warn);
        assert!(warn_80.detail.contains("50-80%"));
        assert!(
            warn_80
                .fix
                .as_deref()
                .unwrap()
                .contains("omamic doctor --fix")
        );
        assert_eq!(evaluate_ducking_preference(None).verdict, Verdict::Warn);
    }

    #[test]
    fn windows_mic_privacy_full_checks_both_hkcu_and_hklm() {
        let ok =
            evaluate_mic_privacy_full(Some("Allow"), Some("Allow"), Some("Allow"), Some("Allow"));
        assert_eq!(ok.verdict, Verdict::Pass);

        let hklm_denied =
            evaluate_mic_privacy_full(Some("Allow"), Some("Allow"), Some("Deny"), Some("Allow"));
        assert_eq!(hklm_denied.verdict, Verdict::Fail);
        assert!(
            hklm_denied
                .fix
                .as_deref()
                .unwrap()
                .contains("Privacy & security -> Microphone")
        );

        let hklm_nonpkg_denied =
            evaluate_mic_privacy_full(None, None, Some("Allow"), Some(" deny "));
        assert_eq!(hklm_nonpkg_denied.verdict, Verdict::Fail);
    }

    #[test]
    fn windows_vbcable_health_covers_reboot_missing_default_muted_and_rate() {
        let reboot = evaluate_vbcable_health(
            true, false, true, false, false, false, None, false, None, None,
        );
        assert_eq!(reboot.len(), 1);
        assert_eq!(reboot[0].verdict, Verdict::Fail);
        assert!(reboot[0].detail.contains("Reboot required"));

        let missing = evaluate_vbcable_health(
            false, false, true, false, false, false, None, false, None, None,
        );
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].verdict, Verdict::Fail);
        assert!(missing[0].fix.as_deref().unwrap().contains("vb-audio.com"));

        let healthy = evaluate_vbcable_health(
            true,
            true,
            true,
            true,
            true,
            false,
            Some(1.0),
            false,
            Some(48_000),
            Some(48_000),
        );
        assert_eq!(healthy.len(), 1);
        assert_eq!(healthy[0].verdict, Verdict::Pass);

        let degraded = evaluate_vbcable_health(
            true,
            true,
            true,
            true,
            true,
            true,
            Some(0.2),
            true,
            Some(44_100),
            Some(96_000),
        );
        assert!(
            degraded
                .iter()
                .any(|c| { c.label == "VB-CABLE default playback" && c.verdict == Verdict::Warn })
        );
        assert!(
            degraded
                .iter()
                .any(|c| { c.label == "VB-CABLE output endpoint" && c.verdict == Verdict::Warn })
        );
        assert!(degraded.iter().any(|c| {
            c.label == "VB-CABLE sample rate"
                && c.verdict == Verdict::Warn
                && c.detail.contains("AUTOCONVERTPCM")
        }));

        let disabled = evaluate_vbcable_health(
            true,
            true,
            true,
            true,
            false,
            false,
            Some(1.0),
            false,
            Some(48_000),
            Some(48_000),
        );
        assert!(
            disabled
                .iter()
                .any(|c| { c.label == "VB-CABLE output endpoint" && c.verdict == Verdict::Fail })
        );
        let input_disabled = evaluate_vbcable_health(
            true,
            true,
            false,
            true,
            true,
            false,
            Some(1.0),
            false,
            Some(48_000),
            Some(48_000),
        );
        assert!(
            input_disabled
                .iter()
                .any(|c| c.label == "VB-CABLE input endpoint" && c.verdict == Verdict::Fail)
        );
    }

    #[test]
    fn windows_firewall_evaluator_checks_both_ports_and_exe_match() {
        let pass = evaluate_firewall_state(
            true,
            true,
            true,
            true,
            "Private",
            r"C:\Program Files\omamic\omamic.exe",
        );
        assert_eq!(pass.verdict, Verdict::Pass);

        let missing_mdns = evaluate_firewall_state(
            true,
            false,
            true,
            true,
            "Private",
            r"C:\Program Files\omamic\omamic.exe",
        );
        assert_eq!(missing_mdns.verdict, Verdict::Warn);
        assert!(missing_mdns.detail.contains("5353"));

        let stale_exe = evaluate_firewall_state(
            true,
            true,
            false,
            true,
            "Private",
            r"C:\Program Files\omamic\omamic.exe",
        );
        assert_eq!(stale_exe.verdict, Verdict::Warn);
        assert!(
            !stale_exe
                .fix
                .as_deref()
                .unwrap()
                .contains("omamic doctor --fix")
        );
        assert!(stale_exe.fix.as_deref().unwrap().contains("netsh"));

        let wrong_profile = evaluate_firewall_state(
            true,
            true,
            true,
            false,
            "Domain",
            r"C:\Program Files\omamic\omamic.exe",
        );
        assert_eq!(wrong_profile.verdict, Verdict::Warn);
        assert!(wrong_profile.detail.contains("Domain"));
        assert!(
            wrong_profile
                .fix
                .as_deref()
                .unwrap()
                .contains("Set-NetFirewallRule")
        );
    }
}
