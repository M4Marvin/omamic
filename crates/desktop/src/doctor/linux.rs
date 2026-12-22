use super::DoctorOptions;
use super::common::{
    Check, DoctorReport, SoakReport, Verdict, check_network_nics, check_udp_port_and_mdns,
};
use crate::devices::{DaemonInfoResponse, daemon_running, query_daemon_info};
use omamic_core::pcm;
use omamic_core::protocol::PORT;
use pipewire as pw;
use pw::properties::properties;
use pw::spa;
use spa::param::audio::{AudioFormat, AudioInfoRaw};
use std::cell::{Cell, RefCell};
use std::os::unix::fs::{FileTypeExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Output};
use std::rc::Rc;
use std::time::{Duration, Instant};

const MDNS_PORT: u16 = 5353;
const SOAK_DURATION: Duration = Duration::from_millis(2000);
const SOAK_STALL_THRESHOLD: Duration = Duration::from_millis(150);
const SOAK_CHANNELS: usize = 2;
const SOAK_FRAME_BYTES: usize = SOAK_CHANNELS * size_of::<f32>();

fn rank(check: &Check) -> u8 {
    match check.verdict {
        Verdict::Pass => 0,
        Verdict::Warn => 1,
        Verdict::Fail => 2,
    }
}

pub(super) fn run(opts: DoctorOptions) -> Result<ExitCode, Box<dyn std::error::Error>> {
    if opts.fix {
        eprintln!("--fix has no automated Linux actions yet; follow the Fix: commands above");
    }

    let is_daemon_running = daemon_running();
    let service_active = user_unit_active("omamic.service");
    let daemon_info = if is_daemon_running {
        query_daemon_info()
    } else {
        None
    };

    let pw_info = output("pw-cli", &["info", "0"]);
    let wpctl_status = output("wpctl", &["status"]);
    let pw_nodes_out = output("pw-cli", &["ls", "Node"]);
    let parsed_nodes = pw_nodes_out
        .as_ref()
        .filter(|out| out.status.success())
        .map(|out| parse_pw_nodes(&plain(out)));

    let mut checks = vec![
        check_audio_server(pw_info.as_ref(), wpctl_status.as_ref()),
        check_virtual_mic(
            is_daemon_running,
            daemon_info.as_ref(),
            parsed_nodes.as_deref(),
            wpctl_status.as_ref(),
        ),
        check_loopback_sinks(parsed_nodes.as_deref()),
        check_network_nics(),
    ];
    checks.extend(check_udp_port_and_mdns(omamic_udp_ownership_confirmed(
        is_daemon_running,
        service_active,
    )));
    checks.push(check_firewall());
    checks.push(check_service_and_socket(
        is_daemon_running,
        service_active,
        daemon_info.as_ref(),
    ));
    checks.push(Check::models());

    let soak = if opts.soak {
        let (soak_check, soak_report) = run_pipewire_soak();
        checks.push(soak_check);
        Some(soak_report)
    } else {
        None
    };

    let report = DoctorReport::new("linux", checks, soak);
    Ok(report.emit(opts.json))
}

fn output(program: &str, args: &[&str]) -> Option<Output> {
    Command::new(program).args(args).output().ok()
}

