#![cfg(target_os = "linux")]
use omamic_core::media::codec::{Decoder, payload_parts};
use omamic_core::protocol::{
    Config as CoreConfig, FRAME, Header, MAX_DATAGRAM, Stream as CoreStream,
};
use omamic_core::transport::{self, Control};
use omamic_state::{
    sas,
    types::{
        Code, DesktopRoutes, DeviceId, DisplayName, EndpointText, Epoch, Generation, ReqId,
        Revision, Route, Stream, Suppression, VoiceSettings,
    },
    wire::{
        ClientMessage, ClientRecord, PairFinalOutcome, RunningStreams, ServerPush, ServerRecord,
        ServerReply,
    },
};
use std::{
    fs,
    io::Write,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};

struct Fixture {
    children: Vec<Child>,
    daemon_input: Option<std::process::ChildStdin>,
    prompts: Option<tokio::sync::mpsc::UnboundedReceiver<()>>,
    directory: std::path::PathBuf,
}
impl Drop for Fixture {
    fn drop(&mut self) {
        self.daemon_input = None;
        for child in self.children.iter_mut().rev() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Ok(entries) = fs::read_dir(&self.directory) {
            for entry in entries.flatten() {
                if entry.file_type().is_ok_and(|t| !t.is_dir()) {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        let state = self.directory.join("omamic");
        for file in ["identity.json", "settings.json", "trust.json", "agent.lock"] {
            let _ = fs::remove_file(state.join(file));
        }
        let _ = fs::remove_dir(state);
        let _ = fs::remove_dir(&self.directory);
    }
}
async fn read_record(control: &mut Control) -> ServerRecord {
    let payload = control.read_frame().await.unwrap();
    let mut framed = Vec::with_capacity(payload.len() + 4);
    framed.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    framed.extend_from_slice(&payload);
    omamic_state::wire::decode_server(&framed).unwrap()
}
async fn send(control: &mut Control, id: u32, message: ClientMessage) {
    let record = ClientRecord::new(ReqId::new(id).unwrap(), message);
    let framed = omamic_state::wire::encode_client(&record).unwrap();
    control.write_frame(&framed[4..]).await.unwrap();
}
async fn reply(control: &mut Control, id: u32) -> ServerReply {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        assert!(!remaining.is_zero(), "no reply to {id}");
        let record = tokio::time::timeout(remaining, read_record(control))
            .await
            .expect("reply in time");
        match record {
            ServerRecord::Reply { id: rid, message } => {
                assert_eq!(rid, ReqId::new(id).unwrap());
                return message;
            }
            ServerRecord::Push { .. } => continue,
        }
    }
}
async fn rpc(control: &mut Control, id: u32, message: ClientMessage) -> ServerReply {
    send(control, id, message).await;
    reply(control, id).await
}
async fn enroll(connection: &quinn::Connection, fixture: &mut Fixture) {
    let mut control = Control::new(connection.open_bi().await.unwrap());
    let id = DeviceId([42; 16]);
    let nonce = [5; 32];
    send(
        &mut control,
        1,
        ClientMessage::PairRequest {
            id,
            name: DisplayName::new("Test phone").unwrap(),
            commitment: sas::commitment(&nonce),
            token: None,
        },
    )
    .await;
    match reply(&mut control, 1).await {
        ServerReply::PairNonce { .. } => {}
        other => panic!("expected PairNonce, got {other:?}"),
    }
    send(&mut control, 2, ClientMessage::PairReveal { nonce }).await;
    let prompts = fixture.prompts.as_mut().expect("daemon stderr");
    tokio::time::timeout(Duration::from_secs(10), prompts.recv())
        .await
        .expect("pairing prompt")
        .expect("daemon stderr open");
    fixture
        .daemon_input
        .as_mut()
        .expect("daemon stdin")
        .write_all(b"y\n")
        .unwrap();
    fixture.daemon_input.as_mut().unwrap().flush().unwrap();
    match reply(&mut control, 2).await {
        ServerReply::PairAwaitingConfirm { id: seen } => assert_eq!(seen, id),
        other => panic!("expected PairAwaitingConfirm, got {other:?}"),
    }
    send(
        &mut control,
        3,
        ClientMessage::PairConfirm { id, accepted: true },
    )
    .await;
    match reply(&mut control, 3).await {
        ServerReply::PairFinal {
            id: seen,
            outcome: PairFinalOutcome::Committed,
        } => assert_eq!(seen, id),
        other => panic!("expected PairFinal Committed, got {other:?}"),
    }
}
fn watch_prompts(
    mut stderr: std::process::ChildStderr,
) -> tokio::sync::mpsc::UnboundedReceiver<()> {
    use std::io::Read;
    let (prompted, prompts) = tokio::sync::mpsc::unbounded_channel();
    std::thread::spawn(move || {
        let mut seen = String::new();
        let mut chunk = [0; 4096];
        while let Ok(read @ 1..) = stderr.read(&mut chunk) {
            let _ = std::io::stderr().write_all(&chunk[..read]);
            seen.push_str(&String::from_utf8_lossy(&chunk[..read]));
            while let Some(end) = seen.find("[y/N]") {
                seen.drain(..end + 5);
                let _ = prompted.send(());
            }
        }
    });
    prompts
}

fn capabilities() -> ClientMessage {
    ClientMessage::Capabilities {}
}
fn tool_available(program: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let found = std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| {
            dir.join(program)
                .metadata()
                .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
    });
    let required = std::env::var_os("OMAMIC_REQUIRE_AUDIO_TESTS")
        .is_some_and(|value| !value.is_empty())
        || std::env::var_os("CI").is_some();
    if !found && required {
        panic!("required audio test binary missing: {program}");
    }
    found
}

struct Agent {
    fixture: Fixture,
    daemon: usize,
    endpoint: quinn::Endpoint,
    address: std::net::SocketAddr,
    cert: Vec<u8>,
    directory: std::path::PathBuf,
    state: std::path::PathBuf,
}

enum Sound<'a> {
    PipeWire { config: &'a str, wireplumber: bool },
    Pulse { script: &'a str },
}

fn omamic(runtime: &std::path::Path, state: &std::path::Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_omamic"));
    command
        .env("OMAMIC_DISABLE_DISCOVERY", "1")
        .env("PATH", runtime)
        .env("XDG_STATE_HOME", state)
        .env("XDG_RUNTIME_DIR", runtime)
        .env("PIPEWIRE_RUNTIME_DIR", runtime)
        .env("HOME", runtime)
        .env("XDG_CONFIG_HOME", runtime)
        .env_remove("PULSE_SERVER")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DBUS_SESSION_BUS_ADDRESS");
    command
}

async fn exited(mut child: Child) -> std::process::Output {
    let deadline = Instant::now() + Duration::from_secs(10);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            panic!("omamic kept running");
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    child.wait_with_output().unwrap()
}

async fn wait_for(path: &std::path::Path, server: &str) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !path.exists() {
        assert!(Instant::now() < deadline, "private {server} did not start");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

async fn serve_sound(directory: &std::path::Path, sound: Sound<'_>) -> Vec<Child> {
    match sound {
        Sound::PipeWire {
            config: pipewire,
            wireplumber,
        } => {
            let config = directory.join("pipewire.conf");
            fs::write(&config, pipewire).unwrap();
            let mut children = vec![
                tool(directory, "pipewire")
                    .args(["-c", config.to_str().unwrap()])
                    .stdout(Stdio::null())
                    .spawn()
                    .unwrap(),
            ];
            wait_for(&directory.join("pipewire-0"), "PipeWire").await;
            if wireplumber {
                children.push(
                    tool(directory, "wireplumber")
                        .args(["-p", "policy"])
                        .env("XDG_STATE_HOME", directory)
                        .env("XDG_CONFIG_HOME", directory)
                        .env_remove("DBUS_SESSION_BUS_ADDRESS")
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                        .unwrap(),
                );
                tokio::time::sleep(Duration::from_millis(1500)).await;
            }
            children
        }
        Sound::Pulse { script } => {
            let config = directory.join("default.pa");
            fs::write(&config, script).unwrap();
            let pulseaudio = tool(directory, "pulseaudio")
                .args(["-n", "--daemonize=no", "--exit-idle-time=-1", "-F"])
                .arg(&config)
                .env("XDG_CONFIG_HOME", directory)
                .env_remove("DBUS_SESSION_BUS_ADDRESS")
                .env_remove("DISPLAY")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            wait_for(&directory.join("pulse/native"), "PulseAudio").await;
            vec![pulseaudio]
        }
    }
}

fn write_identity(state: &std::path::Path, address: std::net::SocketAddr) -> Vec<u8> {
    use std::os::unix::fs::PermissionsExt;
    let desktop = rcgen::generate_simple_self_signed(vec!["omamic.local".into()]).unwrap();
    let cert = desktop.cert.der().to_vec();
    fs::create_dir(state).unwrap();
    fs::set_permissions(state, fs::Permissions::from_mode(0o700)).unwrap();
    let identity = serde_json::json!({
        "certificate": cert,
        "private_key": desktop.signing_key.serialize_der(),
        "bind": address,
    });
    let path = state.join("identity.json");
    fs::write(&path, identity.to_string()).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
    cert
}

fn phone_endpoint(desktop: &[u8]) -> quinn::Endpoint {
    let phone = rcgen::generate_simple_self_signed(vec!["omamic.local".into()]).unwrap();
    let mut endpoint = transport::client_endpoint_v3("127.0.0.1:0".parse().unwrap()).unwrap();
    endpoint.set_default_client_config(
        transport::client_v3(
            desktop.to_vec(),
            phone.cert.der().to_vec(),
            phone.signing_key.serialize_der(),
        )
        .unwrap(),
    );
    endpoint
}
async fn start(name: &str, sound: Sound<'_>) -> Agent {
    let mut nonce = [0; 8];
    getrandom::fill(&mut nonce).unwrap();
    let directory =
        std::env::temp_dir().join(format!("omamic-{name}-{:016x}", u64::from_ne_bytes(nonce)));
    fs::create_dir(&directory).unwrap();
    let mut fixture = Fixture {
        children: serve_sound(&directory, sound).await,
        daemon_input: None,
        prompts: None,
        directory: directory.clone(),
    };
    let socket = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let address = socket.local_addr().unwrap();
    drop(socket);
    let state = directory.join("omamic");
    let cert = write_identity(&state, address);
    fixture.children.push(
        omamic(&directory, &directory)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let daemon = fixture.children.len() - 1;
    fixture.daemon_input = fixture.children[daemon].stdin.take();
    fixture.prompts = Some(watch_prompts(
        fixture.children[daemon].stderr.take().unwrap(),
    ));
    let endpoint = phone_endpoint(&cert);
    tokio::time::sleep(Duration::from_millis(250)).await;
    let pairing_connection = tokio::time::timeout(
        Duration::from_secs(5),
        endpoint.connect(address, "omamic.local").unwrap(),
    )
    .await
    .unwrap()
    .unwrap();
    enroll(&pairing_connection, &mut fixture).await;
    Agent {
        fixture,
        daemon,
        endpoint,
        address,
        cert,
        directory,
        state,
    }
}

fn mic(epoch: u32) -> Epoch {
    Epoch::new(epoch).unwrap()
}

fn playback(epoch: u32) -> Epoch {
    Epoch::new(epoch).unwrap()
}

fn chosen(name: &str) -> Route {
    Route::Mirror {
        name: Some(EndpointText::new(name).unwrap()),
    }
}

fn apply(expected_revision: u64, route: Route) -> ClientMessage {
    ClientMessage::ApplyRoute {
        expected_revision: Revision(expected_revision),
        route,
    }
}

fn acquire(expected_generation: Option<u64>) -> ClientMessage {
    ClientMessage::Acquire {
        expected_generation: expected_generation.map(Generation),
    }
}

fn stop(stream: Stream) -> ClientMessage {
    ClientMessage::Stop { stream }
}
async fn status(
    control: &mut Control,
    id: u32,
    message: ClientMessage,
) -> (Revision, RunningStreams) {
    match rpc(control, id, message).await {
        ServerReply::Status { revision, running } => (revision, running),
        other => panic!("expected a status, got {other:?}"),
    }
}

async fn refused(control: &mut Control, id: u32, message: ClientMessage) -> Code {
    match rpc(control, id, message).await {
        ServerReply::Error { code } => code,
        other => panic!("expected a refusal, got {other:?}"),
    }
}
async fn ownership(
    control: &mut Control,
    id: u32,
    message: ClientMessage,
) -> (u64, Option<String>, bool) {
    match rpc(control, id, message).await {
        ServerReply::Ownership(ownership) => (
            ownership.generation.0,
            ownership.owner_name().map(|name| name.to_string()),
            ownership.owned_by_self(),
        ),
        other => panic!("expected the ownership, got {other:?}"),
    }
}

async fn routes(control: &mut Control, id: u32) -> DesktopRoutes {
    match rpc(control, id, capabilities()).await {
        ServerReply::Capabilities {
            desktop: Some(desktop),
        } => desktop,
        other => panic!("expected the routes, got {other:?}"),
    }
}
async fn followed(control: &mut Control, resolved: Option<&str>) -> DesktopRoutes {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let record = tokio::time::timeout_at(deadline, read_record(control))
            .await
            .unwrap_or_else(|_| panic!("{resolved:?} was not followed"));
        let ServerRecord::Push {
            message: ServerPush::DesktopRoutes(desktop),
        } = record
        else {
            panic!("following the output stopped listening: {record:?}");
        };
        if desktop.resolved.as_deref() == resolved {
            return desktop;
        }
    }
}
fn tool(directory: &std::path::Path, program: &str) -> Command {
    let mut command = Command::new(program);
    command
        .env("XDG_RUNTIME_DIR", directory)
        .env("PIPEWIRE_RUNTIME_DIR", directory)
        .env("HOME", directory)
        .env_remove("PULSE_SERVER");
    command
}

fn run(directory: &std::path::Path, program: &str, args: &[&str]) -> String {
    let output = tool(directory, program).args(args).output().unwrap();
    assert!(output.status.success(), "{program} {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn set_default(directory: &std::path::Path, key: &str, name: &str) {
    let value = serde_json::json!({ "name": name }).to_string();
    let args = ["-n", "default", "0", key, &value, "Spa:String:JSON"];
    run(directory, "pw-metadata", &args);
}

async fn dial(endpoint: &quinn::Endpoint, address: std::net::SocketAddr) -> quinn::Connection {
    endpoint
        .connect(address, "omamic.local")
        .unwrap()
        .await
        .unwrap()
}

async fn connect(
    endpoint: &quinn::Endpoint,
    address: std::net::SocketAddr,
) -> (quinn::Connection, Control) {
    let connection = dial(endpoint, address).await;
    let control = Control::new(connection.open_bi().await.unwrap());
    (connection, control)
}

fn play_tone(player: &mut Child) {
    let mut tone = player.stdin.take().unwrap();
    std::thread::spawn(move || {
        let frame: Vec<u8> = (0..480)
            .flat_map(|_| [0.25f32.to_ne_bytes(), 0.25f32.to_ne_bytes()].concat())
            .collect();
        while tone.write_all(&frame).is_ok() {}
    });
}

fn play_tone_at(player: &mut Child, amplitude: f32, frequency: f32) {
    let mut tone = player.stdin.take().unwrap();
    std::thread::spawn(move || {
        let step = std::f32::consts::TAU * frequency / 48_000.0;
        let mut phase = 0.0f32;
        let mut frame = Vec::with_capacity(480 * 8);
        loop {
            frame.clear();
            for _ in 0..480 {
                let sample = amplitude * phase.sin();
                phase += step;
                if phase >= std::f32::consts::TAU {
                    phase -= std::f32::consts::TAU;
                }
                frame.extend_from_slice(&sample.to_ne_bytes());
                frame.extend_from_slice(&sample.to_ne_bytes());
            }
            if tone.write_all(&frame).is_err() {
                return;
            }
        }
    });
}

fn decoded_playback_rms(decoder: &mut Decoder, config: CoreConfig, packet: &[u8]) -> Option<f32> {
    let (header, payload) = Header::parse(packet, config, MAX_DATAGRAM).ok()?;
    let (primary, _) = payload_parts(payload, header.redundant).ok()?;
    let mut pcm = [0.0f32; FRAME * 2];
    decoder.decode(primary, &mut pcm).ok()?;
    let energy = pcm.iter().map(|sample| sample * sample).sum::<f32>();
    Some((energy / pcm.len() as f32).sqrt())
}

const ROUTES: &str = r#"
context.properties = { core.daemon = true core.name = pipewire-0 }
context.spa-libs = { support.* = support/libspa-support audio.convert.* = audioconvert/libspa-audioconvert }
context.modules = [
 { name = libpipewire-module-protocol-native }
 { name = libpipewire-module-client-node }
 { name = libpipewire-module-adapter }
 { name = libpipewire-module-metadata }
 { name = libpipewire-module-access args = { access.force = unrestricted } }
]
context.objects = [
 { factory = metadata args = { metadata.name = default } }
 { factory = adapter args = { factory.name = support.null-audio-sink node.name = test.output.two node.description = "Second physical output" media.class = Audio/Sink audio.position = [ FL FR ] device.id = 2 node.virtual = false } }
 { factory = adapter args = { factory.name = support.null-audio-sink node.name = test.output node.description = "Test physical output" media.class = Audio/Sink audio.position = [ FL FR ] device.id = 1 node.virtual = false } }
 { factory = adapter args = { factory.name = support.null-audio-sink node.name = test.virtual node.description = "Virtual output" media.class = Audio/Sink audio.position = [ FL FR ] node.virtual = true } }
]
"#;

fn private_routes() -> Sound<'static> {
    Sound::PipeWire {
        config: ROUTES,
        wireplumber: false,
    }
}

async fn owner(agent: &Agent) -> (quinn::Connection, Control) {
    let (connection, mut control) = connect(&agent.endpoint, agent.address).await;
    status(&mut control, 1, ClientMessage::GetState {}).await;
    assert!(ownership(&mut control, 2, acquire(None)).await.2);
    (connection, control)
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires pipewire executable; run in nix develop"]
async fn routes_are_revision_checked_saved_and_do_not_restart_the_agent() {
    if !tool_available("pipewire") {
        eprintln!("SKIP: requires pipewire executable; run in nix develop");
        return;
    }
    let agent = start("routes", private_routes()).await;
    let (_connection, mut control) = owner(&agent).await;
    let microphone = mic(1);
    let started = status(
        &mut control,
        3,
        ClientMessage::Start {
            stream: Stream::Mic,
            epoch: microphone,
        },
    )
    .await;
    assert_eq!(
        started.1,
        RunningStreams {
            mic: Some(microphone),
            playback: None
        }
    );

    let inventory = routes(&mut control, 4).await;
    assert!(
        inventory
            .endpoints
            .iter()
            .any(|e| e.name.as_str() == "test.output" && e.label.as_str() == "Test physical output")
    );
    let mut names: Vec<_> = inventory
        .endpoints
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    names.sort_unstable();
    assert_eq!(names, ["test.output", "test.output.two", "test.virtual"]);
    assert_eq!(inventory.effective, Some(Route::Mirror { name: None }));
    assert_eq!(inventory.resolved, None);

    let output = chosen("test.output");
    let applied = status(&mut control, 5, apply(0, output.clone())).await;
    assert_eq!(
        applied,
        (
            Revision(1),
            RunningStreams {
                mic: Some(microphone),
                playback: None
            }
        )
    );
    let stale = refused(&mut control, 6, apply(0, chosen("test.output.two"))).await;
    assert_eq!(stale, Code::RevisionConflict);
    let ours = refused(&mut control, 7, apply(1, chosen("omamic.microphone"))).await;
    assert_eq!(ours, Code::RouteConflict);
    let inventory = routes(&mut control, 8).await;
    assert_eq!(
        (inventory.effective, inventory.revision),
        (Some(output), Revision(1))
    );
    let two = chosen("test.output.two");
    let applied = status(&mut control, 9, apply(1, two.clone())).await;
    assert_eq!(
        applied,
        (
            Revision(2),
            RunningStreams {
                mic: Some(microphone),
                playback: None
            }
        )
    );
    assert_eq!(routes(&mut control, 10).await.effective, Some(two));

    let listening = playback(1);
    let started = status(
        &mut control,
        11,
        ClientMessage::Start {
            stream: Stream::Playback,
            epoch: listening,
        },
    )
    .await;
    assert_eq!(
        started.1,
        RunningStreams {
            mic: Some(microphone),
            playback: Some(listening)
        }
    );
    let busy = refused(&mut control, 12, apply(2, chosen("missing.output"))).await;
    assert_eq!(busy, Code::RouteConflict);
    let stopped = status(&mut control, 13, stop(Stream::Playback)).await;
    assert_eq!(
        stopped,
        (
            Revision(2),
            RunningStreams {
                mic: Some(microphone),
                playback: None
            }
        )
    );

    let voice = VoiceSettings {
        suppression: Suppression::Rnnoise,
        ..Default::default()
    };
    let apply_voice = |expected_revision: u64| ClientMessage::ApplyVoice {
        expected_revision: Revision(expected_revision),
        voice,
    };
    let applied = status(&mut control, 14, apply_voice(2)).await;
    assert_eq!(
        applied,
        (
            Revision(3),
            RunningStreams {
                mic: Some(microphone),
                playback: None
            }
        )
    );
    let stale = refused(&mut control, 15, apply_voice(2)).await;
    assert_eq!(stale, Code::RevisionConflict);

    let settings = fs::read(agent.state.join("settings.json")).unwrap();
    let persisted: serde_json::Value = serde_json::from_slice(&settings).unwrap();
    assert_eq!(persisted["revision"], 3);
    assert_eq!(persisted["route"]["Mirror"]["name"], "test.output.two");
    let mut fixture = agent.fixture;
    assert!(
        fixture.children[agent.daemon].try_wait().unwrap().is_none(),
        "agent exited during routing"
    );
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires pipewire executable; run in nix develop"]
async fn the_followed_default_output_is_reported_while_listening() {
    if !tool_available("pipewire") {
        eprintln!("SKIP: requires pipewire executable; run in nix develop");
        return;
    }
    let agent = start("default", private_routes()).await;
    let (_connection, mut control) = owner(&agent).await;
    let set_default = |name| set_default(&agent.directory, "default.audio.sink", name);
    set_default("test.output");
    let microphone = mic(1);
    let listening = playback(1);
    status(
        &mut control,
        3,
        ClientMessage::Start {
            stream: Stream::Mic,
            epoch: microphone,
        },
    )
    .await;
    let started = status(
        &mut control,
        4,
        ClientMessage::Start {
            stream: Stream::Playback,
            epoch: listening,
        },
    )
    .await;
    assert_eq!(
        started.1,
        RunningStreams {
            mic: Some(microphone),
            playback: Some(listening)
        }
    );
    for (name, resolved) in [
        ("test.output.two", Some("test.output.two")),
        ("missing.output", None),
        ("test.output", Some("test.output")),
    ] {
        set_default(name);
        let desktop = followed(&mut control, resolved).await;
        assert_eq!(desktop.effective, Some(Route::Mirror { name: None }));
        assert_eq!(
            desktop.revision,
            Revision(0),
            "following an output is not a settings change"
        );
        let state_now = status(&mut control, 5, ClientMessage::GetState {}).await;
        assert_eq!(
            state_now.1,
            RunningStreams {
                mic: Some(microphone),
                playback: Some(listening)
            }
        );
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires pipewire executable; run in nix develop"]
async fn a_second_phone_takes_over_only_with_the_current_generation() {
    if !tool_available("pipewire") {
        eprintln!("SKIP: requires pipewire executable; run in nix develop");
        return;
    }
    let Agent {
        mut fixture,
        endpoint,
        address,
        cert,
        state,
        ..
    } = start("handoff", private_routes()).await;
    let (connection, mut control) = connect(&endpoint, address).await;
    status(&mut control, 1, ClientMessage::GetState {}).await;
    assert!(ownership(&mut control, 1, acquire(None)).await.2);
    let microphone = mic(1);
    status(
        &mut control,
        2,
        ClientMessage::Start {
            stream: Stream::Mic,
            epoch: microphone,
        },
    )
    .await;

    let other_endpoint = phone_endpoint(&cert);
    tokio::time::sleep(Duration::from_secs(1)).await;
    enroll(&dial(&other_endpoint, address).await, &mut fixture).await;
    let (other, mut other_control) = connect(&other_endpoint, address).await;
    status(&mut other_control, 1, ClientMessage::GetState {}).await;
    let (generation, owner, owned) =
        ownership(&mut other_control, 1, ClientMessage::GetOwnership {}).await;
    assert!(!owned && owner.is_some());
    assert!(!ownership(&mut other_control, 2, acquire(None)).await.2);
    assert!(
        !ownership(&mut other_control, 3, acquire(Some(generation - 1)))
            .await
            .2
    );
    let state_now = status(&mut control, 3, ClientMessage::GetState {}).await;
    assert_eq!(
        state_now.1,
        RunningStreams {
            mic: Some(microphone),
            playback: None
        }
    );
    assert!(
        ownership(&mut other_control, 4, acquire(Some(generation)))
            .await
            .2
    );
    let started = status(
        &mut other_control,
        5,
        ClientMessage::Start {
            stream: Stream::Mic,
            epoch: microphone,
        },
    )
    .await;
    assert_eq!(
        started.1,
        RunningStreams {
            mic: Some(microphone),
            playback: None
        }
    );
    let closed = tokio::time::timeout(Duration::from_secs(3), connection.closed())
        .await
        .unwrap();
    assert!(
        matches!(closed, quinn::ConnectionError::ApplicationClosed(close) if close.error_code == quinn::VarInt::from_u32(0x20))
    );
    let (_, owner, owned) = ownership(&mut other_control, 6, ClientMessage::Release {}).await;
    assert!(owner.is_none() && !owned);

    let (_reconnected, mut reconnected_control) = connect(&endpoint, address).await;
    let idle = status(&mut reconnected_control, 1, ClientMessage::GetState {}).await;
    assert_eq!(
        idle.1,
        RunningStreams {
            mic: None,
            playback: None
        }
    );
    send(&mut other_control, 7, ClientMessage::Unpair {}).await;
    let _ = tokio::time::timeout(Duration::from_secs(3), other.closed())
        .await
        .unwrap();
    let identity: serde_json::Value =
        serde_json::from_slice(&fs::read(state.join("identity.json")).unwrap()).unwrap();
    assert!(identity.get("trust").is_none());
    assert!(identity.get("certificate").is_some());
    let trust_deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let trust: serde_json::Value =
            serde_json::from_slice(&fs::read(state.join("trust.json")).unwrap()).unwrap();
        if trust["phones"].as_array().unwrap().len() == 1 {
            break;
        }
        assert!(Instant::now() < trust_deadline, "trust.json never settled");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let (_revoked, mut revoked_control) = connect(&other_endpoint, address).await;
    let revoked = refused(&mut revoked_control, 1, ClientMessage::GetState {}).await;
    assert_eq!(revoked, Code::Unauthorized);
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires pipewire executable; run in nix develop"]
async fn forgetting_a_phone_from_the_command_line_disconnects_it() {
    if !tool_available("pipewire") {
        eprintln!("SKIP: requires pipewire executable; run in nix develop");
        return;
    }
    let agent = start("forget", private_routes()).await;
    let cli = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_omamic"))
            .args(args)
            .env("XDG_STATE_HOME", &agent.directory)
            .env("XDG_RUNTIME_DIR", &agent.directory)
            .output()
            .unwrap()
    };
    let (connection, _control) = owner(&agent).await;
    assert!(String::from_utf8_lossy(&cli(&["devices"]).stdout).contains("Test phone"));
    let forget = cli(&["forget", "Test phone"]);
    assert!(forget.status.success(), "{forget:?}");
    tokio::time::timeout(Duration::from_secs(3), connection.closed())
        .await
        .unwrap();
    assert!(String::from_utf8_lossy(&cli(&["devices"]).stdout).contains("No phones are paired"));
}

const SESSION: &str = r#"
context.properties = { core.daemon = true core.name = pipewire-0 }
context.spa-libs = { support.* = support/libspa-support audio.convert.* = audioconvert/libspa-audioconvert }
context.modules = [
 { name = libpipewire-module-protocol-native }
 { name = libpipewire-module-metadata }
 { name = libpipewire-module-spa-node-factory }
 { name = libpipewire-module-client-node }
 { name = libpipewire-module-client-device }
 { name = libpipewire-module-access args = { access.force = unrestricted } }
 { name = libpipewire-module-adapter }
 { name = libpipewire-module-link-factory }
 { name = libpipewire-module-session-manager }
]
context.objects = [
 { factory = adapter args = { factory.name = support.null-audio-sink node.name = test.a media.class = Audio/Sink audio.position = [ FL FR ] device.id = 1 priority.session = 1000 } }
 { factory = adapter args = { factory.name = support.null-audio-sink node.name = test.b media.class = Audio/Sink audio.position = [ FL FR ] device.id = 2 priority.session = 900 } }
]
"#;

async fn longest_pause(connection: &quinn::Connection, window: Duration) -> Duration {
    let mut longest = Duration::ZERO;
    let mut last = Instant::now();
    let listened = Instant::now();
    while listened.elapsed() < window {
        let remaining = window - listened.elapsed();
        if tokio::time::timeout(remaining, connection.read_datagram())
            .await
            .is_err()
        {
            break;
        }
        longest = longest.max(last.elapsed());
        last = Instant::now();
    }
    longest
}

async fn longest_gap(
    connection: &quinn::Connection,
    control: &mut Control,
    resolved: Option<&str>,
) -> Duration {
    let mut last = Instant::now();
    let mut longest = Duration::ZERO;
    let mut settle = None;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        tokio::select! {
            _ = tokio::time::sleep_until(deadline) => panic!("{resolved:?} was not followed"),
            _ = async { tokio::time::sleep_until(settle.unwrap()).await }, if settle.is_some() => {
                return longest;
            }
            record = read_record(control) => {
                let ServerRecord::Push {
                    message: ServerPush::DesktopRoutes(desktop),
                } = record
                else {
                    panic!("following the default output stopped listening: {record:?}");
                };
                assert_eq!(desktop.effective, Some(Route::Mirror { name: None }));
                if desktop.resolved.as_deref() == resolved {
                    settle = Some(tokio::time::Instant::now() + Duration::from_millis(500));
                }
            }
            datagram = connection.read_datagram() => {
                datagram.unwrap();
                longest = longest.max(last.elapsed());
                last = Instant::now();
            }
        }
    }
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires pipewire and wireplumber executables; run in nix develop"]
async fn the_default_output_is_followed_without_reopening_the_capture() {
    if !tool_available("pipewire") || !tool_available("wireplumber") {
        eprintln!("SKIP: requires pipewire and wireplumber executables; run in nix develop");
        return;
    }
    let session = Sound::PipeWire {
        config: SESSION,
        wireplumber: true,
    };
    let agent = start("follow", session).await;
    let directory = agent.directory.clone();
    let (connection, mut control) = owner(&agent).await;
    let desktop = routes(&mut control, 3).await;
    assert_eq!(desktop.effective, Some(Route::Mirror { name: None }));
    assert_eq!(desktop.resolved.as_deref(), Some("test.a"));
    let listening = playback(1);
    let started = status(
        &mut control,
        4,
        ClientMessage::Start {
            stream: Stream::Playback,
            epoch: listening,
        },
    )
    .await;
    assert_eq!(
        started.1,
        RunningStreams {
            mic: None,
            playback: Some(listening)
        }
    );
    let mut player = tool(&directory, "pw-cat")
        .args(["-p", "--raw", "--format", "f32"])
        .args(["-P", "{ node.linger = true }", "-"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    play_tone(&mut player);
    let mut fixture = agent.fixture;
    fixture.children.push(player);

    tokio::time::timeout(Duration::from_secs(15), connection.read_datagram())
        .await
        .expect("first playback datagram within 15s")
        .unwrap();
    let audio = longest_pause(&connection, Duration::from_secs(1)).await;
    assert!(
        audio < Duration::from_millis(60),
        "no steady audio: {audio:?}"
    );
    let switch = |name| set_default(&directory, "default.configured.audio.sink", name);
    let sink = |name: &str| {
        let props = format!(
            "{{ factory.name = support.null-audio-sink node.name = {name} media.class = Audio/Sink audio.position = [ FL FR ] object.linger = true priority.session = 2000 }}"
        );
        run(&directory, "pw-cli", &["create-node", "adapter", &props]);
    };
    let brief = |gap: Duration, change: &str| {
        assert!(
            gap < Duration::from_millis(150),
            "{change} paused audio {gap:?}"
        );
    };
    switch("test.b");
    brief(
        longest_gap(&connection, &mut control, Some("test.b")).await,
        "switching",
    );
    run(&directory, "pw-cli", &["destroy", "test.b"]);
    brief(
        longest_gap(&connection, &mut control, Some("test.a")).await,
        "removal",
    );
    sink("test.c");
    brief(
        longest_gap(&connection, &mut control, Some("test.c")).await,
        "a new output",
    );
    run(&directory, "pw-cli", &["destroy", "test.c"]);
    longest_gap(&connection, &mut control, Some("test.a")).await;
    run(&directory, "pw-cli", &["destroy", "test.a"]);
    longest_gap(&connection, &mut control, None).await;
    sink("test.d");
    longest_gap(&connection, &mut control, Some("test.d")).await;
    let state_now = status(&mut control, 5, ClientMessage::GetState {}).await;
    assert_eq!(
        state_now.1,
        RunningStreams {
            mic: None,
            playback: Some(listening)
        }
    );
    assert!(
        fixture.children[agent.daemon].try_wait().unwrap().is_none(),
        "agent exited while following the default output"
    );
    connection.close(0u8.into(), b"test complete");
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires pipewire and wireplumber executables; run in nix develop"]
async fn explicit_output_switch_while_playing_commits_and_keeps_audio() {
    if !tool_available("pipewire") || !tool_available("wireplumber") {
        eprintln!("SKIP: requires pipewire and wireplumber executables; run in nix develop");
        return;
    }
    let session = Sound::PipeWire {
        config: SESSION,
        wireplumber: true,
    };
    let agent = start("explicit-active", session).await;
    let directory = agent.directory.clone();
    let (connection, mut control) = owner(&agent).await;
    let desktop = routes(&mut control, 3).await;
    assert_eq!(desktop.effective, Some(Route::Mirror { name: None }));
    assert_eq!(desktop.resolved.as_deref(), Some("test.a"));
    let listening = playback(1);
    let started = status(
        &mut control,
        4,
        ClientMessage::Start {
            stream: Stream::Playback,
            epoch: listening,
        },
    )
    .await;
    assert_eq!(started.1.playback, Some(listening));
    let mut player = tool(&directory, "pw-cat")
        .args(["-p", "--raw", "--format", "f32"])
        .args(["-P", "{ node.linger = true }", "-"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    play_tone_at(&mut player, 0.15, 220.0);
    let mut target_player = tool(&directory, "pw-cat")
        .args(["--target", "test.b", "-p", "--raw", "--format", "f32"])
        .args(["-P", "{ node.linger = true }", "-"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    play_tone_at(&mut target_player, 0.5, 880.0);
    let mut fixture = agent.fixture;
    fixture.children.push(player);
    fixture.children.push(target_player);
    let config = CoreConfig {
        stream: CoreStream::Playback,
        epoch: listening.get(),
    };
    let mut decoder = Decoder::try_new(config).expect("playback decoder");
    let baseline_deadline = Instant::now() + Duration::from_secs(5);
    let baseline = loop {
        let remaining = baseline_deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "test.a playback never produced a non-silent signal"
        );
        let first = tokio::time::timeout(remaining, connection.read_datagram())
            .await
            .expect("first playback datagram within 5s")
            .unwrap();
        if let Some(rms) = decoded_playback_rms(&mut decoder, config, &first)
            && rms > 0.05
        {
            break rms;
        }
    };
    assert!(
        baseline < 0.15,
        "expected the non-silent test.a signal before switching, got RMS {baseline}"
    );
    let target = chosen("test.b");
    let applied = status(&mut control, 5, apply(0, target.clone())).await;
    assert_eq!(
        applied,
        (
            Revision(1),
            RunningStreams {
                mic: None,
                playback: Some(listening)
            }
        )
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let record = tokio::time::timeout_at(deadline, read_record(&mut control))
            .await
            .expect("explicit route push");
        if let ServerRecord::Push {
            message: ServerPush::DesktopRoutes(routes),
        } = record
            && routes.effective == Some(target.clone())
            && routes.resolved.as_deref() == Some("test.b")
        {
            break;
        }
    }
    let deadline = Instant::now() + Duration::from_millis(500);
    let mut switched = false;
    for _ in 0..20 {
        let remaining = deadline.saturating_duration_since(Instant::now());
        assert!(
            !remaining.is_zero(),
            "playback audio did not switch to the test.b signal"
        );
        let datagram = tokio::time::timeout(remaining, connection.read_datagram())
            .await
            .expect("playback datagram after explicit route switch")
            .unwrap();
        if decoded_playback_rms(&mut decoder, config, &datagram).is_some_and(|rms| rms > 0.15) {
            switched = true;
            break;
        }
    }
    assert!(
        switched,
        "playback audio did not carry the test.b signal after switching"
    );
    let rejected = refused(&mut control, 6, apply(1, chosen("missing.sink"))).await;
    assert_eq!(rejected, Code::RouteConflict);
    let (_, running) = status(&mut control, 7, ClientMessage::GetState {}).await;
    assert_eq!(
        running,
        RunningStreams {
            mic: None,
            playback: Some(listening),
        },
        "rejected route switch must keep playback running"
    );
    let mut still_b = false;
    for _ in 0..5 {
        let datagram = tokio::time::timeout(Duration::from_secs(3), connection.read_datagram())
            .await
            .expect("playback datagram after rejected route switch")
            .unwrap();
        if decoded_playback_rms(&mut decoder, config, &datagram).is_some_and(|rms| rms > 0.15) {
            still_b = true;
        }
    }
    assert!(
        still_b,
        "playback must still carry the test.b signal after a rejected route switch"
    );
    let after = routes(&mut control, 8).await;
    assert_eq!(after.effective, Some(target));
    assert_eq!(after.revision, Revision(1));
}

const PULSE: &str = r#"
load-module module-native-protocol-unix
load-module module-null-sink sink_name=test.a sink_properties='device.description="Output A" device.class=sound'
load-module module-null-sink sink_name=test.b sink_properties='device.description="Output B" device.class=sound'
load-module module-null-sink sink_name=test.virtual sink_properties='device.description="Virtual output"'
load-module module-null-sink sink_name=omamic.microphone_sink format=float32le rate=48000 channels=1
load-module module-remap-source source_name=omamic.microphone master=omamic.microphone_sink.monitor channels=1
set-default-sink test.a
"#;

fn pulse_named(directory: &std::path::Path, kind: &str, name: &str) -> usize {
    run(directory, "pactl", &["list", "short", kind])
        .lines()
        .filter(|line| line.split('\t').nth(1) == Some(name))
        .count()
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires the pulseaudio executable; run in nix develop"]
async fn pulseaudio_carries_the_phone_voice_to_its_microphone() {
    if !tool_available("pulseaudio") {
        eprintln!("SKIP: requires the pulseaudio executable; run in nix develop");
        return;
    }
    let agent = start("pulse-voice", Sound::Pulse { script: PULSE }).await;
    let directory = agent.directory.clone();
    assert_eq!(pulse_named(&directory, "sources", "omamic.microphone"), 1);
    assert_eq!(
        pulse_named(&directory, "sinks", "omamic.microphone_sink"),
        1
    );
    let (connection, mut control) = owner(&agent).await;
    let desktop = routes(&mut control, 3).await;
    assert_eq!(desktop.effective, Some(Route::Mirror { name: None }));
    assert_eq!(desktop.resolved.as_deref(), Some("test.a"));
    let mut names: Vec<_> = desktop.endpoints.iter().map(|e| e.name.as_str()).collect();
    names.sort_unstable();
    assert_eq!(names, ["test.a", "test.b", "test.virtual"]);
    assert!(
        desktop
            .endpoints
            .iter()
            .any(|e| e.label.as_str() == "Output A")
    );

    let microphone = mic(1);
    let started = status(
        &mut control,
        4,
        ClientMessage::Start {
            stream: Stream::Mic,
            epoch: microphone,
        },
    )
    .await;
    assert_eq!(
        started.1,
        RunningStreams {
            mic: Some(microphone),
            playback: None
        }
    );
    let mut recorder = tool(&directory, "parec")
        .args(["-d", "omamic.microphone", "--raw", "--format=float32le"])
        .args(["--rate=48000", "--channels=1", "--latency-msec=20"])
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut recorded = recorder.stdout.take().unwrap();
    let heard = std::thread::spawn(move || {
        use std::io::Read;
        let mut bytes = vec![0; 48_000 * 4];
        recorded.read_exact(&mut bytes).unwrap();
        bytes
    });
    let mut encoder = omamic_core::media::codec::Encoder::try_new(omamic_core::protocol::Config {
        stream: omamic_core::protocol::Stream::Mic,
        epoch: microphone.get(),
    })
    .unwrap();
    let mut packet = [0; omamic_core::protocol::MAX_DATAGRAM];
    let mut ticks = tokio::time::interval(Duration::from_millis(10));
    for frame in 0..200 {
        ticks.tick().await;
        let voice: Vec<f32> = (0..480)
            .map(|n| ((frame * 480 + n) as f32 * 0.13).sin() * 0.5)
            .collect();
        let size = encoder.encode(&voice, &mut packet, 1100).unwrap();
        connection
            .send_datagram(packet[..size].to_vec().into())
            .unwrap();
    }
    let heard = heard.join().unwrap();
    let _ = recorder.kill();
    let _ = recorder.wait();
    let loudest = heard
        .as_chunks::<4>()
        .0
        .iter()
        .map(|sample| f32::from_ne_bytes(*sample).abs())
        .fold(0.0, f32::max);
    assert!(
        loudest > 0.2,
        "the phone's voice did not reach omamic.microphone: {loudest}"
    );
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires the pulseaudio executable; run in nix develop"]
async fn pulseaudio_follows_the_default_output_while_listening() {
    if !tool_available("pulseaudio") {
        eprintln!("SKIP: requires the pulseaudio executable; run in nix develop");
        return;
    }
    let agent = start("pulse-follow", Sound::Pulse { script: PULSE }).await;
    let directory = agent.directory.clone();
    let pactl = |args: &[&str]| run(&directory, "pactl", args);
    let (connection, mut control) = owner(&agent).await;
    let listening = playback(1);
    let started = status(
        &mut control,
        3,
        ClientMessage::Start {
            stream: Stream::Playback,
            epoch: listening,
        },
    )
    .await;
    assert_eq!(
        started.1,
        RunningStreams {
            mic: None,
            playback: Some(listening)
        }
    );
    let mut player = tool(&directory, "pacat")
        .args([
            "--raw",
            "--format=float32le",
            "--rate=48000",
            "--channels=2",
        ])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    play_tone(&mut player);
    let mut fixture = agent.fixture;
    fixture.children.push(player);
    tokio::time::timeout(Duration::from_secs(3), connection.read_datagram())
        .await
        .expect("no computer audio")
        .unwrap();
    let listened = Instant::now();
    let mut packets = 0;
    while listened.elapsed() < Duration::from_secs(1) {
        let remaining = Duration::from_secs(1) - listened.elapsed();
        if tokio::time::timeout(remaining, connection.read_datagram())
            .await
            .is_err()
        {
            break;
        }
        packets += 1;
    }
    assert!(packets > 50, "no computer audio: {packets} packets");

    pactl(&["set-default-sink", "test.b"]);
    followed(&mut control, Some("test.b")).await;
    let moved = Instant::now();
    tokio::time::timeout(Duration::from_secs(15), connection.read_datagram())
        .await
        .expect("playback datagram after sink switch within 15s")
        .unwrap();
    assert!(moved.elapsed() < Duration::from_millis(150));
    let module = pactl(&["list", "short", "modules"])
        .lines()
        .find(|line| line.contains("sink_name=test.b"))
        .and_then(|line| line.split('\t').next().map(str::to_owned))
        .unwrap();
    pactl(&["unload-module", &module]);
    followed(&mut control, Some("test.a")).await;
    pactl(&["set-default-sink", "omamic.microphone_sink"]);
    followed(&mut control, None).await;
    pactl(&["set-default-sink", "test.a"]);
    followed(&mut control, Some("test.a")).await;
    let state_now = status(&mut control, 4, ClientMessage::GetState {}).await;
    assert_eq!(
        state_now.1,
        RunningStreams {
            mic: None,
            playback: Some(listening)
        }
    );
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires the pulseaudio executable; run in nix develop"]
async fn pulseaudio_refuses_its_own_sink_and_leaves_nothing_behind() {
    if !tool_available("pulseaudio") {
        eprintln!("SKIP: requires the pulseaudio executable; run in nix develop");
        return;
    }
    let agent = start("pulse-own", Sound::Pulse { script: PULSE }).await;
    let directory = agent.directory.clone();
    let (connection, mut control) = owner(&agent).await;
    let ours = refused(&mut control, 3, apply(0, chosen("omamic.microphone_sink"))).await;
    assert_eq!(ours, Code::RouteConflict);
    assert_eq!(
        status(&mut control, 4, apply(0, chosen("test.a"))).await.0,
        Revision(1)
    );
    let desktop = routes(&mut control, 5).await;
    assert_eq!(desktop.effective, Some(chosen("test.a")));
    assert_eq!(desktop.resolved.as_deref(), Some("test.a"));

    connection.close(0u8.into(), b"test complete");
    let mut fixture = agent.fixture;
    let daemon = &mut fixture.children[agent.daemon];
    assert!(
        Command::new("kill")
            .arg(daemon.id().to_string())
            .status()
            .unwrap()
            .success()
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while daemon.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "omamic ignored SIGTERM");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let modules = run(&directory, "pactl", &["list", "short", "modules"]);
    assert!(
        !modules.contains("omamic."),
        "omamic left its devices behind"
    );
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires the pulseaudio executable; run in nix develop"]
async fn a_second_omamic_leaves_the_running_microphone_alone() {
    if !tool_available("pulseaudio") {
        eprintln!("SKIP: requires the pulseaudio executable; run in nix develop");
        return;
    }
    let agent = start("pulse-second", Sound::Pulse { script: PULSE }).await;
    let modules = || run(&agent.directory, "pactl", &["list", "short", "modules"]);
    let before = modules();
    assert!(before.contains("omamic.microphone"));
    let second = omamic(&agent.directory, &agent.directory)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = exited(second).await;
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("omamic is already running"));
    assert_eq!(modules(), before);
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires pipewire executable; run in nix develop"]
async fn an_engine_that_cannot_listen_stops_omamic_with_its_cause() {
    if !tool_available("pipewire") {
        eprintln!("SKIP: requires pipewire executable; run in nix develop");
        return;
    }
    use std::os::unix::fs::PermissionsExt;
    let agent = start("busy", private_routes()).await;
    let other = agent.directory.join("other");
    let state = other.join("omamic");
    fs::create_dir_all(&state).unwrap();
    for directory in [&other, &state] {
        fs::set_permissions(directory, fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::copy(
        agent.state.join("identity.json"),
        state.join("identity.json"),
    )
    .unwrap();
    let busy = omamic(&agent.directory, &other)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let output = exited(busy).await;
    for file in ["identity.json", "settings.json", "trust.json", "agent.lock"] {
        let _ = fs::remove_file(state.join(file));
    }
    let _ = fs::remove_dir(&state);
    let _ = fs::remove_dir(&other);
    assert!(!output.status.success());
    let log = String::from_utf8_lossy(&output.stderr);
    assert!(log.contains("in use"), "{log}");
}

#[tokio::test(flavor = "current_thread")]
#[ignore = "requires pipewire executable; run in nix develop"]
async fn sigterm_while_streaming_mic_shuts_down_cleanly() {
    if !tool_available("pipewire") {
        eprintln!("SKIP: requires pipewire executable; run in nix develop");
        return;
    }
    let agent = start("sigterm-stream", private_routes()).await;
    let (connection, mut control) = owner(&agent).await;
    let microphone = mic(1);
    let started = status(
        &mut control,
        3,
        ClientMessage::Start {
            stream: Stream::Mic,
            epoch: microphone,
        },
    )
    .await;
    assert_eq!(
        started.1,
        RunningStreams {
            mic: Some(microphone),
            playback: None
        }
    );
    let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let sent_ok = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let send_errors = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let sender = {
        let stop = stop.clone();
        let sent_ok = sent_ok.clone();
        let send_errors = send_errors.clone();
        let conn = connection.clone();
        tokio::spawn(async move {
            let mut encoder =
                omamic_core::media::codec::Encoder::try_new(omamic_core::protocol::Config {
                    stream: omamic_core::protocol::Stream::Mic,
                    epoch: microphone.get(),
                })
                .unwrap();
            let mut packet = [0u8; omamic_core::protocol::MAX_DATAGRAM];
            while !stop.load(std::sync::atomic::Ordering::Acquire) {
                let frame = [0.25f32; omamic_core::protocol::FRAME];
                let limit = conn.max_datagram_size().unwrap_or(1100);
                match encoder.encode(&frame, &mut packet, limit) {
                    Ok(size) => match conn.send_datagram(packet[..size].to_vec().into()) {
                        Ok(()) => {
                            sent_ok.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                        }
                        Err(_) => {
                            send_errors.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                        }
                    },
                    Err(_) => {
                        send_errors.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
    };
    let activated = Instant::now();
    while sent_ok.load(std::sync::atomic::Ordering::Acquire) < 10 {
        assert!(
            activated.elapsed() < Duration::from_secs(5),
            "mic datagrams never flowed before SIGTERM"
        );
        assert_eq!(
            send_errors.load(std::sync::atomic::Ordering::Acquire),
            0,
            "mic datagram sends failed before SIGTERM"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        send_errors.load(std::sync::atomic::Ordering::Acquire),
        0,
        "mic datagram sends failed before SIGTERM"
    );
    let mut fixture = agent.fixture;
    let daemon = &mut fixture.children[agent.daemon];
    assert!(
        Command::new("kill")
            .arg(daemon.id().to_string())
            .status()
            .unwrap()
            .success()
    );
    let began = Instant::now();
    let exited_status = loop {
        if let Some(status) = daemon.try_wait().unwrap() {
            break status;
        }
        assert!(
            began.elapsed() < Duration::from_secs(5),
            "omamic ignored SIGTERM while streaming mic datagrams"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    assert!(
        exited_status.success(),
        "daemon must exit cleanly on SIGTERM while streaming: {exited_status:?}"
    );
    assert!(began.elapsed() <= Duration::from_secs(5));
    let _closed = tokio::time::timeout(Duration::from_secs(5), connection.closed())
        .await
        .expect("phone connection must close on shutdown");
    stop.store(true, std::sync::atomic::Ordering::Release);
    sender.abort();
}
