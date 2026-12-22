use omamic_core::protocol::Route;
use std::net::IpAddr;
use std::path::PathBuf;

pub const DEFAULT_PAIR_TIMEOUT_SECS: u64 = 120;

pub const HELP: &str = "omamic — omamic background agent
  omamic [daemon|tray] [--mirror NAME|default] [--trusted|--untrusted] [--bind ADDR] [--default-priority N]
        run the agent; --mirror overrides the saved output,
        --trusted/--untrusted pairs phones without asking for one run,
        --bind overrides the QUIC listen/advertisement IP address,
        --default-priority sets the PipeWire virtual mic default priority
  omamic status [--json] [--watch]   show daemon status (NDJSON stream with --watch)
  omamic pair [--timeout SECS]       show terminal QR code and wait to pair (default 120s)
  omamic stop                        ask the running daemon to stop gracefully
  omamic reload                      reload network, mDNS, and audio state
  omamic devices                     list paired phones
  omamic doctor [--json] [--soak] [--fix] [--pause]
                                     check the desktop setup and print fixes
  omamic forget NAME|ID              unpair a phone
  omamic forget --all                unpair every phone
  omamic --version

Internal helpers (Windows installer/repair):
  omamic internal audio-snapshot --out PATH
  omamic internal audio-restore --in PATH
  omamic internal setup-vbcable [--snapshot-restore]

Phones pair by scanning the QR code from 'omamic pair' or tapping this computer in the omamic app, then allowing the prompt on this computer. With trusted mode on, they pair without the prompt.
USB transport note: USB Tethering / RNDIS is the Tier 1 wired UDP QUIC transport (~1-2 ms jitter). Raw 'adb reverse' only forwards TCP, not UDP QUIC (port 47165), so it cannot carry omamic audio.";

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunOptions {
    pub route: Option<Route>,
    pub trusted: Option<bool>,
    pub bind: Option<IpAddr>,
    pub default_priority: Option<i32>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DoctorOptions {
    pub json: bool,
    pub soak: bool,
    pub fix: bool,
    pub pause: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InternalCommand {
    AudioSnapshot { out: PathBuf },
    AudioRestore { input: PathBuf },
    SetupVbcable { snapshot_restore: bool },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Version,
    Doctor(DoctorOptions),
    Status { json: bool, watch: bool },
    Pair { timeout_secs: u64 },
    Stop,
    Reload,
    Devices,
    Forget(String),
    ForgetAll,
    Internal(InternalCommand),
    Run(RunOptions),
}

fn parse_doctor(args: &[String]) -> Result<Command, &'static str> {
    let mut opts = DoctorOptions::default();
    for arg in args {
        match arg.as_str() {
            "--json" => opts.json = true,
            "--soak" => opts.soak = true,
            "--fix" => opts.fix = true,
            "--pause" => opts.pause = true,
            _ => return Err("unknown doctor argument; see --help"),
        }
    }
    Ok(Command::Doctor(opts))
}

fn parse_status(args: &[String]) -> Result<Command, &'static str> {
    let mut json = false;
    let mut watch = false;
    for arg in args {
        match arg.as_str() {
            "--json" => json = true,
            "--watch" => watch = true,
            _ => return Err("unknown status argument; see --help"),
        }
    }
    Ok(Command::Status { json, watch })
}

fn parse_pair(args: &[String]) -> Result<Command, &'static str> {
    let mut timeout_secs: Option<u64> = None;
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--timeout" if timeout_secs.is_none() => {
                let raw = iter
                    .next()
                    .ok_or("--timeout requires a positive number of seconds")?;
                let parsed: u64 = raw
                    .parse()
                    .map_err(|_| "--timeout requires a positive number of seconds")?;
                if parsed == 0 {
                    return Err("--timeout requires a positive number of seconds");
                }
                timeout_secs = Some(parsed);
            }
            _ => return Err("unknown or conflicting pair argument; see --help"),
        }
    }
    Ok(Command::Pair {
        timeout_secs: timeout_secs.unwrap_or(DEFAULT_PAIR_TIMEOUT_SECS),
    })
}