fn plain(out: &Output) -> String {
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn unit_active(unit: &str) -> bool {
    output("systemctl", &["is-active", unit]).is_some_and(|out| out.status.success())
}

fn user_unit_active(unit: &str) -> bool {
    output("systemctl", &["--user", "is-active", unit])
        .is_some_and(|out| out.status.success() && plain(&out) == "active")
}

fn user_unit_installed(unit: &str) -> bool {
    output("systemctl", &["--user", "is-enabled", unit])
        .is_some_and(|out| plain(&out) != "not-found")
}

fn pipewire_socket_exists() -> bool {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .is_some_and(|dir| dir.join("pipewire-0").exists())
}

fn parse_pw_core_version(info: &str) -> Option<String> {
    info.lines().find_map(|line| {
        let trimmed = line.trim();
        let rest = trimmed.strip_prefix("core.version = ")?;
        Some(rest.trim_matches('"').to_owned())
    })
}

fn check_audio_server(pw_info: Option<&Output>, wpctl_status: Option<&Output>) -> Check {
    let label = "audio server";
    let pw_cli_ok = pw_info.is_some_and(|out| out.status.success());
    let pw_sock_ok = pipewire_socket_exists();
    let wpctl_ok = wpctl_status.is_some_and(|out| out.status.success());
    let wp_service_ok = user_unit_active("wireplumber.service");

    if pw_cli_ok || (pw_sock_ok && (wpctl_ok || wp_service_ok)) {
        let version = pw_info
            .filter(|out| out.status.success())
            .and_then(|out| parse_pw_core_version(&plain(out)))
            .map(|ver| format!(" {ver}"))
            .unwrap_or_default();
        if wpctl_ok || wp_service_ok {
            return Check::pass(label, format!("PipeWire{version} + WirePlumber active"));
        }
        return Check::warn(
            label,
            format!("PipeWire{version} is running, but WirePlumber session manager is inactive"),
            "systemctl --user enable --now wireplumber.service",
        );
    }

    if pw_sock_ok {
        return Check::warn(
            label,
            "PipeWire socket exists, but neither WirePlumber nor pw-cli responded",
            "systemctl --user enable --now pipewire.service wireplumber.service",
        );
    }

    // Fallback for legacy PulseAudio-only hosts (or systems lacking pw-cli/wpctl).
    if let Some(info) = output("pactl", &["info"])
        && info.status.success()
    {
        let server = plain(&info)
            .lines()
            .find_map(|line| line.strip_prefix("Server Name: "))
            .unwrap_or("PulseAudio")
            .trim()
            .to_owned();
        if server.to_ascii_lowercase().contains("pipewire") {
            return Check::warn(
                label,
                format!(
                    "{server} detected via PulseAudio compat, but native PipeWire socket/tools are unavailable"
                ),
                "systemctl --user enable --now pipewire.socket wireplumber.service",
            );
        }
        return Check::warn(
            label,
            format!("legacy PulseAudio ({server}) running; PipeWire + WirePlumber is recommended"),
            "install and enable PipeWire + WirePlumber (`pipewire`, `wireplumber`, `pipewire-pulse`)",
        );
    }

    Check::fail(
        label,
        "no PipeWire or PulseAudio server is running",
        "systemctl --user enable --now pipewire pipewire-pulse wireplumber",
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PwNode {
    name: String,
    description: String,
    media_class: String,
    audio_rate: Option<String>,
}

fn unquote_pw_value(raw: &str) -> String {
    raw.trim().trim_matches('"').to_owned()
}

fn parse_pw_nodes(text: &str) -> Vec<PwNode> {
    let mut nodes = Vec::new();
    let mut current: Option<PwNode> = None;

    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("id ") && trimmed.contains("PipeWire:Interface:Node") {
            if let Some(node) = current.take() {
                nodes.push(node);
            }
            current = Some(PwNode {
                name: String::new(),
                description: String::new(),
                media_class: String::new(),
                audio_rate: None,
            });
            continue;
        }
        let Some(node) = current.as_mut() else {
            continue;
        };
        if let Some((key, val)) = trimmed.split_once('=') {
            let key = key.trim();
            let val = unquote_pw_value(val);
            match key {
                "node.name" => node.name = val,
                "node.description" => node.description = val,
                "media.class" => node.media_class = val,
                "audio.rate" => node.audio_rate = Some(val),
                _ => {}
            }
        }
    }

    if let Some(node) = current {
        nodes.push(node);
    }
    nodes
}

fn is_omamic_node_name(name: &str) -> bool {
    name == "omamic.microphone" || name.starts_with("omamic.")
}

fn check_virtual_mic(
    is_daemon_running: bool,
    daemon_info: Option<&DaemonInfoResponse>,
    parsed_nodes: Option<&[PwNode]>,
    wpctl_status: Option<&Output>,
) -> Check {
    let label = "virtual microphone";
    let pw_mic = parsed_nodes.and_then(|nodes| {
        nodes
            .iter()
            .find(|n| n.name == "omamic.microphone" || n.description == "omamic Microphone")
    });

    if let Some(node) = pw_mic {
        if let Some(rate) = node.audio_rate.as_deref()
            && rate != "48000"
        {
            return Check::warn(
                label,
                format!("omamic.microphone present at {rate} Hz (expected 48000 Hz)"),
                "systemctl --user restart omamic.service",
            );
        }
        return Check::pass(label, "omamic.microphone (48 kHz) ready in PipeWire");
    }

    let wpctl_has_mic = wpctl_status
        .filter(|out| out.status.success())
        .is_some_and(|out| plain(out).contains("omamic Microphone"));

    if wpctl_has_mic || daemon_info.is_some_and(|info| info.mic_available) {
        return Check::pass(label, "omamic.microphone (48 kHz) ready");
    }

    if parsed_nodes.is_none()
        && let Some(sources) = output("pactl", &["list", "sources"])
        && sources.status.success()
        && plain(&sources)
            .lines()
            .any(|line| line.trim().starts_with("Description: omamic Microphone"))
    {
        return Check::pass(label, "omamic Microphone ready");
    }

    if is_daemon_running {
        Check::fail(
            label,
            "omamic daemon is running but omamic.microphone node is missing",
            "systemctl --user restart omamic.service",
        )
    } else {
        Check::pass(
            label,
            "omamic.microphone (48 kHz) is created automatically on daemon start",
        )
    }
}

fn parse_pw_metadata_sink_name(text: &str) -> Option<String> {
    for line in text.lines() {
        let Some(after_val) = line.split("value:'").nth(1) else {
            continue;
        };
        let Some(json_str) = after_val.split('\'').next() else {
            continue;
        };
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(json_str)
            && let Some(name) = val.get("name").and_then(|v| v.as_str())
            && !name.is_empty()
        {
            return Some(name.to_owned());
        }
    }
    None
}

fn parse_wpctl_node_name(text: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let trimmed = line.trim();
        let rest = trimmed
            .strip_prefix('*')
            .unwrap_or(trimmed)
            .trim()
            .strip_prefix("node.name = ")?;
        let name = unquote_pw_value(rest);
        (!name.is_empty()).then_some(name)
    })
}

fn resolve_default_audio_sink() -> Option<String> {
    if let Some(out) = output("pw-metadata", &["0", "default.audio.sink"])
        && out.status.success()
        && let Some(name) = parse_pw_metadata_sink_name(&plain(&out))
    {
        return Some(name);
    }
    if let Some(out) = output("pw-metadata", &["0", "default.configured.audio.sink"])
        && out.status.success()
        && let Some(name) = parse_pw_metadata_sink_name(&plain(&out))
    {
        return Some(name);
    }
    if let Some(out) = output("wpctl", &["inspect", "@DEFAULT_AUDIO_SINK@"])
        && out.status.success()
        && let Some(name) = parse_wpctl_node_name(&plain(&out))
    {
        return Some(name);
    }
    if let Some(out) = output("pactl", &["get-default-sink"])
        && out.status.success()
    {
        let name = plain(&out);
        if !name.is_empty() {
            return Some(name);
        }
    }
    None
}

