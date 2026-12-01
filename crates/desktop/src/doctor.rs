//! `omamic doctor` checks the desktop setup a phone needs — the service, the
//! sound server, the firewall, discovery — and prints a copy-pasteable fix
//! under anything that fails.

use std::process::ExitCode;

#[cfg(target_os = "linux")]
pub fn run() -> Result<ExitCode, Box<dyn std::error::Error>> {
    linux::run()
}

#[cfg(target_os = "linux")]
mod linux {
    use omamic_core::protocol::PORT;
    use std::io::ErrorKind;
    use std::net::UdpSocket;
    use std::process::{Command, ExitCode, Output};

    pub(super) fn run() -> Result<ExitCode, Box<dyn std::error::Error>> {
        println!("omamic doctor (v{})", env!("CARGO_PKG_VERSION"));
        let checks = [service(), audio(), firewall(), discovery()];
        let broken = checks.iter().any(Check::failed);
        for check in checks {
            check.print();
        }
        if !broken {
            println!(
                "everything checks out: open the omamic app on your phone and tap this computer"
            );
        }
        Ok(if broken {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        })
    }

    /// One line of the verdict. A fix is printed under any but a good one,
    /// because the person reading it has to know what to do next.
    struct Check {
        label: &'static str,
        verdict: Verdict,
        detail: String,
        fix: Option<String>,
    }

    #[derive(Clone, Copy)]
    enum Verdict {
        Good,
        Doubtful,
        Broken,
    }

    impl Check {
        fn good(label: &'static str, detail: impl Into<String>) -> Self {
            Self {
                label,
                verdict: Verdict::Good,
                detail: detail.into(),
                fix: None,
            }
        }

        fn doubtful(
            label: &'static str,
            detail: impl Into<String>,
            fix: impl Into<String>,
        ) -> Self {
            Self {
                label,
                verdict: Verdict::Doubtful,
                detail: detail.into(),
                fix: Some(fix.into()),
            }
        }

        fn broken(label: &'static str, detail: impl Into<String>, fix: impl Into<String>) -> Self {
            Self {
                label,
                verdict: Verdict::Broken,
                detail: detail.into(),
                fix: Some(fix.into()),
            }
        }

        fn failed(&self) -> bool {
            matches!(self.verdict, Verdict::Broken)
        }

        /// The worst verdict wins when several firewalls are active at once.
        fn rank(&self) -> u8 {
            match self.verdict {
                Verdict::Good => 0,
                Verdict::Doubtful => 1,
                Verdict::Broken => 2,
            }
        }

        fn print(&self) {
            let tag = match self.verdict {
                Verdict::Good => "[OK]",
                Verdict::Doubtful => "[WARN]",
                Verdict::Broken => "[FAIL]",
            };
            println!("{tag:<6} {}: {}", self.label, self.detail);
            if let Some(fix) = &self.fix {
                println!("       Fix: {fix}");
            }
        }
    }

    /// A missing tool is itself a diagnosis, so `None` is never an error.
    fn output(program: &str, args: &[&str]) -> Option<Output> {
        Command::new(program).args(args).output().ok()
    }

    fn plain(out: &Output) -> String {
        String::from_utf8_lossy(&out.stdout).trim().to_owned()
    }

