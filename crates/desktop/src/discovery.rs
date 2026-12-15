use mdns_sd::{ServiceDaemon, ServiceInfo};

pub struct Publisher(Option<ServiceDaemon>);

fn service_info(name: &str, id: &str, port: u16) -> omamic_core::transport::Result<ServiceInfo> {
    let host = format!(
        "{}.",
        omamic_core::protocol::mdns_host(id).ok_or("device id")?
    );
    let version = omamic_state::wire::VERSION.to_string();
    let info = ServiceInfo::new(
        "_omamic._udp.local.",
        name,
        &host,
        "",
        port,
        &[("v", version.as_str()), ("id", id)][..],
    )?
    .enable_addr_auto();
    Ok(info)
}

impl Publisher {
    /// Blocking constructor for setup before the async runtime starts.
    pub fn try_new(name: &str, id: &str, port: u16) -> omamic_core::transport::Result<Self> {
        if std::env::var_os("OMAMIC_DISABLE_DISCOVERY").is_some() {
            return Ok(Self(None));
        }
        let info = service_info(name, id, port)?;
        let daemon = ServiceDaemon::new()?;
        if let Err(error) = daemon.register(info) {
            let _ = daemon.shutdown();
            return Err(error.into());
        }
        Ok(Self(Some(daemon)))
    }

    /// Creates and registers the mDNS service on the blocking pool. Async
    /// callers must use this instead of try_new on a current-thread runtime.
    pub async fn start(name: &str, id: &str, port: u16) -> omamic_core::transport::Result<Self> {
        let name = name.to_owned();
        let id = id.to_owned();
        tokio::task::spawn_blocking(move || Self::try_new(&name, &id, port)).await?
    }
}
impl Drop for Publisher {
    fn drop(&mut self) {
        if let Some(daemon) = &self.0 {
            let _ = daemon.shutdown();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advertised_txt_version_is_v3() {
        let id = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let info = service_info("Studio", id, 47165).expect("service info");
        assert_eq!(info.get_property_val_str("v"), Some("3"));
    }
}