fn check_loopback_sinks(parsed_nodes: Option<&[PwNode]>) -> Check {
    let label = "loopback sinks";
    let sink_names: Vec<String> = match parsed_nodes {
        Some(nodes) => nodes
            .iter()
            .filter(|n| n.media_class.contains("Audio/Sink") && !is_omamic_node_name(&n.name))
            .map(|n| n.name.clone())
            .collect(),
        None => output("pactl", &["list", "short", "sinks"])
            .filter(|out| out.status.success())
            .map(|out| {
                plain(&out)
                    .lines()
                    .filter_map(|line| line.split_whitespace().nth(1))
                    .filter(|name| !is_omamic_node_name(name))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
    };

    if sink_names.is_empty() {
        return Check::warn(
            label,
            "no non-omamic monitorable Audio/Sink found for desktop audio loopback",
            "connect speakers/headphones or ensure PipeWire audio sinks are enabled",
        );
    }

    match resolve_default_audio_sink() {
        Some(default_sink) if !is_omamic_node_name(&default_sink) => Check::pass(
            label,
            format!(
                "{} monitorable Audio/Sink(s); default.audio.sink = {default_sink}",
                sink_names.len()
            ),
        ),
        Some(default_sink) => Check::warn(
            label,
            format!("default.audio.sink points to omamic node ({default_sink})"),
            "set a physical speaker/headphone output as your default sink (`wpctl set-default <SINK_ID>`)",
        ),
        None => Check::warn(
            label,
            format!(
                "{} monitorable Audio/Sink(s) found, but default.audio.sink could not be resolved",
                sink_names.len()
            ),
            "select a default output sink (`wpctl set-default <SINK_ID>`)",
        ),
    }
}

fn check_firewall() -> Check {
    let mut found = Vec::new();
    if unit_active("ufw") {
        found.push(ufw());
    }
    if unit_active("firewalld") {
        found.push(firewalld());
    }
    if unit_active("nftables") {
        found.push(nft());
    }
    found.into_iter().max_by_key(rank).unwrap_or_else(|| {
        Check::pass(
            "firewall",
            format!(
                "none of ufw, firewalld, or nftables is active; UDP {PORT} and UDP {MDNS_PORT} are open"
            ),
        )
    })
}

fn ufw_rules_allow_port(rules: &str, port: u16) -> bool {
    let port = port.to_string();
    rules.lines().any(|line| {
        let line = line.trim().to_lowercase();
        !line.is_empty()
            && !line.starts_with('#')
            && line.contains("udp")
            && (line.contains("accept") || line.contains("allow"))
            && line.split_whitespace().any(|token| {
                token == port
                    || token == format!("{port}/udp")
                    || token
                        .strip_prefix("--dport=")
                        .is_some_and(|rest| rest == port)
            })
    })
}

fn ufw() -> Check {
    let label = "firewall";
    let fix_both = format!("sudo ufw allow {PORT}/udp && sudo ufw allow {MDNS_PORT}/udp");
    match std::fs::read_to_string("/etc/ufw/user.rules") {
        Ok(rules) => {
            let allows_quic = ufw_rules_allow_port(&rules, PORT);
            let allows_mdns = ufw_rules_allow_port(&rules, MDNS_PORT);
            match (allows_quic, allows_mdns) {
                (true, true) => {
                    Check::pass(label, format!("ufw allows UDP {PORT} and UDP {MDNS_PORT}"))
                }
                (false, false) => Check::fail(
                    label,
                    format!("UDP {PORT} and UDP {MDNS_PORT} appear blocked by ufw"),
                    fix_both,
                ),
                (false, true) => Check::fail(
                    label,
                    format!("UDP {PORT} appears blocked by ufw"),
                    format!("sudo ufw allow {PORT}/udp"),
                ),
                (true, false) => Check::warn(
                    label,
                    format!("ufw allows UDP {PORT}, but UDP {MDNS_PORT} (mDNS) appears blocked"),
                    format!("sudo ufw allow {MDNS_PORT}/udp"),
                ),
            }
        }
        Err(_) => Check::warn(
            label,
            format!(
                "ufw is active but /etc/ufw/user.rules is unreadable without sudo; verify UDP {PORT} and UDP {MDNS_PORT}"
            ),
            format!("sudo ufw status | grep -E '{PORT}|{MDNS_PORT}' || ({fix_both})"),
        ),
    }
}

fn firewalld() -> Check {
    let label = "firewall";
    let quic_port = format!("{PORT}/udp");
    let mdns_port = format!("{MDNS_PORT}/udp");
    let fix_both = format!(
        "sudo firewall-cmd --permanent --add-port={quic_port} --add-service=mdns && sudo firewall-cmd --reload"
    );

    let Some(quic_out) = output("firewall-cmd", &["--query-port", &quic_port]) else {
        return Check::warn(
            label,
            "firewalld is active but firewall-cmd is missing",
            fix_both,
        );
    };

    let quic_err = String::from_utf8_lossy(&quic_out.stderr).to_lowercase();
    if quic_err.contains("authorization") || quic_err.contains("permission") {
        return Check::warn(
            label,
            format!(
                "firewalld is active but querying rules requires elevation; verify UDP {PORT} and UDP {MDNS_PORT}"
            ),
            format!("sudo firewall-cmd --list-ports --list-services && ({fix_both})"),
        );
    }

    let allows_quic = quic_out.status.success();
    let allows_mdns_port = output("firewall-cmd", &["--query-port", &mdns_port])
        .is_some_and(|out| out.status.success());
    let allows_mdns_svc =
        output("firewall-cmd", &["--query-service=mdns"]).is_some_and(|out| out.status.success());
    let allows_mdns = allows_mdns_port || allows_mdns_svc;

    match (allows_quic, allows_mdns) {
        (true, true) => Check::pass(
            label,
            format!("firewalld allows UDP {PORT} and mDNS (UDP {MDNS_PORT})"),
        ),
        (false, false) => Check::fail(
            label,
            format!("UDP {PORT} and mDNS (UDP {MDNS_PORT}) appear blocked by firewalld"),
            fix_both,
        ),
        (false, true) => Check::fail(
            label,
            format!("UDP {PORT} appears blocked by firewalld"),
            format!(
                "sudo firewall-cmd --permanent --add-port={quic_port} && sudo firewall-cmd --reload"
            ),
        ),
        (true, false) => Check::warn(
            label,
            format!("firewalld allows UDP {PORT}, but mDNS (UDP {MDNS_PORT}) is not enabled"),
            "sudo firewall-cmd --permanent --add-service=mdns && sudo firewall-cmd --reload",
        ),
    }
}

fn nft_ruleset_allows_port(ruleset: &str, port: u16) -> bool {
    let port_str = port.to_string();
    ruleset.lines().any(|line| {
        let lower = line.trim().to_lowercase();
        !lower.starts_with('#')
            && lower.contains("udp")
            && lower.contains("dport")
            && lower.contains("accept")
            && lower
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|tok| tok == port_str)
    })
}

fn nft() -> Check {
    let label = "firewall";
    let fix_both =
        format!("sudo nft add rule inet filter input udp dport {{ {PORT}, {MDNS_PORT} }} accept");
    match output("nft", &["list", "ruleset"]) {
        Some(out) if out.status.success() => {
            let ruleset = String::from_utf8_lossy(&out.stdout);
            let allows_quic = nft_ruleset_allows_port(&ruleset, PORT);
            let allows_mdns = nft_ruleset_allows_port(&ruleset, MDNS_PORT);
            match (allows_quic, allows_mdns) {
                (true, true) => Check::pass(
                    label,
                    format!("nftables accepts UDP {PORT} and UDP {MDNS_PORT}"),
                ),
                (false, false) => Check::fail(
                    label,
                    format!("UDP {PORT} and UDP {MDNS_PORT} appear blocked by nftables"),
                    fix_both,
                ),
                (false, true) => Check::fail(
                    label,
                    format!("UDP {PORT} appears blocked by nftables"),
                    format!("sudo nft add rule inet filter input udp dport {PORT} accept"),
                ),
                (true, false) => Check::warn(
                    label,
                    format!(
                        "nftables accepts UDP {PORT}, but UDP {MDNS_PORT} (mDNS) has no explicit accept rule"
                    ),
                    format!("sudo nft add rule inet filter input udp dport {MDNS_PORT} accept"),
                ),
            }
        }
        Some(_) => Check::warn(
            label,
            format!(
                "nftables is active but its ruleset is unreadable without sudo; verify UDP {PORT} and UDP {MDNS_PORT}"
            ),
            format!("sudo nft list ruleset | grep -E '{PORT}|{MDNS_PORT}' || ({fix_both})"),
        ),
        None => Check::warn(label, "nftables is active but nft is missing", fix_both),
    }
}

fn parse_udp_inodes(table: &str, port: u16) -> std::collections::HashSet<u64> {
    let suffix = format!(":{port:04X}");
    table
        .lines()
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            if fields.len() < 10 || !fields[1].ends_with(&suffix) {
                return None;
            }
            fields[9].parse::<u64>().ok()
        })
        .collect()
}