    /// Whether a system unit is running; querying needs no privileges.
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
            (true, true) => Check::good(label, "active (running)"),
            (true, false) => match output("systemctl", &["--user", "is-active", "omamic"]) {
                // The socket probe can lose a race with a starting daemon.
                Some(out) if plain(&out) == "active" => Check::good(label, "active (running)"),
                _ => Check::broken(
                    label,
                    "installed but not running",
                    "systemctl --user enable --now omamic",
                ),
            },
            (false, true) => Check::doubtful(
                label,
                "running in the foreground; it stops when this terminal closes",
                "systemctl --user enable --now omamic",
            ),
            (false, false) => Check::broken(
                label,
                "not installed",
                "follow https://m4marvin.github.io/omamic/install.html",
            ),
        }
    }

    fn audio() -> Check {
        let label = "audio backend";
        let Some(info) = output("pactl", &["info"]) else {
            return Check::broken(
                label,
                "pactl is missing; no sound server can be reached",
                "sudo pacman -S --needed pipewire-pulse libpulse",
            );
        };
        if !info.status.success() {
            return Check::broken(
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
        // A PipeWire server reports itself as "PulseAudio (on PipeWire 1.2.7)".
        let backend = server.replace("PulseAudio (on ", "").replace(')', "");
        let microphone = output("pactl", &["list", "sources"]).is_some_and(|sources| {
            plain(&sources)
                .lines()
                .any(|line| line.trim().starts_with("Description: omamic Microphone"))
        });
        if microphone {
            Check::good(label, format!("{backend} (omamic Microphone ready)"))
        } else if crate::devices::daemon_running() {
            Check::broken(
                label,
                format!("{backend} is running but omamic Microphone is missing"),
                "systemctl --user restart omamic",
            )
        } else {
            Check::good(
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
                Check::good(
                    "firewall",
                    format!(
                        "none of ufw, firewalld or nftables is active; UDP {PORT} is reachable"
                    ),
                )
            })
    }

    fn ufw() -> Check {
        let label = "firewall";
        let port = PORT.to_string();
        // The rules file is root-only on many systems; readable or not, the
        // fix command is idempotent.
        match std::fs::read_to_string("/etc/ufw/user.rules") {
            Ok(rules) => {
                let allows = rules.lines().any(|line| {
                    line.contains(port.as_str()) && line.contains("udp") && line.contains("allow")
                });
                if allows {
                    Check::good(label, format!("ufw allows UDP {PORT}"))
                } else {
                    Check::broken(
                        label,
                        format!("UDP {PORT} appears blocked by ufw"),
                        format!("sudo ufw allow {PORT}"),
                    )
                }
            }
            Err(_) => Check::doubtful(
                label,
                format!("ufw is active but its rules are not readable; UDP {PORT} may be blocked"),
                format!("sudo ufw allow {PORT}"),
            ),
        }
    }

    fn firewalld() -> Check {
        let label = "firewall";
        let port = format!("{PORT}/udp");
        let fix = format!(
            "sudo firewall-cmd --permanent --add-port={port} && sudo firewall-cmd --reload"
        );
        match output("firewall-cmd", &["--query-port", &port]) {
            Some(out) if out.status.success() => {
                Check::good(label, format!("firewalld allows UDP {PORT}"))
            }
            Some(_) => Check::broken(
                label,
                format!("UDP {PORT} appears blocked by firewalld"),
                fix,
            ),
            None => Check::doubtful(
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
                    Check::good(label, format!("nftables accepts UDP {PORT}"))
                } else {
                    Check::broken(
                        label,
                        format!("UDP {PORT} appears blocked by nftables"),
                        fix,
                    )
                }
            }
            Some(_) => Check::doubtful(
                label,
                format!(
                    "nftables is active but its ruleset is not readable; UDP {PORT} may be blocked"
                ),
                format!("sudo nft list ruleset | grep -F {rule:?} || {fix}"),
            ),
            None => Check::doubtful(label, "nftables is active but nft is missing", fix),
        }
    }

    fn discovery() -> Check {
        let label = "mDNS discovery";
        if unit_active("avahi-daemon") {
            return Check::good(
                label,
                "avahi is running; omamic publishes _omamic._udp.local.",
            );
        }
        // omamic speaks mDNS itself and never needs avahi: the port being free
        // is as good as the port being served.
        match UdpSocket::bind(("0.0.0.0", 5353)) {
            Ok(socket) => {
                drop(socket);
                Check::good(
                    label,
                    "UDP 5353 is open; omamic publishes _omamic._udp.local. itself",
                )
            }
            Err(error) if error.kind() == ErrorKind::AddrInUse => {
                Check::good(label, "UDP 5353 is already serving mDNS")
            }
            Err(error) => Check::doubtful(
                label,
                format!("UDP 5353 is unavailable ({error}); phones may not discover this computer"),
                "pair by IP: enter this computer's address in the omamic app",
            ),
        }
    }
}

#[cfg(not(target_os = "linux"))]
pub fn run() -> Result<ExitCode, Box<dyn std::error::Error>> {
    println!("omamic doctor (v{})", env!("CARGO_PKG_VERSION"));
    println!("[WARN] doctor only diagnoses the Linux desktop setup.");
    Ok(ExitCode::SUCCESS)
}
