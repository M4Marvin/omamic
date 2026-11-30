//! The first-run welcome. A background service that starts silently after
//! install looks like nothing happened; the phone is where the UI lives, so
//! the welcome points there.

use crate::log::warning;

/// Sends the welcome notification on the first successful start. Never fails
/// the service: without a notification daemon the welcome is simply retried
/// on the next start, and only a shown welcome is recorded.
pub async fn welcome() {
    let marker = match crate::platform::directory() {
        Ok(directory) => directory.join("welcomed"),
        Err(error) => return warning!("cannot record the omamic welcome: {error}"),
    };
    if marker.exists() {
        return;
    }
    if let Err(error) = notify().await {
        return warning!(
            "no desktop notification ({error}); open the omamic app on your phone and tap this computer"
        );
    }
    if let Err(error) = std::fs::write(&marker, b"") {
        warning!("cannot record the omamic welcome: {error}");
    }
}

async fn notify() -> zbus::Result<()> {
    use std::collections::HashMap;

    use zbus::Variant;

    let connection = zbus::Connection::session().await?;
    let proxy = zbus::Proxy::new(
        &connection,
        "org.freedesktop.Notifications",
        "/org/freedesktop/Notifications",
        "org.freedesktop.Notifications",
    )
    .await?;
    // A normal, transient notification: it leaves on its own and never asks
    // for an answer the way a pairing prompt does.
    let hints: HashMap<&str, Variant> = HashMap::new();
    let actions: &[&str] = &[];
    let _: u32 = proxy
        .call(
            "Notify",
            &(
                "omamic",
                0u32,
                "audio-input-microphone",
                "omamic ready",
                "Open the app on your phone and tap this computer.",
                actions,
                hints,
                -1i32,
            ),
        )
        .await?;
    Ok(())
}