fn proc_udp_inodes(port: u16) -> std::collections::HashSet<u64> {
    let mut inodes = std::collections::HashSet::new();
    for path in ["/proc/net/udp", "/proc/net/udp6"] {
        if let Ok(table) = std::fs::read_to_string(path) {
            inodes.extend(parse_udp_inodes(&table, port));
        }
    }
    inodes
}

fn pid_owns_inode(pid: u32, inode: u64) -> bool {
    let Ok(entries) = std::fs::read_dir(format!("/proc/{pid}/fd")) else {
        return false;
    };
    let needle = format!("socket:[{inode}]");
    entries.flatten().any(|entry| {
        std::fs::read_link(entry.path())
            .map(|target| target.to_string_lossy() == needle)
            .unwrap_or(false)
    })
}

fn service_mainpid_owns_udp(port: u16) -> bool {
    let Some(out) = output(
        "systemctl",
        &[
            "--user",
            "show",
            "-p",
            "MainPID",
            "--value",
            "omamic.service",
        ],
    ) else {
        return false;
    };
    if !out.status.success() {
        return false;
    }
    let Ok(pid) = plain(&out).parse::<u32>() else {
        return false;
    };
    if pid == 0 {
        return false;
    }
    let inodes = proc_udp_inodes(port);
    !inodes.is_empty() && inodes.iter().any(|inode| pid_owns_inode(pid, *inode))
}

fn omamic_udp_ownership_confirmed(is_daemon_running: bool, service_active: bool) -> bool {
    is_daemon_running || (service_active && service_mainpid_owns_udp(PORT))
}

fn expected_socket_path() -> PathBuf {
    if let Ok(path) = crate::devices::socket_path() {
        return path;
    }
    if let Ok(directory) = crate::identity::directory() {
        return directory.join("omamic.sock");
    }
    std::env::temp_dir().join("omamic").join("omamic.sock")
}

fn socket_permissions_are_private(dir_mode: u32, sock_mode: u32) -> bool {
    let dir_private = (dir_mode & 0o077) == 0;
    let sock_private = (sock_mode & 0o077) == 0;
    dir_private && sock_private
}

