#[cfg(target_os = "linux")]
mod linux;
#[cfg(windows)]
pub mod windows;

mod common;

use std::process::ExitCode;

pub fn run() -> Result<ExitCode, Box<dyn std::error::Error>> {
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
}
