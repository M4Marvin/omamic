use omamic_core::{
    media::{
        codec::Encoder,
        receiver::{CHUNK, Receiver},
    },
    protocol::*,
    session::{Session, Trust},
    transport::{self, Control, Result},
};
use std::{
    num::NonZeroU32,
    sync::{Arc, RwLock},
    time::Duration,
};

fn identity() -> (Vec<u8>, Vec<u8>) {
    let id = rcgen::generate_simple_self_signed(vec!["omamic.local".into()]).unwrap();
    (id.cert.der().to_vec(), id.signing_key.serialize_der())
}

/// A phone clock fast by two hours mints a certificate that starts in the
/// desktop's future; the handshake must survive the disagreement.
#[tokio::test(flavor = "current_thread")]
async fn phone_clock_drift_does_not_break_the_handshake() -> Result<()> {
    let mut phone = rcgen::CertificateParams::new(vec!["omamic.local".into()])?;
    phone.not_before = time::OffsetDateTime::now_utc() + time::Duration::hours(2);
    let key = rcgen::KeyPair::generate()?;
    let cert = phone.self_signed(&key)?;
    let (cert, key) = (cert.der().to_vec(), key.serialize_der());
    let (desktop_cert, desktop_key) = identity();
    let server = transport::server_endpoint_v3(
        transport::server_v3(desktop_cert.clone(), desktop_key)?,
        "127.0.0.1:0".parse()?,
    )?;
    let mut client = transport::client_endpoint_v3("127.0.0.1:0".parse()?)?;
    client.set_default_client_config(transport::client_v3(desktop_cert, cert, key)?);
    round_trip(server, &mut client).await
}

/// An expired pinned desktop certificate is still the pinned one; the
/// validity window must not break a reconnecting phone.
#[tokio::test(flavor = "current_thread")]
async fn expired_pinned_desktop_does_not_break_the_handshake() -> Result<()> {
    let mut desktop = rcgen::CertificateParams::new(vec!["omamic.local".into()])?;
    desktop.not_after = time::OffsetDateTime::now_utc() - time::Duration::hours(1);
    let key = rcgen::KeyPair::generate()?;
    let cert = desktop.self_signed(&key)?;
    let (desktop_cert, desktop_key) = (cert.der().to_vec(), key.serialize_der());
    let (phone, phone_key) = identity();
    let server = transport::server_endpoint_v3(
        transport::server_v3(desktop_cert.clone(), desktop_key)?,
        "127.0.0.1:0".parse()?,
    )?;
    let mut client = transport::client_endpoint_v3("127.0.0.1:0".parse()?)?;
    client.set_default_client_config(transport::client_v3(desktop_cert, phone, phone_key)?);
    round_trip(server, &mut client).await
}

