use omamic_core::protocol::Route;

pub const HELP: &str = "omamic — omamic background agent
  omamic [--mirror NAME|default] [--trusted|--untrusted]
        run the agent; --mirror overrides the saved output and
        --trusted/--untrusted pairs phones without asking, for one run
  omamic devices                   list paired phones
  omamic doctor                    check the desktop setup and print fixes
  omamic forget NAME|ID            unpair a phone
  omamic forget --all              unpair every phone
  omamic --version
Phones pair by tapping this computer in the omamic app, then allowing the prompt on this computer. With trusted mode on, they pair without the prompt.";

pub enum Command {
    Help,
    Version,
    Doctor,
    Devices,
    Forget(String),
    ForgetAll,
    Run {
        tone: bool,
        route: Option<Route>,
        trusted: Option<bool>,
    },
}

pub fn parse(args: Vec<String>) -> Result<Command, &'static str> {
    match args.as_slice() {
        [only] if matches!(only.as_str(), "--help" | "-h") => return Ok(Command::Help),
        [only] if matches!(only.as_str(), "--version" | "-V") => return Ok(Command::Version),
        [only] if only == "doctor" => return Ok(Command::Doctor),
        [only] if only == "devices" => return Ok(Command::Devices),
        [command, all] if command == "forget" && all == "--all" => return Ok(Command::ForgetAll),
        [command, phone] if command == "forget" && !phone.is_empty() => {
            return Ok(Command::Forget(phone.clone()));
        }
        _ => {}
    }
    let mut args = args.into_iter();
    let mut route = None;
    let mut trusted = None;
    #[cfg(feature = "test-tone")]
    let mut tone = false;
    #[cfg(not(feature = "test-tone"))]
    let tone = false;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--mirror" if route.is_none() => {
                let name = args
                    .next()
                    .filter(|n| !n.starts_with('-') && !n.is_empty())
                    .ok_or("--mirror requires a stable name or default")?;
                route = Some(Route::Mirror {
                    name: (name != "default").then_some(name),
                });
            }
            "--trusted" if trusted.is_none() => trusted = Some(true),
            "--untrusted" if trusted.is_none() => trusted = Some(false),
            "--first-run" => {}
            #[cfg(feature = "test-tone")]
            "--test-tone" if !tone => tone = true,
            _ => return Err("unknown or conflicting agent argument; see --help"),
        }
    }
    Ok(Command::Run {
        tone,
        route,
        trusted,
    })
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
            Ok(Command::Run {
                tone: false,
                route: None,
                trusted: None
            })
        ));
        assert!(matches!(
            parse_args("--mirror default"),
            Ok(Command::Run {
                route: Some(Route::Mirror { name: None }),
                ..
            })
        ));
        assert!(matches!(
            parse_args("--mirror studio-headphones"),
            Ok(Command::Run {
                route: Some(Route::Mirror { name: Some(name) }),
                ..
            }) if name == "studio-headphones"
        ));
        if cfg!(feature = "test-tone") {
            assert!(matches!(
                parse_args("--test-tone"),
                Ok(Command::Run { tone: true, .. })
            ));
        } else {
            assert!(parse_args("--test-tone").is_err());
        }
    }

    #[test]
    fn trusted_mode_takes_one_override() {
        for (arg, expected) in [("--trusted", Some(true)), ("--untrusted", Some(false))] {
            assert!(
                matches!(
                    parse_args(arg),
                    Ok(Command::Run { trusted, .. }) if trusted == expected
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
        assert!(matches!(parse_args("doctor"), Ok(Command::Doctor)));
        assert!(parse_args("doctor extra").is_err());
        assert!(matches!(parse_args("devices"), Ok(Command::Devices)));
        assert!(matches!(parse_args("forget Pixel"), Ok(Command::Forget(name)) if name == "Pixel"));
        assert!(matches!(parse_args("forget --all"), Ok(Command::ForgetAll)));
        assert!(parse_args("forget").is_err());
    }
}
