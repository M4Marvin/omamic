use std::ffi::OsStr;
use std::os::linux::net::SocketAddrExt;
use std::os::unix::net::{SocketAddr, UnixDatagram};
use std::path::Path;
use std::time::Duration;

fn socket_addr(socket_path: &OsStr) -> std::io::Result<Option<SocketAddr>> {
    let bytes = socket_path.as_encoded_bytes();
    if bytes.is_empty() {
        return Ok(None);
    }
    if let Some(name) = bytes.strip_prefix(b"@") {
        if name.is_empty() {
            return Ok(None);
        }
        return SocketAddr::from_abstract_name(name).map(Some);
    }
    SocketAddr::from_pathname(Path::new(socket_path)).map(Some)
}

fn send_to_socket(socket_path: Option<&OsStr>, payload: &str) -> std::io::Result<()> {
    let Some(socket_path) = socket_path else {
        return Ok(());
    };
    let Some(addr) = socket_addr(socket_path)? else {
        return Ok(());
    };
    let socket = UnixDatagram::unbound()?;
    socket.send_to_addr(payload.as_bytes(), &addr)?;
    Ok(())
}

fn send_notification(payload: &str) {
    let socket_path = std::env::var_os("NOTIFY_SOCKET");
    if let Err(error) = send_to_socket(socket_path.as_deref(), payload) {
        crate::log::debug!("sd_notify failed: {error}");
    }
}

pub fn notify_ready(status: &str) {
    let payload = format!("READY=1\nSTATUS={status}\n");
    send_notification(&payload);
}

pub fn notify_stopping() {
    send_notification("STOPPING=1\n");
}

pub fn notify_watchdog() {
    send_notification("WATCHDOG=1\n");
}

fn parse_watchdog_interval(raw: Option<&str>) -> Option<Duration> {
    let usec: u64 = raw?.trim().parse().ok()?;
    if usec == 0 {
        return None;
    }
    let interval = Duration::from_micros(usec) / 2;
    (!interval.is_zero()).then_some(interval)
}

pub fn watchdog_interval() -> Option<Duration> {
    let raw = std::env::var("WATCHDOG_USEC").ok();
    parse_watchdog_interval(raw.as_deref())
}

pub fn spawn_watchdog_task() -> Option<tokio::task::JoinHandle<()>> {
    let interval = watchdog_interval()?;
    Some(tokio::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            ticker.tick().await;
            notify_watchdog();
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_socket_path(label: &str) -> std::path::PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        std::env::temp_dir().join(format!(
            "omamic-sd-notify-{label}-{}-{nonce}.sock",
            std::process::id()
        ))
    }

    #[test]
    fn sends_ready_watchdog_and_stopping_payloads_to_pathname_socket() {
        let path = temp_socket_path("pathname");
        let _ = std::fs::remove_file(&path);
        let receiver = UnixDatagram::bind(&path).expect("bind test notify socket");
        receiver
            .set_read_timeout(Some(Duration::from_secs(1)))
            .expect("set read timeout");

        let socket_os = path.as_os_str();
        send_to_socket(Some(socket_os), "READY=1\nSTATUS=listening\n").expect("send ready");
        let mut buf = [0u8; 256];
        let n = receiver.recv(&mut buf).expect("recv ready");
        assert_eq!(&buf[..n], b"READY=1\nSTATUS=listening\n");

        send_to_socket(Some(socket_os), "WATCHDOG=1\n").expect("send watchdog");
        let n = receiver.recv(&mut buf).expect("recv watchdog");
        assert_eq!(&buf[..n], b"WATCHDOG=1\n");

        send_to_socket(Some(socket_os), "STOPPING=1\n").expect("send stopping");
        let n = receiver.recv(&mut buf).expect("recv stopping");
        assert_eq!(&buf[..n], b"STOPPING=1\n");

        drop(receiver);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn sends_payload_to_abstract_namespace_socket() {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos();
        let name = format!("omamic-sd-notify-{}-{nonce}", std::process::id());
        let addr = SocketAddr::from_abstract_name(name.as_bytes()).expect("abstract addr");
        let receiver = UnixDatagram::bind_addr(&addr).expect("bind abstract socket");
        receiver
            .set_read_timeout(Some(Duration::from_secs(1)))
            .expect("set read timeout");

        let notify_value = OsString::from(format!("@{name}"));
        send_to_socket(Some(notify_value.as_os_str()), "READY=1\nSTATUS=ok\n")
            .expect("send to abstract socket");
        let mut buf = [0u8; 128];
        let n = receiver.recv(&mut buf).expect("recv abstract payload");
        assert_eq!(&buf[..n], b"READY=1\nSTATUS=ok\n");
    }

    #[test]
    fn unset_or_empty_socket_is_a_noop() {
        assert!(send_to_socket(None, "READY=1\nSTATUS=ok\n").is_ok());
        assert!(send_to_socket(Some(OsStr::new("")), "READY=1\nSTATUS=ok\n").is_ok());
        assert!(send_to_socket(Some(OsStr::new("@")), "READY=1\nSTATUS=ok\n").is_ok());
    }

    #[test]
    fn parse_watchdog_interval_halves_positive_usec_and_ignores_invalid() {
        assert_eq!(parse_watchdog_interval(None), None);
        assert_eq!(parse_watchdog_interval(Some("")), None);
        assert_eq!(parse_watchdog_interval(Some("0")), None);
        assert_eq!(parse_watchdog_interval(Some("-500")), None);
        assert_eq!(parse_watchdog_interval(Some("abc")), None);
        assert_eq!(
            parse_watchdog_interval(Some("10000000")),
            Some(Duration::from_secs(5))
        );
        assert_eq!(
            parse_watchdog_interval(Some("1")),
            Some(Duration::from_nanos(500))
        );
    }
}
