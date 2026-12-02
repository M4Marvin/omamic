use mdns_sd::{ServiceDaemon, ServiceInfo};

pub struct Publisher(Option<ServiceDaemon>);
impl Publisher {
    /// Blocking constructor for setup before the async runtime starts.
    pub fn try_new(name: &str, id: &str, port: u16) -> omamic_core::transport::Result<Self> {
        if std::env::var_os("OMAMIC_DISABLE_DISCOVERY").is_some() {
            return Ok(Self(None));
        }
        let host = format!(
            "{}.",
            omamic_core::protocol::mdns_host(id).ok_or("device id")?
        );
        let info = ServiceInfo::new(
            "_omamic._udp.local.",
            name,
            &host,
            "",
            port,
            &[
                ("v", omamic_core::protocol::VERSION.to_string().as_str()),
                ("id", id),
            ][..],
        )?
        .enable_addr_auto();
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
