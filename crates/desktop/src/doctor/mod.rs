#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
pub mod windows;

mod common;

use crate::cli::DoctorOptions;
use std::io::Write;
use std::process::ExitCode;

pub fn run(opts: DoctorOptions) -> Result<ExitCode, Box<dyn std::error::Error>> {
    // Phase 4 implements full --json, --soak, and --fix diagnostics.
    let _ = (opts.json, opts.soak, opts.fix);
    let result = {
        #[cfg(target_os = "linux")]
        {
            linux::run()
        }
        #[cfg(windows)]
        {
            windows::run()
        }
        #[cfg(not(any(target_os = "linux", windows)))]
        {
            println!("omamic doctor (v{})", env!("CARGO_PKG_VERSION"));
            println!("[WARN] doctor only diagnoses Linux and Windows desktop setups.");
            Ok(ExitCode::SUCCESS)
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
