use crate::log::warning;

pub async fn welcome() {
    let marker = tokio::task::spawn_blocking(|| {
        let directory = crate::platform::directory()?;
        Ok::<_, std::io::Error>(directory.join("welcomed"))
    })
    .await;
    let marker = match marker {
        Ok(Ok(marker)) => marker,
        Ok(Err(error)) => return warning!("cannot record the omamic welcome: {error}"),
        Err(error) => return warning!("welcome marker task failed: {error}"),
    };
    let exists = {
        let marker = marker.clone();
        tokio::task::spawn_blocking(move || marker.exists()).await
    };
    match exists {
        Ok(true) => return,
        Ok(false) => {}
        Err(error) => return warning!("welcome marker task failed: {error}"),
    }
    if let Err(error) = notify().await {
        return warning!(
            "no desktop notification ({error}); open the omamic app on your phone and tap this computer"
        );
    }
    let written = tokio::task::spawn_blocking(move || std::fs::write(marker, b"")).await;
    match written {
        Ok(Ok(())) => {}
        Ok(Err(error)) => warning!("cannot record the omamic welcome: {error}"),
        Err(error) => warning!("welcome marker task failed: {error}"),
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