/// Connects `client` to `server` and requires a datagram round trip. The
/// server verifies the client cert only after both sides' TLS is done, so a
/// rejection lands after connect() has already returned; a server that
/// rejected the certificate closes the connection first, and the echo never
/// comes.
async fn round_trip(server: quinn::Endpoint, client: &mut quinn::Endpoint) -> Result<()> {
    let echo = server.clone();
    let server_task = tokio::spawn(async move {
        let connection = echo
            .accept()
            .await
            .expect("the server accepts")
            .await
            .expect("the server completes the handshake");
        let frame = connection.read_datagram().await.expect("the server reads");
        let _ = connection.send_datagram(frame);
        // Dropping the connection closes it; hold it open until the client
        // confirms the echo arrived.
        let _ = connection.read_datagram().await;
    });
    let address = server.local_addr()?;
    let connection = tokio::time::timeout(Duration::from_secs(5), async {
        Ok::<_, transport::Error>(client.connect(address, "omamic.local")?.await?)
    })
    .await
    .expect("handshake must not time out")?;
    let _ = connection.send_datagram(b"ping".to_vec().into());
    let echoed = tokio::time::timeout(Duration::from_secs(2), connection.read_datagram())
        .await
        .expect("the server must verify us and echo before closing");
    assert_eq!(echoed.expect("the datagram round trip"), b"ping".to_vec());
    let _ = connection.send_datagram(b"bye".to_vec().into());
    drop(connection);
    server_task.await.expect("the server task");
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn callback_burst_yields_to_transport_without_dropping_frames() -> Result<()> {
    let (cert, key) = identity();
    let (phone, phone_key) = identity();
    let server = transport::server_endpoint_v3(
        transport::server_v3(cert.clone(), key)?,
        "127.0.0.1:0".parse()?,
    )?;
    let mut client = transport::client_endpoint_v3("127.0.0.1:0".parse()?)?;
    client.set_default_client_config(transport::client_v3(cert, phone, phone_key)?);
    let (incoming, outgoing) = tokio::join!(
        async { server.accept().await.unwrap().await },
        client.connect(server.local_addr()?, "omamic.local")?,
    );
    let incoming = incoming?;
    let outgoing = outgoing?;
    let receive = tokio::spawn(async move {
        let mut packets = Vec::with_capacity(5);
        for _ in 0..5 {
            packets.push(incoming.read_datagram().await?);
        }
        Ok::<_, quinn::ConnectionError>(packets)
    });
    let mut sender = transport::MediaSender::default();
    for sequence in 0..5u8 {
        assert!(
            sender.send(&outgoing, &[sequence; 256]).await?,
            "dropped burst frame {sequence}"
        );
    }
    let packets = tokio::time::timeout(Duration::from_secs(2), receive).await???;
    assert_eq!(packets.len(), 5);
    for (sequence, packet) in packets.iter().enumerate() {
        assert_eq!(packet.as_ref(), &[sequence as u8; 256]);
    }
    Ok(())
}
async fn connect(
    endpoint: &quinn::Endpoint,
    addr: std::net::SocketAddr,
) -> Result<(quinn::Connection, Control)> {
    let c = endpoint.connect(addr, "omamic.local")?.await?;
    let control = Control::new(c.open_bi().await?);
    Ok((c, control))
}
async fn rpc(control: &mut Control, id: u32, message: Message) -> Result<Message> {
    control.write(&Record::new(id, message)).await?;
    Ok(control.read().await?.message)
}

async fn open_session(control: &mut Control) -> Result<Message> {
    rpc(control, 1, Message::GetState {}).await
}

async fn control_pair() -> Result<(
    (quinn::Connection, Control),
    (
        quinn::Connection,
        tokio::task::JoinHandle<
            std::result::Result<(quinn::SendStream, quinn::RecvStream), quinn::ConnectionError>,
        >,
    ),
)> {
    let (cert, key) = identity();
    let (phone, phone_key) = identity();
    let server = transport::server_endpoint_v3(
        transport::server_v3(cert.clone(), key)?,
        "127.0.0.1:0".parse()?,
    )?;
    let mut client = transport::client_endpoint_v3("127.0.0.1:0".parse()?)?;
    client.set_default_client_config(transport::client_v3(cert, phone, phone_key)?);
    let addr = server.local_addr()?;
    let (incoming, outgoing) = tokio::join!(
        async { server.accept().await.unwrap().await },
        client.connect(addr, "omamic.local")?
    );
    let incoming = incoming?;
    let outgoing = outgoing?;
    let client_control = Control::new(outgoing.open_bi().await?);
    // An opened-but-idle stream is invisible to accept_bi until the first
    // data arrives, so accepting eagerly here deadlocks against the test's
    // first write. Spawn the accept; tests await it after writing.
    let incoming_for_accept = incoming.clone();
    let server_accept = tokio::spawn(async move { incoming_for_accept.accept_bi().await });
    Ok(((outgoing, client_control), (incoming, server_accept)))
}

#[tokio::test(flavor = "current_thread")]
async fn control_read_with_timeout_caps_after_first_byte() -> Result<()> {
    let ((_client_connection, mut client), (_server_connection, server_accept)) =
        control_pair().await?;
    client.send.write_all(&[0]).await?;
    let mut server_control = Control::new(server_accept.await??);
    let start = std::time::Instant::now();
    let result = server_control
        .read_with_timeout(Duration::from_millis(80))
        .await;
    assert!(result.is_err(), "stalled record must time out");
    assert!(
        start.elapsed() < Duration::from_millis(250),
        "took {:?}",
        start.elapsed()
    );
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn control_poisoned_after_bad_length_does_not_replay() -> Result<()> {
    let ((_client_connection, mut client), (_server_connection, server_accept)) =
        control_pair().await?;
    client.send.write_all(&u32::MAX.to_be_bytes()).await?;
    let mut server_control = Control::new(server_accept.await??);
    assert!(server_control.read().await.is_err());
    let error = server_control.read().await.unwrap_err();
    assert!(
        error.to_string().contains("poisoned"),
        "second read must fail as poisoned, got: {error}"
    );
    Ok(())
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn control_byte_trickle_times_out_and_poisons_paused() -> Result<()> {
    let ((_client_connection, mut client), (_server_connection, server_accept)) =
        control_pair().await?;
    client.send.write_all(&[0]).await?;
    let mut server_control = Control::new(server_accept.await??);
    let start = tokio::time::Instant::now();
    let error = server_control
        .read_with_timeout(Duration::from_millis(100))
        .await
        .unwrap_err();
    assert!(
        start.elapsed() < Duration::from_millis(250),
        "took {:?}",
        start.elapsed()
    );
    assert!(
        error.to_string().contains("timed out") || error.to_string().contains("elapsed"),
        "trickle timeout must be the cause, got: {error}"
    );
    client.send.write_all(&[0, 0, 1, b'x']).await?;
    let error = server_control.read().await.unwrap_err();
    assert!(
        error.to_string().contains("poisoned"),
        "read after trickle timeout must stay poisoned, got: {error}"
    );
    let error = server_control.write_frame(b"x").await.unwrap_err();
    assert!(
        error.to_string().contains("poisoned"),
        "write after trickle timeout must stay poisoned, got: {error}"
    );
    Ok(())
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn control_33rd_record_is_rate_rejected_paused() -> Result<()> {
    let ((_client_connection, mut client), (_server_connection, server_accept)) =
        control_pair().await?;
    for index in 0..33u8 {
        client.write_frame(&[index]).await?;
    }
    let mut server_control = Control::new(server_accept.await??);
    for index in 0..32u8 {
        let payload = server_control.read_frame().await?;
        assert_eq!(
            payload,
            vec![index],
            "record {index} must pass the rate limit"
        );
    }
    let error = server_control.read_frame().await.unwrap_err();
    assert!(
        error.to_string().contains("rate"),
        "33rd record in one window must be rate rejected, got: {error}"
    );
    let error = server_control.read_frame().await.unwrap_err();
    assert!(
        error.to_string().contains("poisoned"),
        "rate rejection must poison, got: {error}"
    );
    Ok(())
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn control_bad_length_poisons_paused() -> Result<()> {
    let ((_client_connection, mut client), (_server_connection, server_accept)) =
        control_pair().await?;
    client
        .send
        .write_all(&((MAX_CONTROL as u32 + 1).to_be_bytes()))
        .await?;
    let mut server_control = Control::new(server_accept.await??);
    let error = server_control.read().await.unwrap_err();
    assert!(
        error.to_string().contains("length"),
        "oversize length prefix must be rejected, got: {error}"
    );
    let error = server_control.read().await.unwrap_err();
    assert!(
        error.to_string().contains("poisoned"),
        "bad length must poison, got: {error}"
    );
    Ok(())
}

#[tokio::test(flavor = "current_thread", start_paused = true)]
async fn control_cancel_mid_record_resumes_paused() -> Result<()> {
    let ((_client_connection, mut client), (_server_connection, server_accept)) =
        control_pair().await?;
    client.send.write_all(&[0, 0, 0, 3, b'a']).await?;
    let mut server_control = Control::new(server_accept.await??);
    {
        let mut read_future = Box::pin(server_control.read_frame());
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(30)) => {}
            result = &mut read_future => panic!("partial record completed early: {result:?}"),
        }
        drop(read_future);
    }
    client.send.write_all(b"bc").await?;
    let payload = server_control.read_frame().await?;
    assert_eq!(
        payload, b"abc",
        "bytes buffered before cancellation must survive the resume"
    );
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn control_rate_window_anchored_at_record_start() -> Result<()> {
    let ((_client_connection, mut client), (_server_connection, server_accept)) =
        control_pair().await?;
    client.send.write_all(&[0]).await?;
    let mut server_control = Control::new(server_accept.await??);
    let (tx, mut rx) = tokio::sync::mpsc::channel(64);
    tokio::spawn(async move {
        loop {
            let result = server_control.read_frame().await;
            let done = result.is_err();
            if tx.send(result).await.is_err() || done {
                break;
            }
        }
    });
    tokio::time::sleep(Duration::from_millis(500)).await;
    client.send.write_all(&[0, 0, 1, 1]).await?;
    let first = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("record 1 must complete")
        .expect("reader task must report record 1")?;
    assert_eq!(first, vec![1]);
    for index in 2..=32u8 {
        client.write_frame(&[index]).await?;
        let payload = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("record must complete")
            .expect("reader task must report")?;
        assert_eq!(payload, vec![index]);
    }
    client.send.write_all(&[0]).await?;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let _ = client.send.write_all(&[0, 0, 1, 33]).await;
    let thirty_third = tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("record 33 must be decided")
        .expect("reader task must report record 33");
    let error = thirty_third.unwrap_err();
    assert!(
        error.to_string().contains("rate"),
        "33rd record by first byte must be rejected, got: {error}"
    );
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn secure_duplex_pairing_pinning_and_busy() -> Result<()> {
    tokio::time::timeout(Duration::from_secs(15), exercise()).await?
}
const MIC: Config = Config {
    stream: Stream::Mic,
    epoch: NonZeroU32::MIN,
};
const PLAYBACK: Config = Config {
    stream: Stream::Playback,
    epoch: NonZeroU32::MIN,
};

/// Ends a connection with `code`, after the phone has read it.
async fn refuse(control: &mut Control, code: Code) -> Result<()> {
    control
        .write(&Record::new(1, Message::Error { code }))
        .await?;
    control.send.finish()?;
    let _ = control.send.stopped().await;
    Ok(())
}

/// Serves one phone at a time: strangers are unauthorized and a second
/// trusted phone is busy.
fn listen(
    server: quinn::Endpoint,
    trust: Arc<RwLock<Trust>>,
    session: Arc<tokio::sync::Mutex<Session>>,
) -> tokio::task::JoinHandle<()> {
    let occupied = Arc::new(tokio::sync::Mutex::new(false));
    tokio::spawn(async move {
        let mut workers = tokio::task::JoinSet::new();
        while let Some(incoming) = server.accept().await {
            while let Some(res) = workers.try_join_next() {
                res.expect("worker panicked");
            }
            if workers.len() >= 4 {
                incoming.refuse();
                continue;
            }
            let (session, trust, occupied) = (session.clone(), trust.clone(), occupied.clone());
            workers.spawn(async move {
                let Ok(Ok(c)) = tokio::time::timeout(Duration::from_secs(3), incoming).await else {
                    return;
                };
                let result = async {
                    let mut control = Control::new(c.accept_bi().await?);
                    let request = control.read().await?;
                    assert!(matches!(request.message, Message::GetState {}));
                    let cert = transport::peer_certificate(&c)?;
                    if !trust.read().unwrap().contains(&cert) {
                        return refuse(&mut control, Code::Unauthorized).await;
                    }
                    if std::mem::replace(&mut *occupied.lock().await, true) {
                        return refuse(&mut control, Code::Busy).await;
                    }
                    let result = serve(&c, &mut control, &session).await;
                    *occupied.lock().await = false;
                    *session.lock().await = Session::new(0);
                    result
                }
                .await;
                if result.is_err() {
                    c.close(1u8.into(), b"fixture error");
                }
            });
            while let Some(res) = workers.try_join_next() {
                res.expect("worker panicked");
            }
        }
        workers.shutdown().await;
    })
}

fn phone_client(desktop: &[u8], phone: Vec<u8>, key: Vec<u8>) -> Result<quinn::Endpoint> {
    let mut endpoint = transport::client_endpoint_v3("127.0.0.1:0".parse()?)?;
    endpoint.set_default_client_config(transport::client_v3(desktop.to_vec(), phone, key)?);
    Ok(endpoint)
}

/// Sends the phone's microphone for 2.2 s while it listens to the computer.
/// Returns the packets it received and the energy it rendered from them.
async fn duplex(c: &quinn::Connection) -> Result<(u32, f64)> {
    let mut encoder = Encoder::try_new(MIC)?;
    let mut sender = transport::MediaSender::default();
    let mut receiver = Receiver::try_new(PLAYBACK)?;
    let mut packet = [0; MAX_DATAGRAM];
    let mut chunk = [0.0; CHUNK * 2];
    let signal: [f32; FRAME] = std::array::from_fn(|i| (i as f32 * 0.13).sin() * 0.1);
    let start = tokio::time::Instant::now();
    let mut clock = tokio::time::interval(Duration::from_millis(10));
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let (mut received, mut energy) = (0, 0.0);
    for _ in 0..220 {
        loop {
            tokio::select! {
                _ = clock.tick() => break,
                packet = c.read_datagram() => {
                    receiver.push(&packet?, start.elapsed().as_secs_f64())?;
                    received += 1;
                }
            }
        }
        let size = encoder.encode(&signal, &mut packet, c.max_datagram_size().unwrap_or(0))?;
        sender.send(c, &packet[..size]).await?;
        for _ in 0..FRAME / CHUNK {
            receiver.render(start.elapsed().as_secs_f64(), &mut chunk)?;
            energy += chunk.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
        }
    }
    Ok((received, energy))
}

async fn exercise() -> Result<()> {
    let (cert, key) = identity();
    let (phone, phone_key) = identity();
    let trust = Arc::new(RwLock::new(
        Trust::default().approve(&phone, "Phone", 0, None).unwrap(),
    ));
    let server = transport::server_endpoint_v3(
        transport::server_v3(cert.clone(), key)?,
        "127.0.0.1:0".parse()?,
    )?;
    let addr = server.local_addr()?;
    let session = Arc::new(tokio::sync::Mutex::new(Session::new(0)));
    let accept = listen(server.clone(), trust.clone(), session);
    let client = phone_client(&cert, phone.clone(), phone_key)?;
    let (c, mut control) = connect(&client, addr).await?;
    assert!(matches!(
        open_session(&mut control).await?,
        Message::Status { .. }
    ));
    assert!(trust.read().unwrap().contains(&phone));
    let (stranger, stranger_key) = identity();
    let stranger_client = phone_client(&cert, stranger, stranger_key)?;
    let (_stranger_connection, mut stranger_control) = connect(&stranger_client, addr).await?;
    assert!(matches!(
        open_session(&mut stranger_control).await?,
        Message::Error {
            code: Code::Unauthorized
        }
    ));
    let routes = rpc(&mut control, 3, Message::Capabilities { desktop: None }).await?;
    assert!(matches!(routes, Message::Capabilities { desktop: None }));
    let (second, mut second_control) = connect(&client, addr).await?;
    assert!(matches!(
        open_session(&mut second_control).await?,
        Message::Error { code: Code::Busy }
    ));
    second.close(0u8.into(), b"done");
    for config in [MIC, PLAYBACK] {
        let started = rpc(&mut control, 4, Message::Start(config)).await?;
        assert!(
            matches!(started, Message::Status { running, .. } if running[config.index()] == Some(config))
        );
    }
    let (received, energy) = duplex(&c).await?;
    assert!(
        received > 180 && energy > 10.0,
        "{received} packets, energy {energy}"
    );
    let stop = Message::Stop {
        stream: Stream::Mic,
    };
    assert!(matches!(
        rpc(&mut control, 5, stop).await?,
        Message::Status { .. }
    ));
    c.close(0u8.into(), b"done");
    server.close(0u8.into(), b"done");
    accept.abort();
    Ok(())
}

async fn serve(
    c: &quinn::Connection,
    control: &mut Control,
    session: &tokio::sync::Mutex<Session>,
) -> Result<()> {
    control
        .write(&Record::new(
            1,
            Message::Status {
                revision: 0,
                running: [None; 2],
            },
        ))
        .await?;
    let mut receiver = Receiver::try_new(MIC)?;
    let mut encoder = Encoder::try_new(PLAYBACK)?;
    let mut sender = transport::MediaSender::default();
    let signal: [f32; FRAME * 2] = std::array::from_fn(|i| (i as f32 * 0.07).sin() * 0.1);
    let mut packet = [0; MAX_DATAGRAM];
    let mut out = [0.0; CHUNK];
    let mut energy = 0.0;
    let start = tokio::time::Instant::now();
    let mut clock = tokio::time::interval(Duration::from_millis(10));
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            request = control.read() => {
                let request = request?;
                let mut owner = session.lock().await;
                let message = match request.message {
                    Message::Capabilities { .. } => Message::Capabilities { desktop: None },
                    Message::Start(config) => { owner.start(config).map_err(|_| "start")?; Message::Status { revision:0,running:owner.running } }
                    Message::Stop { stream } => {
                        assert!(energy > 10.0); owner.stop(stream);
                        receiver.clear(); Message::Status { revision:0,running:owner.running }
                    }
                    _ => Message::Error { code:Code::Unsupported },
                };
                drop(owner); control.write(&Record::new(request.request_id,message)).await?;
            }
            packet = c.read_datagram() => {
                let packet = packet?;
                if session.lock().await.running[0].is_some() { receiver.push(&packet,start.elapsed().as_secs_f64())?; }
            }
            _ = clock.tick() => {
                let owner = session.lock().await;
                if owner.running[0].is_some() {
                    for _ in 0..FRAME / CHUNK {
                        receiver.render(start.elapsed().as_secs_f64(), &mut out)?;
                        energy += out.iter().map(|v| (*v as f64).powi(2)).sum::<f64>();
                    }
                }
                if owner.running[1].is_some() {
                    let size = encoder.encode(&signal,&mut packet,c.max_datagram_size().unwrap_or(0))?;
                    sender.send(c,&packet[..size]).await?;
                }
            }
        }
    }
}

#[test]
fn protocol_alpn_is_the_wire_alpn() {
    assert_eq!(omamic_core::protocol::ALPN, omamic_state::wire::ALPN);
}

#[tokio::test(flavor = "current_thread")]
async fn control_clean_fin_at_record_boundary_is_closed() -> Result<()> {
    let ((_client_connection, mut client), (_server_connection, server_accept)) =
        control_pair().await?;
    client.write_frame(b"ok").await?;
    client.send.finish()?;
    let mut server = Control::new(server_accept.await??);
    assert_eq!(server.read_frame().await?, b"ok");
    let error = server.read_frame().await.unwrap_err();
    assert_eq!(
        error.downcast_ref::<transport::ControlError>(),
        Some(&transport::ControlError::Closed)
    );
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn control_truncated_prefix_is_truncated_not_closed() -> Result<()> {
    let ((_client_connection, mut client), (_server_connection, server_accept)) =
        control_pair().await?;
    client.send.write_all(&[0u8, 0]).await?;
    client.send.finish()?;
    let mut server = Control::new(server_accept.await??);
    let error = server.read_frame().await.unwrap_err();
    assert_eq!(
        error.downcast_ref::<transport::ControlError>(),
        Some(&transport::ControlError::Truncated)
    );
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn control_truncated_payload_is_truncated_not_closed() -> Result<()> {
    let ((_client_connection, mut client), (_server_connection, server_accept)) =
        control_pair().await?;
    let mut bytes = 10u32.to_be_bytes().to_vec();
    bytes.extend_from_slice(&[1, 2, 3, 4]);
    client.send.write_all(&bytes).await?;
    client.send.finish()?;
    let mut server = Control::new(server_accept.await??);
    let error = server.read_frame().await.unwrap_err();
    assert_eq!(
        error.downcast_ref::<transport::ControlError>(),
        Some(&transport::ControlError::Truncated)
    );
    Ok(())
}