fn inspect_socket_permissions(socket_path: &Path) -> Result<(u32, u32), String> {
    let meta = std::fs::symlink_metadata(socket_path)
        .map_err(|err| format!("socket {} missing ({err})", socket_path.display()))?;
    if !meta.file_type().is_socket() {
        return Err(format!("{} is not a Unix socket", socket_path.display()));
    }
    let sock_mode = meta.permissions().mode() & 0o777;
    let dir_mode = socket_path
        .parent()
        .and_then(|dir| std::fs::metadata(dir).ok())
        .map(|dir_meta| dir_meta.permissions().mode() & 0o777)
        .unwrap_or(0);
    Ok((dir_mode, sock_mode))
}

fn format_ipc_summary(info: Option<&DaemonInfoResponse>) -> String {
    match info {
        Some(info) => {
            let endpoint = info.active_endpoint.as_deref().unwrap_or("none");
            format!(
                "v{}, audio_state={}, active_endpoint={endpoint}",
                info.version, info.audio_state
            )
        }
        None => "IPC status unavailable".to_owned(),
    }
}

fn check_service_and_socket(
    is_daemon_running: bool,
    service_active: bool,
    daemon_info: Option<&DaemonInfoResponse>,
) -> Check {
    let label = "service & control socket";
    let service_installed = user_unit_installed("omamic.service");
    let sock_path = expected_socket_path();

    if !service_active && !is_daemon_running {
        return if service_installed {
            Check::fail(
                label,
                "omamic.service is installed but inactive",
                "systemctl --user enable --now omamic.service",
            )
        } else {
            Check::fail(
                label,
                "omamic.service is not active and daemon is not running",
                "systemctl --user enable --now omamic.service",
            )
        };
    }

    let perm_info = match inspect_socket_permissions(&sock_path) {
        Ok(modes) => modes,
        Err(err) => {
            return Check::fail(
                label,
                format!("daemon active but control socket check failed: {err}"),
                "systemctl --user restart omamic.service",
            );
        }
    };
    let (dir_mode, sock_mode) = perm_info;

    if !socket_permissions_are_private(dir_mode, sock_mode) {
        let dir_display = sock_path
            .parent()
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        return Check::warn(
            label,
            format!(
                "control socket permissions are overly broad (dir={dir_mode:04o}, sock={sock_mode:04o}); {}",
                format_ipc_summary(daemon_info)
            ),
            format!(
                "chmod 700 {dir_display} && chmod 600 {}",
                sock_path.display()
            ),
        );
    }

    let ipc_summary = format_ipc_summary(daemon_info);
    if !service_active {
        return Check::warn(
            label,
            format!(
                "daemon running in foreground (omamic.service inactive), sock={} ({sock_mode:04o}, dir={dir_mode:04o}), {ipc_summary}",
                sock_path.display()
            ),
            "systemctl --user enable --now omamic.service",
        );
    }

    if daemon_info.is_none() {
        return Check::warn(
            label,
            format!(
                "omamic.service is active and {} exists (dir={dir_mode:04o}, sock={sock_mode:04o}), but DaemonInfo IPC did not respond",
                sock_path.display()
            ),
            "systemctl --user restart omamic.service",
        );
    }

    Check::pass(
        label,
        format!(
            "omamic.service active, {} (dir={dir_mode:04o}, sock={sock_mode:04o}), {ipc_summary}",
            sock_path.display()
        ),
    )
}

fn build_stereo_f32_format_pod() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let mut info = AudioInfoRaw::new();
    info.set_format(AudioFormat::F32LE);
    info.set_rate(pcm::RATE);
    info.set_channels(SOAK_CHANNELS as u32);
    let mut all = [0; spa::param::audio::MAX_CHANNELS];
    all[0] = spa::sys::SPA_AUDIO_CHANNEL_FL;
    all[1] = spa::sys::SPA_AUDIO_CHANNEL_FR;
    info.set_position(all);
    let (bytes, _) = spa::pod::serialize::PodSerializer::serialize(
        std::io::Cursor::new(Vec::new()),
        &spa::pod::Value::Object(spa::pod::Object {
            type_: spa::utils::SpaTypes::ObjectParamFormat.as_raw(),
            id: spa::param::ParamType::EnumFormat.as_raw(),
            properties: info.into(),
        }),
    )?;
    Ok(bytes.into_inner())
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SoakSinkCandidate {
    name: String,
    is_null: bool,
}

fn select_best_soak_sink(
    sinks: &[SoakSinkCandidate],
    default_sink: Option<&str>,
) -> Option<String> {
    let default_non_omamic =
        default_sink.filter(|name| !name.is_empty() && !is_omamic_node_name(name));

    if let Some(default_name) = default_non_omamic
        && sinks
            .iter()
            .any(|s| s.name == default_name && !s.is_null && !is_omamic_node_name(&s.name))
    {
        return Some(default_name.to_owned());
    }

    if let Some(alsa) = sinks
        .iter()
        .find(|s| !s.is_null && !is_omamic_node_name(&s.name) && s.name.starts_with("alsa_output."))
    {
        return Some(alsa.name.clone());
    }
    if let Some(hw) = sinks
        .iter()
        .find(|s| !s.is_null && !is_omamic_node_name(&s.name))
    {
        return Some(hw.name.clone());
    }

    if let Some(default_name) = default_non_omamic
        && sinks.iter().any(|s| s.name == default_name)
    {
        return Some(default_name.to_owned());
    }

    sinks
        .iter()
        .find(|s| !is_omamic_node_name(&s.name))
        .map(|s| s.name.clone())
}