fn parse_internal(args: &[String]) -> Result<Command, &'static str> {
    match args {
        [sub, flag, path] if sub == "audio-snapshot" && flag == "--out" && !path.is_empty() => {
            Ok(Command::Internal(InternalCommand::AudioSnapshot {
                out: PathBuf::from(path),
            }))
        }
        [sub, flag, path] if sub == "audio-restore" && flag == "--in" && !path.is_empty() => {
            Ok(Command::Internal(InternalCommand::AudioRestore {
                input: PathBuf::from(path),
            }))
        }
        [sub] if sub == "setup-vbcable" => Ok(Command::Internal(InternalCommand::SetupVbcable {
            snapshot_restore: false,
        })),
        [sub, flag] if sub == "setup-vbcable" && flag == "--snapshot-restore" => {
            Ok(Command::Internal(InternalCommand::SetupVbcable {
                snapshot_restore: true,
            }))
        }
        _ => Err("invalid internal subcommand; see --help"),
    }
}

pub fn parse(args: Vec<String>) -> Result<Command, &'static str> {
    match args.as_slice() {
        [only] if matches!(only.as_str(), "--help" | "-h") => return Ok(Command::Help),
        [only] if matches!(only.as_str(), "--version" | "-V") => return Ok(Command::Version),
        [only] if only == "devices" => return Ok(Command::Devices),
        [only] if only == "stop" => return Ok(Command::Stop),
        [only] if only == "reload" => return Ok(Command::Reload),
        [command, rest @ ..] if command == "doctor" => return parse_doctor(rest),
        [command, rest @ ..] if command == "status" => return parse_status(rest),
        [command, rest @ ..] if command == "pair" => return parse_pair(rest),
        [command, rest @ ..] if command == "internal" => return parse_internal(rest),
        [command, all] if command == "forget" && all == "--all" => return Ok(Command::ForgetAll),
        [command, phone] if command == "forget" && !phone.is_empty() => {
            return Ok(Command::Forget(phone.clone()));
        }
        _ => {}
    }
    let mut args = args.into_iter().peekable();
    if args
        .peek()
        .is_some_and(|arg| matches!(arg.as_str(), "daemon" | "tray"))
    {
        args.next();
    }
    let mut opts = RunOptions::default();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mirror" if opts.route.is_none() => {
                let name = args
                    .next()
                    .filter(|n| !n.starts_with('-') && !n.is_empty())
                    .ok_or("--mirror requires a stable name or default")?;
                opts.route = Some(Route::Mirror {
                    name: (name != "default").then_some(name),
                });
            }
            "--trusted" if opts.trusted.is_none() => opts.trusted = Some(true),
            "--untrusted" if opts.trusted.is_none() => opts.trusted = Some(false),
            "--bind" if opts.bind.is_none() => {
                let raw = args
                    .next()
                    .filter(|n| !n.is_empty())
                    .ok_or("--bind requires an IP address")?;
                let ip: IpAddr = raw
                    .parse()
                    .map_err(|_| "--bind requires a valid IPv4 address")?;
                if ip.is_ipv6() {
                    return Err(
                        "--bind requires an IPv4 address; pairing URI and omamic/3 QUIC transport do not support IPv6",
                    );
                }
                opts.bind = Some(ip);
            }
            "--default-priority" if opts.default_priority.is_none() => {
                let raw = args
                    .next()
                    .filter(|n| !n.is_empty())
                    .ok_or("--default-priority requires an integer value")?;
                let priority: i32 = raw
                    .parse()
                    .map_err(|_| "--default-priority requires a valid integer")?;
                opts.default_priority = Some(priority);
            }
            "--first-run" => {}
            _ => return Err("unknown or conflicting agent argument; see --help"),
        }
    }
    Ok(Command::Run(opts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use omamic_core::protocol::Route;

    fn parse_args(args: &str) -> Result<Command, &'static str> {
        parse(args.split_whitespace().map(str::to_owned).collect())
    }

    #[test]
    fn runs_with_a_startup_route_or_without_one() {
        assert!(matches!(
            parse(vec![]),
            Ok(Command::Run(RunOptions {
                route: None,
                trusted: None,
                bind: None,
                default_priority: None,
            }))
        ));
        assert!(matches!(
            parse_args("--mirror default"),
            Ok(Command::Run(RunOptions {
                route: Some(Route::Mirror { name: None }),
                ..
            }))
        ));
        assert!(matches!(
            parse_args("--mirror studio-headphones"),
            Ok(Command::Run(RunOptions {
                route: Some(Route::Mirror { name: Some(name) }),
                ..
            })) if name == "studio-headphones"
        ));
        assert!(matches!(
            parse_args("daemon --bind 192.168.1.50 --default-priority 2000 --first-run"),
            Ok(Command::Run(RunOptions {
                route: None,
                trusted: None,
                bind: Some(ip),
                default_priority: Some(2000),
            })) if ip == "192.168.1.50".parse::<IpAddr>().unwrap()
        ));
        assert!(matches!(
            parse_args("tray --trusted --default-priority -5"),
            Ok(Command::Run(RunOptions {
                trusted: Some(true),
                default_priority: Some(-5),
                ..
            }))
        ));
        assert!(parse_args("--test-tone").is_err());
        assert!(parse_args("--bind not-an-ip").is_err());
        assert!(parse_args("--bind ::1").is_err());
        assert!(parse_args("--bind 127.0.0.1 --bind 127.0.0.2").is_err());
        assert!(parse_args("--default-priority nope").is_err());
    }

    #[test]
    fn trusted_mode_takes_one_override() {
        for (arg, expected) in [("--trusted", Some(true)), ("--untrusted", Some(false))] {
            assert!(
                matches!(
                    parse_args(arg),
                    Ok(Command::Run(RunOptions { trusted, .. })) if trusted == expected
                ),
                "{arg}"
            );
        }
        for args in ["--trusted --untrusted", "--untrusted --trusted"] {
            assert!(parse_args(args).is_err(), "{args}");
        }
    }

    #[test]
    fn rejects_incomplete_and_conflicting_route_flags() {
        for args in [
            "--mirror",
            "--mirror -invalid",
            "--mirror default --mirror speakers",
            "--help extra",
        ] {
            assert!(parse_args(args).is_err(), "{args}");
        }
    }

    #[test]
    fn each_command_takes_exactly_its_arguments() {
        assert!(matches!(parse_args("--help"), Ok(Command::Help)));
        assert!(matches!(parse_args("-h"), Ok(Command::Help)));
        assert!(matches!(parse_args("--version"), Ok(Command::Version)));
        assert!(parse_args("--version extra").is_err());
        assert!(matches!(
            parse_args("doctor"),
            Ok(Command::Doctor(DoctorOptions {
                json: false,
                soak: false,
                fix: false,
                pause: false,
            }))
        ));
        assert!(matches!(
            parse_args("doctor --json --soak --fix --pause"),
            Ok(Command::Doctor(DoctorOptions {
                json: true,
                soak: true,
                fix: true,
                pause: true,
            }))
        ));
        assert!(parse_args("doctor extra").is_err());
        assert!(matches!(
            parse_args("status"),
            Ok(Command::Status {
                json: false,
                watch: false
            })
        ));
        assert!(matches!(
            parse_args("status --json --watch"),
            Ok(Command::Status {
                json: true,
                watch: true
            })
        ));
        assert!(parse_args("status --bad").is_err());
        assert!(matches!(
            parse_args("pair"),
            Ok(Command::Pair { timeout_secs: 120 })
        ));
        assert!(matches!(
            parse_args("pair --timeout 45"),
            Ok(Command::Pair { timeout_secs: 45 })
        ));
        assert!(parse_args("pair --timeout 0").is_err());
        assert!(parse_args("pair --timeout").is_err());
        assert!(matches!(parse_args("stop"), Ok(Command::Stop)));
        assert!(parse_args("stop extra").is_err());
        assert!(matches!(parse_args("reload"), Ok(Command::Reload)));
        assert!(parse_args("reload extra").is_err());
        assert!(matches!(
            parse_args("internal audio-snapshot --out /tmp/a.json"),
            Ok(Command::Internal(InternalCommand::AudioSnapshot { out })) if out == std::path::Path::new("/tmp/a.json")
        ));
        assert!(matches!(
            parse_args("internal audio-restore --in /tmp/a.json"),
            Ok(Command::Internal(InternalCommand::AudioRestore { input })) if input == std::path::Path::new("/tmp/a.json")
        ));
        assert!(matches!(
            parse_args("internal setup-vbcable"),
            Ok(Command::Internal(InternalCommand::SetupVbcable {
                snapshot_restore: false
            }))
        ));
        assert!(matches!(
            parse_args("internal setup-vbcable --snapshot-restore"),
            Ok(Command::Internal(InternalCommand::SetupVbcable {
                snapshot_restore: true
            }))
        ));
        assert!(parse_args("internal bogus").is_err());
        assert!(matches!(parse_args("devices"), Ok(Command::Devices)));
        assert!(matches!(parse_args("forget Pixel"), Ok(Command::Forget(name)) if name == "Pixel"));
        assert!(matches!(parse_args("forget --all"), Ok(Command::ForgetAll)));
        assert!(parse_args("forget").is_err());
    }
}
