#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
pub mod windows;

mod common;

pub use crate::cli::DoctorOptions;
use std::io::Write;
use std::process::ExitCode;

pub fn run(opts: DoctorOptions) -> Result<ExitCode, Box<dyn std::error::Error>> {
    let result = {
        #[cfg(target_os = "linux")]
        {
            linux::run(opts)
        }
        #[cfg(windows)]
        {
            windows::run(opts)
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            let _ = (opts.soak, opts.fix);
            let report = common::DoctorReport::new(
                std::env::consts::OS,
                vec![common::Check::warn(
                    "platform",
                    "doctor only diagnoses Linux and Windows desktop setups",
                    "run omamic on Linux or Windows",
                )],
                None,
            );
            Ok(report.emit(opts.json))
        }
    };
    if opts.pause {
        eprint!("Press Enter to continue...");
        let _ = std::io::stderr().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
    }
    result
}