fn soak_roundtrip(
    core: &pw::core::CoreRc,
    mainloop: &pw::main_loop::MainLoopRc,
) -> Result<(), Box<dyn std::error::Error>> {
    let seq = core.sync(0)?;
    let complete = Rc::new(Cell::new(false));
    let done = complete.clone();
    let _listener = core
        .add_listener_local()
        .done(move |id, answered| {
            if id == pw::core::PW_ID_CORE && answered == seq {
                done.set(true);
            }
        })
        .register();
    let deadline = Instant::now() + Duration::from_secs(1);
    while !complete.get() {
        if Instant::now() >= deadline {
            return Err("PipeWire registry roundtrip timed out".into());
        }
        let timeout = pw::loop_::Timeout::Finite(Duration::from_millis(20));
        if mainloop.loop_().iterate(timeout) < 0 {
            return Err("PipeWire dispatch failed".into());
        }
    }
    Ok(())
}

struct SoakRegistryState {
    sinks: Vec<SoakSinkCandidate>,
    default_sink: Option<String>,
    configured_default_sink: Option<String>,
    metadata: Option<(pw::metadata::MetadataListener, pw::metadata::Metadata)>,
}

fn discover_soak_sink_target(
    core: &pw::core::CoreRc,
    mainloop: &pw::main_loop::MainLoopRc,
) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct DefaultNode {
        name: String,
    }

    let registry = core.get_registry_rc().ok()?;
    let state = Rc::new(RefCell::new(SoakRegistryState {
        sinks: Vec::new(),
        default_sink: None,
        configured_default_sink: None,
        metadata: None,
    }));

    let state_ref = Rc::downgrade(&state);
    let binder = core.clone();
    let listener = registry
        .add_listener_local()
        .global(move |global| {
            let (Some(state), Some(props)) = (state_ref.upgrade(), global.props) else {
                return;
            };
            match global.type_ {
                pw::types::ObjectType::Node => {
                    if props.get("media.class") != Some("Audio/Sink") {
                        return;
                    }
                    let Some(name) = props.get("node.name") else {
                        return;
                    };
                    if is_omamic_node_name(name) {
                        return;
                    }
                    let is_null = props.get("factory.name") == Some("support.null-audio-sink")
                        || name == "auto_null";
                    state.borrow_mut().sinks.push(SoakSinkCandidate {
                        name: name.to_owned(),
                        is_null,
                    });
                }
                pw::types::ObjectType::Metadata
                    if props.get("metadata.name") == Some("default")
                        && state.borrow().metadata.is_none() =>
                {
                    let Ok(reg) = binder.get_registry() else {
                        return;
                    };
                    let Ok(metadata) = reg.bind::<pw::metadata::Metadata, _>(global) else {
                        return;
                    };
                    let meta_state = Rc::downgrade(&state);
                    let meta_listener = metadata
                        .add_listener_local()
                        .property(move |subject, key, _, value| {
                            if subject == 0
                                && let Some(state) = meta_state.upgrade()
                            {
                                let parse = || {
                                    value
                                        .and_then(|v| serde_json::from_str::<DefaultNode>(v).ok())
                                        .map(|node| node.name)
                                };
                                match key {
                                    Some("default.audio.sink") => {
                                        state.borrow_mut().default_sink = parse();
                                    }
                                    Some("default.configured.audio.sink") => {
                                        state.borrow_mut().configured_default_sink = parse();
                                    }
                                    _ => {}
                                }
                            }
                            0
                        })
                        .register();
                    state.borrow_mut().metadata = Some((meta_listener, metadata));
                }
                _ => {}
            }
        })
        .register();

    let _ = soak_roundtrip(core, mainloop);
    let _ = soak_roundtrip(core, mainloop);

    drop(listener);
    drop(registry);
    let mut borrowed = state.borrow_mut();
    borrowed.metadata.take();

    let default_sink = borrowed
        .default_sink
        .clone()
        .or_else(|| borrowed.configured_default_sink.clone())
        .or_else(resolve_default_audio_sink);

    select_best_soak_sink(&borrowed.sinks, default_sink.as_deref())
}

fn run_pipewire_soak() -> (Check, SoakReport) {
    let label = "PipeWire audio soak";
    let fix =
        "check PipeWire and WirePlumber status (`systemctl --user status pipewire wireplumber`)";
    let start = Instant::now();

    match run_pipewire_soak_inner() {
        Ok(report) => {
            if report.callbacks > 0 && report.stalls == 0 {
                let check = Check::pass(
                    label,
                    format!(
                        "{} callbacks in {} ms, avg quantum {} frames, 0 stalls",
                        report.callbacks, report.duration_ms, report.avg_quantum_frames
                    ),
                );
                (check, report)
            } else if report.callbacks == 0 {
                let check = Check::fail(
                    label,
                    format!(
                        "0 audio callbacks observed over {} ms (PipeWire graph did not pump)",
                        report.duration_ms
                    ),
                    fix,
                );
                (check, report)
            } else {
                let check = Check::fail(
                    label,
                    format!(
                        "{} stall(s) > {} ms detected ({} callbacks in {} ms, avg quantum {} frames)",
                        report.stalls,
                        SOAK_STALL_THRESHOLD.as_millis(),
                        report.callbacks,
                        report.duration_ms,
                        report.avg_quantum_frames
                    ),
                    fix,
                );
                (check, report)
            }
        }
        Err(error) => {
            let report = SoakReport {
                backend: "PipeWire",
                duration_ms: start.elapsed().as_millis() as u64,
                callbacks: 0,
                stalls: 0,
                avg_quantum_frames: 0,
            };
            let check = Check::fail(label, format!("PipeWire soak failed: {error}"), fix);
            (check, report)
        }
    }
}

