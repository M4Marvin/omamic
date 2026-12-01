//! The I5 regression test: an idle-connected core is quiet. Pairs the core
//! with an in-memory desktop over the local transport (the engine tests'
//! fixture), lets the connection settle, then asserts that thirty idle
//! seconds move nothing: no view version, no engine ops, no shell effects.
//! Every phase of the boundary refactor lands behind this net.
//!
//! It lives in-crate rather than in `tests/` because it asserts on the
//! test-only `recorded()` op log, which an integration binary cannot see.
use super::{Effect, Event, UiCore};
use crate::SessionState;
use omamic_core::protocol::{Message, Record};
use omamic_core::transport::{self, Control};
use std::time::Duration;

/// The pending effects, pulled without blocking.
fn drain(core: &UiCore) -> Vec<Effect> {
    let mut effects = Vec::new();
    while let Some(batch) = core.try_batch() {
        effects.extend(batch.effects);
    }
    effects
}

/// Answers every control request the same way, so an idle session has
/// nothing to change: idle status, nothing running, ownership constant.
async fn answer(incoming: quinn::Incoming) -> transport::Result<()> {
    let connection = incoming.await?;
    let mut control = Control::new(connection.accept_bi().await?);
    loop {
        let request = control.read().await?;
        let reply = match request.message {
            Message::GetState {} => Message::Status {
                revision: 0,
                running: [None, None],
            },
            Message::GetOwnership {} => Message::Ownership {
                generation: 0,
                owner: None,
                owned: false,
            },
            Message::Capabilities { .. } => Message::Capabilities { desktop: None },
            _ => Message::Status {
                revision: 0,
                running: [None, None],
            },
        };
        control
            .write(&Record::new(request.request_id, reply))
            .await?;
    }
}

/// Serves the desktop side forever; returns the certificate to pin and the
/// address to dial.
async fn desktop() -> (Vec<u8>, std::net::SocketAddr) {
    let desktop = rcgen::generate_simple_self_signed(vec!["omamic.local".into()]).unwrap();
    let server = transport::server_endpoint(
        transport::server(
            desktop.cert.der().to_vec(),
            desktop.signing_key.serialize_der(),
        )
        .unwrap(),
        "127.0.0.1:0".parse().unwrap(),
    )
    .unwrap();
    let address = server.local_addr().unwrap();
    tokio::spawn(async move {
        while let Some(incoming) = server.accept().await {
            tokio::spawn(answer(incoming));
        }
    });
    (desktop.cert.der().to_vec(), address)
}

#[tokio::test]
async fn an_idle_connected_core_is_quiet() {
    let (certificate, endpoint) = desktop().await;
    let stored = crate::registry_remember(
        crate::registry_create().unwrap(),
        "Studio".into(),
        certificate,
        endpoint,
    )
    .unwrap();

    let core = UiCore::new();
    core.process(Event::IdentityLoaded {
        stored: Some(stored),
    });
    core.process(Event::Connect);

    // The connection answers within seconds; assert rather than wait forever.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while core.view().state != SessionState::Authenticated {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the core never connected: state {:?}",
            core.view().state
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Let the connect's own statuses and the first ownership poll settle:
    // the baseline starts once the core has gone quiet, not mid-handshake.
    tokio::time::sleep(Duration::from_secs(3)).await;

    // The connect's own effects are pulled; the baseline is a quiet core.
    drain(&core);
    let version = core.view().version;
    let ops = core.recorded().len();
    tokio::time::sleep(Duration::from_secs(30)).await;

    assert_eq!(core.view().version, version, "the idle view version moved");
    assert_eq!(
        core.recorded().len(),
        ops,
        "the idle core gained engine ops"
    );
    assert!(drain(&core).is_empty(), "the idle core queued effects");
    core.shutdown();
}
