mod approval;
mod audio;
mod cli;
mod coordinator;
mod devices;
mod discovery;
mod doctor;
mod identity;
mod log;
mod media_pump;
#[cfg(target_os = "linux")]
mod notification;
mod pairing;
mod persistence;
mod platform;
#[cfg(target_os = "linux")]
mod power;
mod server;
mod settings;
mod stream;
mod ui_state;
mod update_check;
#[cfg(target_os = "windows")]
mod windows;

fn main() -> std::process::ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            log::error!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}

fn run() -> Result<std::process::ExitCode, Box<dyn std::error::Error>> {
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| {
            arg.into_string()
                .map_err(|_| "Arguments must be valid Unicode")
        })
        .collect::<Result<Vec<_>, _>>()?;
    // COM starts omamic this way when a pairing notification outlives the
    // daemon; that request is already gone.
    #[cfg(windows)]
    if args.first().is_some_and(|arg| arg == "-ToastActivated") {
        return Ok(std::process::ExitCode::SUCCESS);
    }
    match cli::parse(args)? {
        cli::Command::Help => {
            println!("{}", cli::HELP);
        }
        cli::Command::Devices => devices::list()?,
        cli::Command::Forget(phone) => devices::forget(&phone)?,
        cli::Command::ForgetAll => devices::forget_all()?,
        cli::Command::Version => {
            println!("omamic {}", env!("CARGO_PKG_VERSION"));
        }
        // Doctor owns its exit code: a failed check is a failed command.
        cli::Command::Doctor => return doctor::run(),
        cli::Command::Run {
            tone,
            route,
            trusted,
        } => audio::run(tone, route, trusted)?,
    }
    Ok(std::process::ExitCode::SUCCESS)
}