fn run_pipewire_soak_inner() -> Result<SoakReport, Box<dyn std::error::Error>> {
    pw::init();
    let mainloop = pw::main_loop::MainLoopRc::new(None)?;
    let context = pw::context::ContextRc::new(&mainloop, None)?;
    let core = context.connect_rc(None)?;

    let stream_err: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let callbacks = Rc::new(Cell::new(0u64));
    let stalls = Rc::new(Cell::new(0u64));
    let total_frames = Rc::new(Cell::new(0u64));
    let last_cb: Rc<Cell<Option<Instant>>> = Rc::new(Cell::new(None));

    let target_sink = discover_soak_sink_target(&core, &mainloop);
    let mut props = properties! {
        "node.name" => "omamic.doctor.soak",
        "node.description" => "omamic doctor soak",
        "media.name" => "omamic doctor soak",
        "media.type" => "Audio",
        "media.category" => "Playback",
        "media.role" => "Music",
        "audio.rate" => "48000",
        "audio.channels" => "2",
        "audio.position" => "[ FL, FR ]",
        "node.dont-reconnect" => "true",
        "node.latency" => "512/48000",
        "node.always-process" => "true",
        "node.pause-on-idle" => "false",
    };
    if let Some(sink_name) = target_sink.as_deref() {
        props.insert("target.object", sink_name);
    }

    let stream = pw::stream::StreamBox::new(&core, "omamic doctor soak", props)?;

    let _state_listener = stream
        .add_local_listener_with_user_data(())
        .state_changed({
            let mainloop = mainloop.clone();
            let stream_err = stream_err.clone();
            move |_, _, _, new| {
                if let pw::stream::StreamState::Error(msg) = new {
                    *stream_err.borrow_mut() = Some(format!("stream error: {msg}"));
                    mainloop.quit();
                }
            }
        })
        .register()?;

    let _process_listener = stream
        .add_local_listener_with_user_data(())
        .process({
            let callbacks = callbacks.clone();
            let stalls = stalls.clone();
            let total_frames = total_frames.clone();
            let last_cb = last_cb.clone();
            move |stream, _| {
                let Some(mut buffer) = stream.dequeue_buffer() else {
                    return;
                };
                let requested = buffer.requested();
                let Some(data) = buffer.datas_mut().first_mut() else {
                    return;
                };
                let frames = data.data().map_or(0usize, |bytes| {
                    let capacity = bytes.len() / SOAK_FRAME_BYTES;
                    let frames = if requested == 0 {
                        capacity
                    } else {
                        capacity.min(requested as usize)
                    };
                    let size = frames * SOAK_FRAME_BYTES;
                    bytes[..size].fill(0);
                    frames
                });
                let size = frames * SOAK_FRAME_BYTES;
                let chunk = data.chunk_mut();
                *chunk.offset_mut() = 0;
                *chunk.stride_mut() = SOAK_FRAME_BYTES as i32;
                *chunk.size_mut() = size as u32;

                let now = Instant::now();
                if let Some(prev) = last_cb.get()
                    && now.saturating_duration_since(prev) > SOAK_STALL_THRESHOLD
                {
                    stalls.set(stalls.get() + 1);
                }
                last_cb.set(Some(now));
                callbacks.set(callbacks.get() + 1);
                total_frames.set(total_frames.get() + frames as u64);
            }
        })
        .register()?;

    let format_bytes = build_stereo_f32_format_pod()?;
    let pod = spa::pod::Pod::from_bytes(&format_bytes).ok_or("failed to build format pod")?;
    stream.connect(
        spa::utils::Direction::Output,
        None,
        pw::stream::StreamFlags::MAP_BUFFERS
            | pw::stream::StreamFlags::RT_PROCESS
            | pw::stream::StreamFlags::AUTOCONNECT,
        &mut [pod],
    )?;

    let timer = mainloop.loop_().add_timer({
        let mainloop = mainloop.clone();
        move |_| mainloop.quit()
    });
    timer
        .update_timer(Some(SOAK_DURATION), None)
        .into_result()?;

    let started = Instant::now();
    mainloop.run();
    let elapsed_ms = started.elapsed().as_millis() as u64;

    let _ = stream.disconnect();
    drop(_process_listener);
    drop(_state_listener);
    drop(stream);
    drop(timer);
    drop(core);
    drop(context);
    drop(mainloop);

    if let Some(err) = stream_err.borrow_mut().take() {
        return Err(err.into());
    }

    let cb_count = callbacks.get();
    let avg_quantum_frames = total_frames.get().checked_div(cb_count).unwrap_or(0) as u32;

    Ok(SoakReport {
        backend: "PipeWire",
        duration_ms: elapsed_ms,
        callbacks: cb_count,
        stalls: stalls.get(),
        avg_quantum_frames,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ufw_rules_allow_port_matches_real_user_rules() {
        let rules = "-A ufw-user-input -p udp --dport 47165 -j ACCEPT\n";
        assert!(ufw_rules_allow_port(rules, 47165));
        assert!(ufw_rules_allow_port(
            "-A ufw-user-input -p udp --dport=47165 -j ACCEPT\n",
            47165
        ));
        assert!(ufw_rules_allow_port("47165/udp ALLOW\n", 47165));
        assert!(ufw_rules_allow_port("5353/udp ALLOW\n", 5353));
        assert!(!ufw_rules_allow_port(
            "# -A ufw-user-input -p udp --dport 47165 -j ACCEPT\n",
            47165
        ));
        assert!(!ufw_rules_allow_port(
            "-A ufw-user-input -p udp --dport 47165 -j DROP\n",
            47165
        ));
        assert!(!ufw_rules_allow_port(
            "-A ufw-user-input -p tcp --dport 47165 -j ACCEPT\n",
            47165
        ));
        assert!(!ufw_rules_allow_port(
            "-A ufw-user-input -p udp --dport 47166 -j ACCEPT\n",
            47165
        ));
    }

    #[test]
    fn nft_ruleset_allows_port_handles_single_and_set_rules() {
        let ruleset = r#"
table inet filter {
    chain input {
        type filter hook input priority filter; policy drop;
        udp dport 47165 accept
        udp dport { 5353, 8000 } accept
    }
}
"#;
        assert!(nft_ruleset_allows_port(ruleset, 47165));
        assert!(nft_ruleset_allows_port(ruleset, 5353));
        assert!(!nft_ruleset_allows_port(ruleset, 5354));
    }

    #[test]
    fn parse_pw_nodes_extracts_mic_and_sinks() {
        let sample = r#"
	id 43, type PipeWire:Interface:Node/3
		node.description = "omamic Microphone"
		node.name = "omamic.microphone"
		media.class = "Audio/Source"
		audio.rate = "48000"
	id 69, type PipeWire:Interface:Node/3
		node.description = "Built-in Audio Analog Stereo"
		node.name = "alsa_output.pci-0000_00_1f.3.analog-stereo"
		media.class = "Audio/Sink"
"#;
        let nodes = parse_pw_nodes(sample);
        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].name, "omamic.microphone");
        assert_eq!(nodes[0].audio_rate.as_deref(), Some("48000"));
        assert_eq!(nodes[1].media_class, "Audio/Sink");
    }

    #[test]
    fn parse_pw_metadata_and_wpctl_sink_names() {
        let meta = "Found \"default\" metadata 45\nupdate: id:0 key:'default.audio.sink' value:'{\"name\":\"alsa_output.pci-0000_00_1f.3.analog-stereo\"}' type:'Spa:String:JSON'\n";
        assert_eq!(
            parse_pw_metadata_sink_name(meta).as_deref(),
            Some("alsa_output.pci-0000_00_1f.3.analog-stereo")
        );

        let wpctl =
            "id 69, type PipeWire:Interface:Node\n  * node.name = \"alsa_output.usb-DAC\"\n";
        assert_eq!(
            parse_wpctl_node_name(wpctl).as_deref(),
            Some("alsa_output.usb-DAC")
        );
    }

    #[test]
    fn udp_inode_parser_matches_local_port_only() {
        let table = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode
"
            .to_owned()
            + "   0: 00000000:B83D 00000000:0000 07 00000000:00000000 00:00000000 00000000  1000        0 12345 1 0000000000000000 0
"
            + "   1: 0100007F:14E9 00000000:0000 07 00000000:00000000 00:00000000 00000000  1000        0 999 1 0000000000000000 0
";
        let inodes = parse_udp_inodes(&table, 47165);
        assert_eq!(inodes.len(), 1);
        assert!(inodes.contains(&12345));
        assert!(!inodes.contains(&999));
    }

    #[test]
    fn socket_permissions_require_private_dir_and_socket() {
        assert!(socket_permissions_are_private(0o700, 0o600));
        assert!(!socket_permissions_are_private(0o700, 0o755));
        assert!(!socket_permissions_are_private(0o755, 0o600));
        assert!(!socket_permissions_are_private(0o755, 0o755));
    }

    #[test]
    fn expected_socket_path_is_expanded() {
        let path = expected_socket_path();
        assert!(!path.starts_with("~"));
        assert_eq!(
            path.file_name().and_then(|name| name.to_str()),
            Some("omamic.sock")
        );
    }

    #[test]
    fn select_best_soak_sink_prefers_hardware_over_null_and_handles_empty_default() {
        let sinks = vec![
            SoakSinkCandidate {
                name: "msink3".to_owned(),
                is_null: true,
            },
            SoakSinkCandidate {
                name: "alsa_output.pci-0000_00_1f.3.analog-stereo".to_owned(),
                is_null: false,
            },
        ];

        assert_eq!(
            select_best_soak_sink(&sinks, Some("msink3")).as_deref(),
            Some("alsa_output.pci-0000_00_1f.3.analog-stereo")
        );
        assert_eq!(
            select_best_soak_sink(&sinks, None).as_deref(),
            Some("alsa_output.pci-0000_00_1f.3.analog-stereo")
        );

        let multi_hw = vec![
            SoakSinkCandidate {
                name: "msink3".to_owned(),
                is_null: true,
            },
            SoakSinkCandidate {
                name: "alsa_output.pci-0000_00_1f.3.analog-stereo".to_owned(),
                is_null: false,
            },
            SoakSinkCandidate {
                name: "alsa_output.usb-DAC".to_owned(),
                is_null: false,
            },
        ];
        assert_eq!(
            select_best_soak_sink(&multi_hw, Some("alsa_output.usb-DAC")).as_deref(),
            Some("alsa_output.usb-DAC")
        );

        let null_only = vec![SoakSinkCandidate {
            name: "msink3".to_owned(),
            is_null: true,
        }];
        assert_eq!(
            select_best_soak_sink(&null_only, Some("msink3")).as_deref(),
            Some("msink3")
        );
        assert_eq!(
            select_best_soak_sink(&null_only, None).as_deref(),
            Some("msink3")
        );

        assert_eq!(select_best_soak_sink(&[], None), None);
        assert_eq!(
            select_best_soak_sink(&[], Some("alsa_output.stale-default")),
            None
        );
        assert_eq!(
            select_best_soak_sink(&null_only, Some("alsa_output.stale-default")).as_deref(),
            Some("msink3")
        );
    }
}
