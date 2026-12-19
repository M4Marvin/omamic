mod approval;
mod audio;
mod cli;
mod coordinator;
mod devices;
mod discovery;
mod doctor;
mod identity;
mod internal;
mod log;
mod media_pump;
mod network_ranker;
#[cfg(target_os = "linux")]
mod notification;
mod persistence;
mod platform;
#[cfg(target_os = "linux")]
mod power;
#[cfg(target_os = "linux")]
mod sd_notify;
mod server;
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
        cli::Command::Doctor(opts) => return doctor::run(opts),
        cli::Command::Status { json, watch } => devices::status(json, watch)?,
        cli::Command::Pair { timeout_secs } => devices::pair(timeout_secs)?,
        cli::Command::Stop => devices::stop()?,
        cli::Command::Reload => devices::reload()?,
        cli::Command::Internal(internal_cmd) => match internal_cmd {
            cli::InternalCommand::AudioSnapshot { out } => internal::audio_snapshot(&out)?,
            cli::InternalCommand::AudioRestore { input } => internal::audio_restore(&input)?,
            cli::InternalCommand::SetupVbcable { snapshot_restore } => {
                return internal::setup_vbcable(snapshot_restore);
            }
        },
        cli::Command::Run(opts) => audio::run(opts)?,
    }
    Ok(std::process::ExitCode::SUCCESS)
}
