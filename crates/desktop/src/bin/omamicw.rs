#![cfg_attr(windows, windows_subsystem = "windows")]

fn main() -> std::io::Result<()> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let stderr = log().map_or_else(|_| std::process::Stdio::null(), Into::into);
        let mut child =
            std::process::Command::new(std::env::current_exe()?.with_file_name("omamic.exe"))
                .args(std::env::args_os().skip(1))
                .creation_flags(CREATE_NO_WINDOW)
                .stderr(stderr)
                .spawn()?;
        std::thread::sleep(std::time::Duration::from_millis(250));
        if let Some(status) = child.try_wait()?
            && !status.success()
        {
            return Err(std::io::Error::other(format!(
                "omamic exited early with {status}"
            )));
        }
    }
    Ok(())
}

#[cfg(windows)]
fn log() -> std::io::Result<std::fs::File> {
    let base = std::env::var_os("LOCALAPPDATA")
        .ok_or_else(|| std::io::Error::other("LOCALAPPDATA is not set"))?;
    let directory = std::path::PathBuf::from(base).join("omamic");
    std::fs::create_dir_all(&directory)?;
    let path = directory.join("omamic.log");
    if std::fs::metadata(&path).is_ok_and(|log| log.len() > 1 << 20)
        && std::fs::rename(&path, directory.join("omamic.old.log")).is_err()
    {
        return std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(directory.join("omamic.fallback.log"));
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
}
