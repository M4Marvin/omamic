use super::common::Check;
use omamic_core::protocol::PORT;
use std::io::ErrorKind;
use std::net::UdpSocket;
use std::process::{Command, ExitCode, Output};

pub(super) fn run() -> Result<ExitCode, Box<dyn std::error::Error>> {
    println!("omamic doctor (v{})", env!("CARGO_PKG_VERSION"));
    let checks = [service(), audio(), Check::models(), firewall(), discovery()];
    let broken = checks.iter().any(Check::failed);
    for check in checks {
        check.print();
    }
    if !broken {
        println!("everything checks out: open the omamic app on your phone and tap this computer");
    }
    Ok(if broken {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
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

fn service() -> Check {
    let label = "systemd user service";
    let installed = match output("systemctl", &["--user", "is-enabled", "omamic"]) {
        Some(out) => plain(&out) != "not-found",
        None => false,
    };
    match (installed, crate::devices::daemon_running()) {
        (true, true) => Check::pass(label, "active (running)"),
        (true, false) => match output("systemctl", &["--user", "is-active", "omamic"]) {
            Some(out) if plain(&out) == "active" => Check::pass(label, "active (running)"),
            _ => Check::fail(
                label,
                "installed but not running",
                "systemctl --user enable --now omamic",
            ),
        },
        (false, true) => Check::warn(
            label,
            "running in the foreground; it stops when this terminal closes",
            "systemctl --user enable --now omamic",
        ),
        (false, false) => Check::fail(
            label,
            "not installed",
            "follow https://m4marvin.github.io/omamic/install.html",
        ),
    }
}

fn audio() -> Check {
    let label = "audio backend";
    let Some(info) = output("pactl", &["info"]) else {
        return Check::fail(
            label,
            "pactl is missing; no sound server can be reached",
            "sudo pacman -S --needed pipewire-pulse libpulse",
        );
    };
    if !info.status.success() {
        return Check::fail(
            label,
            "no PulseAudio/PipeWire server is running",
            "systemctl --user enable --now pipewire pipewire-pulse",
        );
    }
    let server = plain(&info)
        .lines()
        .find_map(|line| line.strip_prefix("Server Name: "))
        .unwrap_or("unknown sound server")
        .trim()
        .to_owned();
    let backend = server.replace("PulseAudio (on ", "").replace(')', "");
    let microphone = output("pactl", &["list", "sources"]).is_some_and(|sources| {
        plain(&sources)
            .lines()
            .any(|line| line.trim().starts_with("Description: omamic Microphone"))
    });
    if microphone {
        Check::pass(label, format!("{backend} (omamic Microphone ready)"))
    } else if crate::devices::daemon_running() {
        Check::fail(
            label,
            format!("{backend} is running but omamic Microphone is missing"),
            "systemctl --user restart omamic",
        )
    } else {
        Check::pass(
            label,
            format!("{backend} (omamic Microphone appears once omamic runs)"),
        )
    }
}

fn firewall() -> Check {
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
    found
        .into_iter()
        .max_by_key(|check| check.rank())
        .unwrap_or_else(|| {
            Check::pass(
                "firewall",
                format!("none of ufw, firewalld or nftables is active; UDP {PORT} is reachable"),
            )
        })
}

/// Whether UFW `user.rules` text allows UDP `port`: some non-comment line
/// (trimmed, lowercased) naming the port as a token (or `--dport <port>` /
/// `<port>/udp`), `udp`, and `accept` (iptables, what user.rules actually
/// contains) or `allow`.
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
    match std::fs::read_to_string("/etc/ufw/user.rules") {
        Ok(rules) => {
            let allows = ufw_rules_allow_port(&rules, PORT);
            if allows {
                Check::pass(label, format!("ufw allows UDP {PORT}"))
            } else {
                Check::fail(
                    label,
                    format!("UDP {PORT} appears blocked by ufw"),
                    format!("sudo ufw allow {PORT}"),
                )
            }
        }
        Err(_) => Check::warn(
            label,
            format!("ufw is active but its rules are not readable; UDP {PORT} may be blocked"),
            format!("sudo ufw allow {PORT}"),
        ),
    }
}

fn firewalld() -> Check {
    let label = "firewall";
    let port = format!("{PORT}/udp");
    let fix =
        format!("sudo firewall-cmd --permanent --add-port={port} && sudo firewall-cmd --reload");
    match output("firewall-cmd", &["--query-port", &port]) {
        Some(out) if out.status.success() => {
            Check::pass(label, format!("firewalld allows UDP {PORT}"))
        }
        Some(_) => Check::fail(
            label,
            format!("UDP {PORT} appears blocked by firewalld"),
            fix,
        ),
        None => Check::warn(
            label,
            "firewalld is active but firewall-cmd is missing",
            fix,
        ),
    }
}

fn nft() -> Check {
    let label = "firewall";
    let rule = format!("udp dport {PORT}");
    let fix = format!("sudo nft add rule inet filter input {rule} accept");
    match output("nft", &["list", "ruleset"]) {
        Some(out) if out.status.success() => {
            let ruleset = String::from_utf8_lossy(&out.stdout);
            if ruleset.contains(&rule) {
                Check::pass(label, format!("nftables accepts UDP {PORT}"))
            } else {
                Check::fail(
                    label,
                    format!("UDP {PORT} appears blocked by nftables"),
                    fix,
                )
            }
        }
        Some(_) => Check::warn(
            label,
            format!(
                "nftables is active but its ruleset is not readable; UDP {PORT} may be blocked"
            ),
            format!("sudo nft list ruleset | grep -F {rule:?} || {fix}"),
        ),
        None => Check::warn(label, "nftables is active but nft is missing", fix),
    }
}

fn discovery() -> Check {
    let label = "mDNS discovery";
    if unit_active("avahi-daemon") {
        return Check::pass(
            label,
            "avahi is running; omamic publishes _omamic._udp.local.",
        );
    }
    match UdpSocket::bind(("0.0.0.0", 5353)) {
        Ok(socket) => {
            drop(socket);
            Check::pass(
                label,
                "UDP 5353 is open; omamic publishes _omamic._udp.local. itself",
            )
        }
        Err(error) if error.kind() == ErrorKind::AddrInUse => {
            Check::pass(label, "UDP 5353 is already serving mDNS")
        }
        Err(error) => Check::warn(
            label,
            format!("UDP 5353 is unavailable ({error}); phones may not discover this computer"),
            "pair by IP: enter this computer's address in the omamic app",
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ufw_rules_allow_port_matches_real_user_rules() {
        // Real /etc/ufw/user.rules lines are iptables rules ending in
        // ACCEPT, never the word "allow".
        let rules = "-A ufw-user-input -p udp --dport 47165 -j ACCEPT\n";
        assert!(ufw_rules_allow_port(rules, 47165));
        assert!(ufw_rules_allow_port(
            "-A ufw-user-input -p udp --dport=47165 -j ACCEPT\n",
            47165
        ));
        assert!(ufw_rules_allow_port("47165/udp ALLOW\n", 47165));
        // A commented-out rule allows nothing.
        assert!(!ufw_rules_allow_port(
            "# -A ufw-user-input -p udp --dport 47165 -j ACCEPT\n",
            47165
        ));
        // DROP, TCP, and a different port do not allow UDP 47165.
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
}
