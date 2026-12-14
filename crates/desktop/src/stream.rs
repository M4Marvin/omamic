use crate::audio::voice::Worker;
use crate::log::{error, info, warning};
use crate::pairing::Hub;
use crate::server::{
    CaptureRoute, Pending, Ports, capture_active, desktop_routes, find_endpoint, install_capture,
    inventory, listed, open_capture, remember_label, routes,
};
use omamic_core::{
    media::{
        codec::Encoder,
        receiver::{CHUNK, Receiver},
    },
    optional,
    protocol::{
        Code, Config, DesktopRoutes, Endpoint, FRAME, MAX_DATAGRAM, Message, Record, Route, Stream,
        VoiceRuntime, VoiceSettings,
    },
    session::Session,
    transport::{self, Control, MediaSender, Result},
    wake::WakeListener,
};
use std::{
    sync::{Arc, atomic::Ordering},
    time::{Duration, Instant},
};
use tokio::task::{JoinError, JoinHandle};

pub enum Exit {
    Released(u32),
    Unpaired,
}

type Task<T> = JoinHandle<std::result::Result<T, String>>;

struct MicStart {
    request_id: u32,
    config: Config,
    worker: Task<(Worker, Receiver)>,
}

enum VoiceChange {
    Preparing {
        request_id: u32,
        settings: VoiceSettings,
        expected: u64,
        task: Task<Option<Worker>>,
    },
    Committing {
        request_id: u32,
        settings: VoiceSettings,
        expected: u64,
        next: Box<Option<Worker>>,
        task: Task<()>,
    },
}

enum VoiceStep {
    Prepared(Box<std::result::Result<std::result::Result<Option<Worker>, String>, JoinError>>),
    Persisted(std::result::Result<std::result::Result<(), String>, JoinError>),
}

async fn next_step(change: &mut VoiceChange) -> VoiceStep {
    match change {
        VoiceChange::Preparing { task, .. } => VoiceStep::Prepared(Box::new(task.await)),
        VoiceChange::Committing { task, .. } => VoiceStep::Persisted(task.await),
    }
}

type Applied = Option<(CaptureRoute, std::result::Result<(), String>)>;

/// Audio-thread and disk work for routes. The loop polls it like any other
/// branch and reads no further request until it settles, so requests keep
/// their order while audio keeps flowing.
enum RouteWork {
    /// Lists the outputs. `recover` reopens the chosen output if it is listed
    /// again while listening waits for it.
    Inventory {
        request_id: u32,
        recover: bool,
        task: Pending<Vec<Endpoint>>,
    },
    Apply {
        request_id: u32,
        route: Route,
        task: Pending<Applied>,
    },
    /// Opens the chosen output again, for a pending playback start or for
    /// listening that lost it.
    Reopen {
        start: Option<(u32, Config)>,
        task: Pending<Option<CaptureRoute>>,
    },
}

enum RouteDone {
    Inventory(Result<Vec<Endpoint>>),
    Apply(Result<Applied>),
    Reopen(Result<Option<CaptureRoute>>),
}

async fn route_done(work: &mut RouteWork) -> RouteDone {
    match work {
        RouteWork::Inventory { task, .. } => RouteDone::Inventory(task.await),
        RouteWork::Apply { task, .. } => RouteDone::Apply(task.await),
        RouteWork::Reopen { task, .. } => RouteDone::Reopen(task.await),
    }
}

fn label(route: &Route, endpoints: &[Endpoint]) -> Option<String> {
    route
        .output()
        .and_then(|name| find_endpoint(endpoints, name))
        .map(|endpoint| endpoint.label.clone())
}

/// Workers join their thread on drop; never do that on the runtime.
fn retire(worker: Option<Worker>) {
    if let Some(worker) = worker {
        tokio::task::spawn_blocking(move || drop(worker));
    }
}

/// Opus allocates native encoder state, so construct it off the audio runtime.
async fn prepare_encoder(config: Config) -> Result<Encoder> {
    Ok(tokio::task::spawn_blocking(move || Encoder::try_new(config)).await??)
}

struct Streaming<'a> {
    c: &'a quinn::Connection,
    control: &'a mut Control,
    ports: &'a mut Ports,
    hub: &'a Arc<Hub>,
    session: Session,
    voice: Option<Worker>,
    receiver: Option<Receiver>,
    encoder: Option<Encoder>,
    mic: MicBlock,
    captured: [f32; FRAME * 2],
    captured_frames: usize,
    mic_start: Option<MicStart>,
    voice_change: Option<VoiceChange>,
    route_work: Option<RouteWork>,
    /// The capture failed while listening and is reopened once route work settles.
    lost: bool,
    advertised: DesktopRoutes,
    packet: [u8; MAX_DATAGRAM],
    sender: MediaSender,
    origin: Instant,
    push_errors: u64,
    last_push_error_log: Option<Instant>,
    dropped_no_receiver: u64,
    /// Datagrams discarded because no consumer asked for audio recently.
    dropped_idle: u64,
    last_demand_at: Option<Instant>,
    fill_mic_timeouts: u64,
    render_errors: u64,
    last_logged_oversized: u64,
    last_oversize_log: Option<Instant>,
    last_fill_timeout_log: Option<Instant>,
    last_render_error_log: Option<Instant>,
    last_logged_push_errors: u64,
    last_logged_dropped_no_receiver: u64,
    last_logged_dropped_idle: u64,
    buffer_min_ms: f64,
    buffer_sum_ms: f64,
    buffer_samples: u64,
    buffer_max_ms: f64,
}

/// Rate-limited warning when the oversized-drop counter moves. Takes the
/// fields separately so it can run while `encoder`/`capture` are borrowed.
fn log_oversized(sender: &MediaSender, last_logged: &mut u64, last_log: &mut Option<Instant>) {
    let oversized = sender.oversized();
    if oversized != *last_logged {
        let now = Instant::now();
        let due = last_log.is_none_or(|at| now.duration_since(at) >= Duration::from_secs(5));
        if due {
            *last_logged = oversized;
            *last_log = Some(now);
            warning!("media packet exceeded path limit; dropped ({oversized} total)");
        }
    }
}

pub async fn run(
    c: &quinn::Connection,
    control: &mut Control,
    ports: &mut Ports,
    hub: &Arc<Hub>,
) -> Result<Exit> {
    let advertised = desktop_routes(ports).await;
    let mut stream = Streaming::new(c, control, ports, hub, advertised);
    let result = stream.serve().await;
    stream.telemetry_summary(true);
    stream.flush_media_errors();
    stream.ports.reset.store(true, Ordering::Release);
    let next = match stream.voice_change.take() {
        Some(VoiceChange::Committing { next, .. }) => *next,
        _ => None,
    };
    let workers = [stream.voice.take(), next];
    tokio::task::spawn_blocking(move || drop(workers)).await?;
    result
}

impl<'a> Streaming<'a> {
    fn new(
        c: &'a quinn::Connection,
        control: &'a mut Control,
        ports: &'a mut Ports,
        hub: &'a Arc<Hub>,
        advertised: DesktopRoutes,
    ) -> Box<Self> {
        Box::new(Self {
            c,
            session: Session::new(ports.revision),
            control,
            ports,
            hub,
            voice: None,
            receiver: None,
            encoder: None,
            mic: MicBlock::default(),
            captured: [0.0; FRAME * 2],
            captured_frames: 0,
            mic_start: None,
            voice_change: None,
            route_work: None,
            lost: false,
            advertised,
            packet: [0; MAX_DATAGRAM],
            sender: MediaSender::default(),
            origin: Instant::now(),
            push_errors: 0,
            last_push_error_log: None,
            dropped_no_receiver: 0,
            dropped_idle: 0,
            last_demand_at: None,
            fill_mic_timeouts: 0,
            render_errors: 0,
            last_logged_oversized: 0,
            last_oversize_log: None,
            last_fill_timeout_log: None,
            last_render_error_log: None,
            last_logged_push_errors: 0,
            last_logged_dropped_no_receiver: 0,
            last_logged_dropped_idle: 0,
            buffer_min_ms: f64::INFINITY,
            buffer_sum_ms: 0.0,
            buffer_samples: 0,
            buffer_max_ms: 0.0,
        })
    }

    async fn serve(&mut self) -> Result<Exit> {
        let wake = WakeListener::try_new(self.ports.wake.clone())?;
        self.ports.reset.store(true, Ordering::Release);
        while self.ports.demand.pop().is_ok() {}
        self.drain_capture();
        let mut telemetry = tokio::time::interval(Duration::from_secs(10));
        telemetry.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                biased;
                prepared = optional(self.mic_start.as_mut().map(|start| &mut start.worker)) => {
                    self.mic_ready(prepared).await?;
                }
                changed = async { self.ports.outputs.changed().await },
                    if self.route_work.is_none() => {
                    changed.map_err(|_| "audio loop closed")?;
                    self.list_outputs(0, true);
                }
                step = optional(self.voice_change.as_mut().map(next_step)) => {
                    self.voice_step(step).await?;
                }
                done = optional(self.route_work.as_mut().map(route_done)) => {
                    self.route_finished(done).await?;
                    self.recover_capture();
                }
                moved = optional(self.ports.capture.as_mut().map(|c| c.resolved.changed())),
                    if self.route_work.is_none() => {
                        if moved.is_ok() {
                            self.list_outputs(0, false);
                        } else {
                            self.lose_capture();
                        }
                    }
                request = self.control.read(), if self.route_work.is_none() => {
                    if let Some(exit) = self.request(request?).await? {
                        return Ok(exit);
                    }
                }
                datagram = self.c.read_datagram() => self.datagram(&datagram?)?,
                ready = wake.wait() => {
                    ready?;
                    self.audio_ready().await?;
                }
                _ = telemetry.tick() => {
                    self.telemetry_summary(false);
                }
            }
            self.sample_buffer();
            self.publish_voice_runtime().await?;
        }
    }

    fn status(&self) -> Message {
        Message::Status {
            revision: self.session.revision,
            running: self.session.running,
        }
    }

    fn voice_runtime(&self) -> Option<VoiceRuntime> {
        self.receiver.as_ref()?;
        self.voice.as_ref().map(Worker::runtime)
    }

    fn capabilities(&self) -> Message {
        Message::Capabilities {
            desktop: Some(self.advertised.clone()),
        }
    }

    async fn reply(&mut self, request_id: u32, message: Message) -> Result<()> {
        self.control.write(&Record::new(request_id, message)).await
    }

    async fn error(&mut self, request_id: u32, code: Code) -> Result<()> {
        self.reply(request_id, Message::Error { code }).await
    }

    fn drain_capture(&mut self) {
        if let Some(capture) = &mut self.ports.capture {
            while capture.samples.pop().is_ok() {}
        }
    }

    async fn mic_ready(
        &mut self,
        prepared: std::result::Result<std::result::Result<(Worker, Receiver), String>, JoinError>,
    ) -> Result<()> {
        let MicStart {
            request_id, config, ..
        } = self.mic_start.take().ok_or("missing microphone start")?;
        let (next, receiver) = match prepared.map_err(|e| e.to_string()).and_then(|r| r) {
            Ok(prepared) => prepared,
            Err(error) => {
                warning!("microphone voice preparation failed: {error}");
                return self.error(request_id, Code::Invalid).await;
            }
        };
        retire(self.voice.replace(next));
        self.receiver = Some(receiver);
        self.mic.clear();
        self.ports.reset.store(true, Ordering::Release);
        self.session.start(config).map_err(|_| "start")?;
        info!("microphone on");
        self.reply(request_id, self.status()).await
    }

    /// Only this loop changes the worker and the media plane owns the
    /// microphone's availability, so checking after each event reports every
    /// change as it happens.
    async fn publish_voice_runtime(&mut self) -> Result<()> {
        let state = self.voice_runtime();
        let mic = Some(self.ports.mic_available.load(Ordering::Acquire));
        if self.advertised.voice_runtime == state && self.advertised.mic_available == mic {
            return Ok(());
        }
        self.advertised.voice_runtime = state;
        self.advertised.mic_available = mic;
        self.advertised.voice = self.ports.voice;
        self.advertised.revision = self.ports.revision;
        self.advertised.effective = Some(self.ports.route.clone());
        self.advertised.resolved = self.ports.output();
        self.reply(0, self.capabilities()).await
    }

    async fn voice_step(&mut self, step: VoiceStep) -> Result<()> {
        match (self.voice_change.take(), step) {
            (
                Some(VoiceChange::Preparing {
                    request_id,
                    settings,
                    expected,
                    ..
                }),
                VoiceStep::Prepared(prepared),
            ) => {
                let prepared = (*prepared).map_err(|e| e.to_string()).and_then(|r| r);
                self.voice_prepared(request_id, settings, expected, prepared)
                    .await
            }
            (
                Some(VoiceChange::Committing {
                    request_id,
                    settings,
                    expected,
                    next,
                    ..
                }),
                VoiceStep::Persisted(persisted),
            ) => {
                if self.session.revision != expected {
                    retire(*next);
                    return self.error(request_id, Code::RevisionConflict).await;
                }
                if !matches!(persisted, Ok(Ok(()))) {
                    retire(*next);
                    return self.error(request_id, Code::Invalid).await;
                }
                self.voice_committed(request_id, settings, *next).await
            }
            _ => Err("voice change out of order".into()),
        }
    }

    async fn voice_prepared(
        &mut self,
        request_id: u32,
        settings: VoiceSettings,
        expected: u64,
        prepared: std::result::Result<Option<Worker>, String>,
    ) -> Result<()> {
        let routing = matches!(self.route_work, Some(RouteWork::Apply { .. }));
        let next = match prepared {
            Ok(next) if self.session.revision == expected && !routing => next,
            Ok(next) => {
                retire(next);
                return self.error(request_id, Code::RevisionConflict).await;
            }
            Err(_) => return self.error(request_id, Code::Invalid).await,
        };
        // `--trusted`/`--untrusted` is a one-run override: keep the flag
        // saved on disk, never the runtime `ports.trusted`.
        let saved = crate::settings::preserve_saved_trusted(
            crate::settings::Settings {
                revision: self.next_revision()?,
                route: Some(self.ports.route.clone()),
                label: self.ports.label.clone(),
                voice: settings,
                trusted: self.ports.trusted,
                ..Default::default()
            },
            crate::settings::load().is_ok_and(|disk| disk.trusted),
        );
        let task = tokio::task::spawn_blocking(move || {
            crate::settings::save(&saved).map_err(|e| e.to_string())
        });
        self.voice_change = Some(VoiceChange::Committing {
            request_id,
            settings,
            expected,
            next: Box::new(next),
            task,
        });
        Ok(())
    }

    async fn voice_committed(
        &mut self,
        request_id: u32,
        settings: VoiceSettings,
        next: Option<Worker>,
    ) -> Result<()> {
        if let Some(mut next) = next {
            if let Some(old) = &self.voice {
                next.transition_from(old);
            }
            retire(self.voice.replace(next));
        } else if let Some(current) = &mut self.voice {
            current.configure(settings);
        }
        // Keep the pending PCM tail: dropping it splices the waveform.
        let revision = self.next_revision()?;
        self.ports.voice = settings;
        self.ports.revision = revision;
        self.session.revision = revision;
        self.reply(request_id, self.status()).await
    }

    fn next_revision(&self) -> Result<u64> {
        Ok(self
            .ports
            .revision
            .checked_add(1)
            .ok_or("settings revision exhausted")?)
    }

    fn list_outputs(&mut self, request_id: u32, recover: bool) {
        self.route_work = Some(RouteWork::Inventory {
            request_id,
            recover,
            task: inventory(self.ports),
        });
    }

    fn listed_again(&self, endpoints: &[Endpoint]) -> bool {
        self.encoder.is_some()
            && self.ports.capture.is_none()
            && self
                .ports
                .route
                .output()
                .is_none_or(|name| find_endpoint(endpoints, name).is_some())
    }

    async fn route_finished(&mut self, done: RouteDone) -> Result<()> {
        match (self.route_work.take(), done) {
            (
                Some(RouteWork::Inventory {
                    request_id,
                    recover,
                    ..
                }),
                RouteDone::Inventory(endpoints),
            ) => {
                let back = recover && endpoints.as_ref().is_ok_and(|e| self.listed_again(e));
                let last = std::mem::take(&mut self.advertised.endpoints);
                let endpoints = listed(endpoints, last);
                remember_label(self.ports, &endpoints);
                self.advertised = routes(self.ports, endpoints);
                self.advertised.voice_runtime = self.voice_runtime();
                self.reply(request_id, self.capabilities()).await?;
                if back {
                    self.reopen(None);
                }
                Ok(())
            }
            (
                Some(RouteWork::Apply {
                    request_id, route, ..
                }),
                RouteDone::Apply(applied),
            ) => {
                let Some((next, persisted)) = applied? else {
                    return self.error(request_id, Code::RouteConflict).await;
                };
                if let Err(error) = persisted {
                    warning!("settings persist failed: {error}");
                    // The route stays where it was and no revision moves: an
                    // unpersisted change must not diverge the revision the
                    // phone will resend.
                    return self.error(request_id, Code::Invalid).await;
                }
                self.ports.label = label(&route, &self.advertised.endpoints);
                self.install(route, next);
                info!("output set to {}", self.describe());
                self.ports.revision = self.next_revision()?;
                self.session.revision = self.ports.revision;
                self.sender = MediaSender::default();
                if persisted.is_err() {
                    // The route works for this session but will not survive a
                    // restart, so say so instead of pretending it was saved.
                    return self.error(request_id, Code::Invalid).await;
                }
                self.reply(request_id, self.status()).await
            }
            (Some(RouteWork::Reopen { start, .. }), RouteDone::Reopen(reopened)) => {
                self.capture_reopened(start.is_none(), reopened).await;
                if let Some((request_id, config)) = start {
                    let reply = self.start_playback(config).await?;
                    self.reply(request_id, reply).await?;
                }
                self.list_outputs(0, false);
                Ok(())
            }
            _ => Err("route work out of order".into()),
        }
    }

    fn reopen(&mut self, start: Option<(u32, Config)>) {
        self.route_work = Some(RouteWork::Reopen {
            start,
            task: open_capture(self.ports, self.ports.route.clone()),
        });
    }

    fn install(&mut self, route: Route, next: CaptureRoute) {
        install_capture(self.ports, route, next);
        self.lost = false;
        self.captured_frames = 0;
    }

    /// While listening, a reopened capture starts at once; one that will not
    /// start is as good as gone.
    async fn capture_reopened(&mut self, listening: bool, reopened: Result<Option<CaptureRoute>>) {
        match reopened {
            Ok(Some(next)) => {
                self.install(self.ports.route.clone(), next);
                if !listening {
                    return;
                }
                if capture_active(self.ports, true).await.is_ok() {
                    info!("capturing {} again", self.describe());
                } else {
                    self.drop_capture();
                }
            }
            Ok(None) => self.drop_capture(),
            Err(error) => {
                warning!("capture route unavailable: {error}");
                self.drop_capture();
            }
        }
    }

    async fn request(&mut self, request: Record) -> Result<Option<Exit>> {
        let id = request.request_id;
        let message = match request.message {
            Message::Unpair {} => {
                let cert = transport::peer_certificate(self.c)?;
                self.hub.forget(&cert).await?;
                return Ok(Some(Exit::Unpaired));
            }
            Message::Release {} => {
                self.telemetry_summary(true);
                self.flush_media_errors();
                return Ok(Some(Exit::Released(id)));
            }
            Message::GetOwnership {} => self.hub.status(self.c),
            Message::GetState {} => self.status(),
            Message::Capabilities { .. } => {
                self.list_outputs(id, false);
                return Ok(None);
            }
            Message::Start(config) => match self.start(id, config).await? {
                Some(message) => message,
                None => return Ok(None),
            },
            Message::Stop { stream } => {
                let message = self.stop(stream).await?;
                self.flush_media_errors();
                message
            }
            Message::ApplyVoice {
                expected_revision,
                voice,
            } => match self.apply_voice(id, expected_revision, voice) {
                Some(message) => message,
                None => return Ok(None),
            },
            Message::ApplySettings {
                expected_revision,
                route,
            } => match self.apply_settings(id, expected_revision, route)? {
                Some(message) => message,
                None => return Ok(None),
            },
            _ => Message::Error {
                code: Code::Unsupported,
            },
        };
        self.reply(id, message).await?;
        Ok(None)
    }

    /// Returns `None` when the reply is sent later, after the voice worker is ready.
    async fn start(&mut self, request_id: u32, config: Config) -> Result<Option<Message>> {
        let error = |code| Ok(Some(Message::Error { code }));
        if config.stream == Stream::Mic && self.mic_start.is_some() {
            return error(Code::Busy);
        }
        if let Err(code) = self.session.validate_start(config) {
            return error(code);
        }
        if config.stream == Stream::Mic {
            // A new epoch starts with no demand: the first one clears.
            self.last_demand_at = None;
            if !self.ports.mic_available.load(Ordering::Acquire) {
                return error(Code::RouteConflict);
            }
            let mut settings = self.ports.voice;
            if !crate::audio::voice::available_suppression().contains(&settings.suppression) {
                warning!("saved noise suppression is not installed; starting without it");
                settings.suppression = omamic_core::protocol::Suppression::None;
            }
            self.mic_start = Some(MicStart {
                request_id,
                config,
                worker: tokio::task::spawn_blocking(move || {
                    let worker = match Worker::try_new(settings) {
                        Ok(worker) => worker,
                        Err(error) => {
                            // A corrupt/unloadable model must not reject the
                            // mic start: fall back to no suppression instead.
                            if settings.suppression == omamic_core::protocol::Suppression::None {
                                return Err(error.to_string());
                            }
                            error!(
                                "voice model {:?} failed to load ({error}); starting without suppression",
                                settings.suppression
                            );
                            let mut fallback = settings;
                            fallback.suppression = omamic_core::protocol::Suppression::None;
                            Worker::try_new(fallback).map_err(|error| error.to_string())?
                        }
                    };
                    let receiver = Receiver::try_new(config).map_err(|error| error.to_string())?;
                    Ok::<_, String>((worker, receiver))
                }),
            });
            return Ok(None);
        }
        let encoder = prepare_encoder(config).await?;
        if self
            .ports
            .capture
            .as_ref()
            .is_none_or(|capture| capture.fault.load(Ordering::Acquire))
            || !self.activate_capture().await
        {
            self.reopen(Some((request_id, config)));
            return Ok(None);
        }
        self.begin_playback(config, encoder).map(Some)
    }

    /// The chosen output as the person knows it, for the log.
    fn describe(&self) -> String {
        let listed = |name: &str| {
            find_endpoint(&self.advertised.endpoints, name).map(|endpoint| endpoint.label.clone())
        };
        match &self.ports.route {
            Route::Mirror { name: Some(name) } => listed(name)
                .or_else(|| self.ports.label.clone())
                .unwrap_or_else(|| name.clone()),
            Route::Mirror { name: None } => match self.ports.output() {
                Some(output) => {
                    format!("the default output ({})", listed(&output).unwrap_or(output))
                }
                None => "the default output".into(),
            },
        }
    }

    async fn activate_capture(&mut self) -> bool {
        self.drain_capture();
        if let Some(capture) = &self.ports.capture {
            capture.fault.store(false, Ordering::Release);
        }
        capture_active(self.ports, true).await.is_ok()
    }

    /// Listening to an output that is gone starts silent and waits for it.
    async fn start_playback(&mut self, config: Config) -> Result<Message> {
        let encoder = prepare_encoder(config).await?;
        if self.ports.capture.is_some() && !self.activate_capture().await {
            return Ok(Message::Error {
                code: Code::RouteConflict,
            });
        }
        self.begin_playback(config, encoder)
    }

    fn begin_playback(&mut self, config: Config, encoder: Encoder) -> Result<Message> {
        self.encoder = Some(encoder);
        self.captured_frames = 0;
        self.session.start(config).map_err(|_| "start")?;
        let output = self.describe();
        if self.ports.capture.is_some() {
            info!("listening to {output}");
        } else {
            warning!("listening to {output}, which is not connected; waiting for it");
        }
        Ok(self.status())
    }

    fn drop_capture(&mut self) {
        self.ports.capture = None;
        self.captured_frames = 0;
    }

    async fn stop(&mut self, stream: Stream) -> Result<Message> {
        if stream == Stream::Mic && self.mic_start.is_some() {
            return Ok(Message::Error { code: Code::Busy });
        }
        if self.session.running[stream.index()].is_some() {
            match stream {
                Stream::Mic => info!("microphone off"),
                Stream::Playback => info!("listening stopped"),
            }
        }
        self.session.stop(stream);
        if stream == Stream::Mic {
            // No consumer will ask for microphone audio until a new start.
            self.last_demand_at = None;
            self.telemetry_summary(true);
            retire(self.voice.take());
            self.receiver = None;
            self.mic.clear();
            self.ports.reset.store(true, Ordering::Release);
        } else {
            if self.ports.capture.is_some()
                && let Err(error) = capture_active(self.ports, false).await
            {
                warning!("capture deactivation failed: {error}");
            }
            self.encoder = None;
            self.captured_frames = 0;
            self.drain_capture();
        }
        Ok(self.status())
    }

    /// Returns `None` when the reply is sent later, after the change commits.
    fn apply_voice(
        &mut self,
        request_id: u32,
        expected: u64,
        settings: VoiceSettings,
    ) -> Option<Message> {
        let error = |code| Some(Message::Error { code });
        if expected != self.session.revision {
            return error(Code::RevisionConflict);
        }
        if self.voice_change.is_some() {
            return error(Code::Busy);
        }
        if !crate::audio::voice::available_suppression().contains(&settings.suppression) {
            return error(Code::Unsupported);
        }
        let current = self.voice.as_ref();
        let reuse = current.is_some_and(|voice| voice.can_configure(settings));
        let history = current.map(Worker::history).unwrap_or_default();
        let level = current.and_then(Worker::level);
        let task = tokio::task::spawn_blocking(move || {
            if reuse {
                Ok(None)
            } else {
                Worker::warm(settings, history, level).map(Some)
            }
        });
        self.voice_change = Some(VoiceChange::Preparing {
            request_id,
            settings,
            expected,
            task,
        });
        None
    }

    /// Returns `None` when the reply is sent later, after the route is open and saved.
    fn apply_settings(
        &mut self,
        request_id: u32,
        expected: u64,
        route: Route,
    ) -> Result<Option<Message>> {
        let error = |code| Ok(Some(Message::Error { code }));
        if expected != self.session.revision {
            return error(Code::RevisionConflict);
        }
        if matches!(self.voice_change, Some(VoiceChange::Committing { .. })) {
            return error(Code::Busy);
        }
        if self.session.running[1].is_some() {
            return error(Code::RouteConflict);
        }
        // Same one-run rule as voice commits: never persist `ports.trusted`.
        let saved = crate::settings::preserve_saved_trusted(
            crate::settings::Settings {
                revision: self
                    .ports
                    .revision
                    .checked_add(1)
                    .ok_or("settings revision exhausted")?,
                label: label(&route, &self.advertised.endpoints),
                route: Some(route.clone()),
                voice: self.ports.voice,
                trusted: self.ports.trusted,
                ..Default::default()
            },
            crate::settings::load().is_ok_and(|disk| disk.trusted),
        );
        let open = open_capture(self.ports, route.clone());
        self.route_work = Some(RouteWork::Apply {
            request_id,
            route,
            task: Box::pin(async move {
                let Some(next) = open.await? else {
                    return Ok(None);
                };
                let persisted = tokio::task::spawn_blocking(move || {
                    crate::settings::save(&saved).map_err(|e| e.to_string())
                })
                .await?;
                Ok(Some((next, persisted)))
            }),
        });
        Ok(None)
    }

    fn datagram(&mut self, datagram: &[u8]) -> Result<()> {
        let Some(receiver) = &mut self.receiver else {
            self.dropped_no_receiver += 1;
            return Ok(());
        };
        // PipeWire pauses the capture node on idle and nobody drains the
        // receiver, so pushing would overflow the 32-slot ring every 320 ms
        // and reset Opus/rubato three times a second. Drop instead; the first
        // demand after the gap clears once.
        if self
            .last_demand_at
            .is_none_or(|at| at.elapsed() > Duration::from_millis(150))
        {
            self.dropped_idle += 1;
            return Ok(());
        }
        let generation = receiver.generation();
        let err = receiver
            .push(datagram, self.origin.elapsed().as_secs_f64())
            .err();
        let generation_changed = receiver.generation() != generation;
        if let Some(err) = err {
            self.push_errors += 1;
            let now = Instant::now();
            let due = self
                .last_push_error_log
                .is_none_or(|at| now.duration_since(at) >= Duration::from_secs(5));
            if due {
                self.report_media_errors(Some(err));
            }
        }
        if generation_changed {
            self.mic.clear();
            self.ports.reset.store(true, Ordering::Release);
            if let Some(voice) = &mut self.voice {
                voice.reset()?;
            }
        }
        Ok(())
    }

    fn report_media_errors(&mut self, err: Option<&'static str>) {
        self.last_logged_push_errors = self.push_errors;
        self.last_logged_dropped_no_receiver = self.dropped_no_receiver;
        self.last_logged_dropped_idle = self.dropped_idle;
        self.last_push_error_log = Some(Instant::now());
        match err {
            Some(err) => warning!(
                "playback receiver push failed: {err} ({} total, {} dropped_no_receiver)",
                self.push_errors,
                self.dropped_no_receiver
            ),
            None => warning!(
                "playback receiver errors: push_errors={} dropped_no_receiver={}",
                self.push_errors,
                self.dropped_no_receiver
            ),
        }
    }

    fn sample_buffer(&mut self) {
        let Some(receiver) = &self.receiver else {
            return;
        };
        let buffer = receiver.buffer_ms();
        if buffer < self.buffer_min_ms {
            self.buffer_min_ms = buffer;
        }
        if buffer > self.buffer_max_ms {
            self.buffer_max_ms = buffer;
        }
        self.buffer_sum_ms += buffer;
        self.buffer_samples += 1;
    }

    /// Periodic (10 s) and final media telemetry on the async serve loop;
    /// never called from an audio callback.
    fn telemetry_summary(&mut self, final_flush: bool) {
        self.sample_buffer();
        if self.receiver.is_none() && self.buffer_samples == 0 {
            return;
        }
        let (late, concealed, resets, headroom) =
            self.receiver.as_ref().map_or((0, 0, 0, 0.0), |r| {
                (
                    r.late_packets(),
                    r.concealed_frames(),
                    r.resets(),
                    r.dynamic_headroom_ms(),
                )
            });
        let (min, avg) = if self.buffer_samples > 0 {
            (
                self.buffer_min_ms,
                self.buffer_sum_ms / self.buffer_samples as f64,
            )
        } else {
            (0.0, 0.0)
        };
        info!(
            "media telemetry{}: late={} concealed={} resets={} buffer_ms min={min:.1} avg={avg:.1} max={:.1} dynamic_headroom_ms={headroom:.1} fill_mic_timeouts={} render_errors={} oversized={} push_errors={} dropped_no_receiver={} dropped_idle={}",
            if final_flush { " final" } else { "" },
            late,
            concealed,
            resets,
            self.buffer_max_ms,
            self.fill_mic_timeouts,
            self.render_errors,
            self.sender.oversized(),
            self.push_errors,
            self.dropped_no_receiver,
            self.dropped_idle
        );
        self.buffer_min_ms = f64::INFINITY;
        self.buffer_sum_ms = 0.0;
        self.buffer_samples = 0;
        self.buffer_max_ms = 0.0;
        self.last_logged_push_errors = self.push_errors;
        self.last_logged_dropped_no_receiver = self.dropped_no_receiver;
        self.last_logged_dropped_idle = self.dropped_idle;
        self.last_logged_oversized = self.sender.oversized();
    }

    /// Logs deltas not yet reported (teardown paths: Stop, Release, exit),
    /// so final counts are never stranded when the session ends.
    fn flush_media_errors(&mut self) {
        if self.push_errors != self.last_logged_push_errors
            || self.dropped_no_receiver != self.last_logged_dropped_no_receiver
            || self.dropped_idle != self.last_logged_dropped_idle
        {
            self.report_media_errors(None);
        }
    }

    async fn audio_ready(&mut self) -> Result<()> {
        if self.receiver.is_some() && !self.ports.mic_available.load(Ordering::Acquire) {
            // The virtual microphone vanished mid-stream. Stop the mic
            // direction instead of tearing the whole session down: the
            // control plane and listening keep working, and the next loop
            // pass pushes the availability change so the phone can say why.
            warning!("virtual microphone unavailable; stopping the microphone");
            self.stop(Stream::Mic).await?;
            return Ok(());
        }
        self.fill_demand().await?;
        self.send_capture().await
    }

    async fn fill_demand(&mut self) -> Result<()> {
        while let Ok(demand) = self.ports.demand.pop() {
            // Zero-frame demands (PipeWire warming up) are not real drains.
            if demand.frames > 0 {
                self.last_demand_at = Some(Instant::now());
            }
            let Some(receiver) = &mut self.receiver else {
                continue;
            };
            let stale = demand.at.elapsed() > Duration::from_millis(40);
            if stale || demand.reset {
                receiver.clear();
                self.mic.clear();
                if let Some(voice) = &mut self.voice {
                    voice.reset()?;
                }
            }
            if stale {
                self.ports.reset.store(true, Ordering::Release);
                continue;
            }
            let now = demand.at.saturating_duration_since(self.origin);
            let filled = tokio::time::timeout(
                Duration::from_millis(40),
                self.fill_mic(demand.frames, now.as_secs_f64()),
            )
            .await;
            match filled {
                Ok(result) => result?,
                // One slow frame must not tear down the session: drop this
                // demand's partial audio, count it, and let the ring underrun
                // cleanly until the next demand.
                Err(_elapsed) => {
                    self.fill_mic_timeouts += 1;
                    self.mic.clear();
                    let now = Instant::now();
                    let due = self
                        .last_fill_timeout_log
                        .is_none_or(|at| now.duration_since(at) >= Duration::from_secs(5));
                    if due {
                        self.last_fill_timeout_log = Some(now);
                        warning!(
                            "fill_mic timed out; dropped demand ({} total)",
                            self.fill_mic_timeouts
                        );
                    }
                }
            }
        }
        Ok(())
    }

    async fn send_capture(&mut self) -> Result<()> {
        let Some(capture) = &mut self.ports.capture else {
            return Ok(());
        };
        if capture.fault.swap(false, Ordering::AcqRel) {
            self.lose_capture();
            return Ok(());
        }
        for popped in 0..crate::audio::CAPACITY {
            let Ok(frame) = capture.samples.pop() else {
                break;
            };
            if frame.gap.swap(false, Ordering::AcqRel) {
                self.captured_frames = 0;
            }
            if popped == 0 && frame.at.elapsed() > Duration::from_millis(40) {
                while capture.samples.pop().is_ok() {}
                self.captured_frames = 0;
                break;
            }
            let Some(encoder) = &mut self.encoder else {
                continue;
            };
            let at = self.captured_frames * 2;
            self.captured[at..at + 2].copy_from_slice(&frame.samples);
            self.captured_frames += 1;
            if self.captured_frames < FRAME {
                continue;
            }
            self.captured_frames = 0;
            let limit = self.c.max_datagram_size().unwrap_or(0);
            // A transiently tight/zero path limit drops this frame like a
            // MediaSender oversize — step the bitrate down and skip it,
            // never tear down the session over one unsendable frame.
            if !encoder.fits(limit) {
                self.sender.note_oversized();
                encoder.adapt(false, Instant::now())?;
                log_oversized(
                    &self.sender,
                    &mut self.last_logged_oversized,
                    &mut self.last_oversize_log,
                );
                continue;
            }
            let size = match encoder.encode(&self.captured, &mut self.packet, limit) {
                Ok(size) => size,
                Err("codec frame/limit") => {
                    self.sender.note_oversized();
                    encoder.adapt(false, Instant::now())?;
                    log_oversized(
                        &self.sender,
                        &mut self.last_logged_oversized,
                        &mut self.last_oversize_log,
                    );
                    continue;
                }
                Err(error) => return Err(error.into()),
            };
            let sent = self.sender.send(self.c, &self.packet[..size]).await?;
            encoder.adapt(sent, Instant::now())?;
            log_oversized(
                &self.sender,
                &mut self.last_logged_oversized,
                &mut self.last_oversize_log,
            );
        }
        Ok(())
    }

    fn lose_capture(&mut self) {
        if self.encoder.is_some() {
            warning!("lost {}; listening waits for it", self.describe());
        }
        self.drop_capture();
        self.lost = true;
        self.recover_capture();
    }

    /// A capture that failed while listening is tried once more after other
    /// route work settles; if its output is gone, a later output change
    /// brings it back.
    fn recover_capture(&mut self) {
        if self.lost && self.route_work.is_none() {
            self.lost = false;
            if self.encoder.is_some() && self.ports.capture.is_none() {
                self.reopen(None);
            }
        }
    }
    async fn fill_mic(&mut self, frames: usize, now: f64) -> Result<()> {
        let Some(receiver) = self.receiver.as_mut() else {
            return Ok(());
        };
        // Inline DSP does not need a frame of receiver lookahead. Only the
        // background denoiser worker consumes whole frames and keeps that
        // deeper queue.
        let lookahead = if self.voice.as_ref().is_some_and(Worker::is_background) {
            FRAME
        } else {
            CHUNK
        };
        receiver.set_render_quantum(frames.max(lookahead));
        let mut remaining = frames.min(omamic_core::pcm::CAPACITY);
        while remaining > 0 {
            if self.mic.offset == self.mic.len {
                let generation = receiver.generation();
                let decode = if self.voice.is_some() {
                    FRAME
                } else {
                    lookahead
                };
                for chunk in self.mic.samples[..decode].as_chunks_mut::<CHUNK>().0 {
                    // One failed frame is silence for that chunk, not a
                    // dead session: the stream keeps going and the phone
                    // hears a blip instead of nothing.
                    if let Err(error) = receiver.render(now, chunk) {
                        self.render_errors += 1;
                        let at = Instant::now();
                        let due = self
                            .last_render_error_log
                            .is_none_or(|last| at.duration_since(last) >= Duration::from_secs(5));
                        if due {
                            self.last_render_error_log = Some(at);
                            warning!(
                                "receiver render failed; substituting silence ({error}) ({} total)",
                                self.render_errors
                            );
                        }
                        receiver.clear();
                        chunk.fill(0.0);
                    }
                }
                if let Some(voice) = self.voice.as_mut() {
                    if receiver.generation() != generation {
                        voice.reset()?;
                    }
                    let samples = &mut self.mic.samples;
                    voice.process(samples).await?;
                }
                self.mic.offset = 0;
                self.mic.len = decode;
            }
            let take = remaining
                .min(self.mic.len - self.mic.offset)
                .min(self.ports.mic.free_samples());
            if take == 0 {
                break;
            }
            let slice = &mut self.mic.samples[self.mic.offset..self.mic.offset + take];
            if self.ports.ui.is_muted() {
                slice.fill(0.0);
                self.ports.ui.set_mic_level(0.0);
            } else {
                let peak = slice.iter().fold(0.0f32, |m, &s| m.max(s.abs()));
                self.ports.ui.set_mic_level(peak);
            }
            let taken = slice;
            self.ports.mic.push(taken);
            self.mic.offset += take;
            remaining -= take;
        }
        Ok(())
    }
}

/// Decoded microphone audio not yet written to the virtual microphone:
/// `samples[offset..len]`.
struct MicBlock {
    samples: [f32; FRAME],
    offset: usize,
    len: usize,
}

impl Default for MicBlock {
    fn default() -> Self {
        Self {
            samples: [0.0; FRAME],
            offset: 0,
            len: 0,
        }
    }
}

impl MicBlock {
    fn clear(&mut self) {
        self.offset = 0;
        self.len = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::{CaptureOperation, Demand};
    use omamic_core::session::Trust;
    use std::num::NonZeroU32;
    use std::sync::atomic::AtomicBool;

    fn id() -> (Vec<u8>, Vec<u8>) {
        let identity = rcgen::generate_simple_self_signed(vec!["omamic.local".into()]).unwrap();
        (
            identity.cert.der().to_vec(),
            identity.signing_key.serialize_der(),
        )
    }

    #[cfg(target_os = "linux")]
    fn audio_thread(
        answer: impl Fn(CaptureOperation) + Send + 'static,
    ) -> crate::audio::CommandSender {
        let (commands, operations) = pipewire::channel::channel::<crate::server::CaptureCommand>();
        std::thread::spawn(move || {
            pipewire::init();
            let mainloop = pipewire::main_loop::MainLoopRc::new(None).unwrap();
            let _operations = operations.attach(mainloop.loop_(), move |(operation, _permit)| {
                answer(operation)
            });
            mainloop.run();
        });
        crate::audio::CommandSender::PipeWire(commands)
    }

    #[cfg(windows)]
    fn audio_thread(
        answer: impl Fn(CaptureOperation) + Send + 'static,
    ) -> crate::audio::CommandSender {
        let (commands, work) = crate::audio::CommandSender::channel();
        std::thread::spawn(move || {
            while let Ok(crate::audio::wasapi::DeviceWork::Command((operation, _permit))) =
                work.recv()
            {
                answer(operation);
            }
        });
        commands
    }

    fn ports(commands: crate::audio::CommandSender) -> Result<Ports> {
        Ok(Ports {
            mic: omamic_core::pcm::channel().0,
            mic_available: Arc::new(AtomicBool::new(true)),
            capture: None,
            demand: rtrb::RingBuffer::new(8).1,
            wake: omamic_core::wake::Wake::try_new()?,
            reset: Arc::default(),
            route: Route::Mirror { name: None },
            label: None,
            outputs: Box::leak(Box::new(tokio::sync::watch::channel(()).0)).subscribe(),
            revision: 0,
            voice: VoiceSettings::default(),
            commands,
            command_slots: Arc::new(tokio::sync::Semaphore::new(1)),
            trusted: false,
            ui: crate::ui_state::UiState::new(true),
        })
    }

    /// A capture of `output` whose audio thread never goes away.
    fn capture(output: Option<&str>) -> CaptureRoute {
        let (sender, resolved) = tokio::sync::watch::channel(output.map(str::to_owned));
        Box::leak(Box::new(sender));
        CaptureRoute {
            samples: rtrb::RingBuffer::new(1).1,
            fault: Arc::default(),
            resolved,
        }
    }

    async fn phone(mut ports: Ports) -> Result<(quinn::Endpoint, Control)> {
        let (cert, key) = id();
        let (phone, phone_key) = id();
        let hub = Hub::new(
            Arc::new(std::sync::Mutex::new(crate::identity::Identity {
                registry_version: 1,
                certificate: cert.clone(),
                private_key: key.clone(),
                trust: Trust::default(),
                bind: "127.0.0.1:0".parse()?,
            })),
            "never-written".into(),
            false,
        );
        let server = transport::server_endpoint(
            transport::server(cert.clone(), key)?,
            "127.0.0.1:0".parse()?,
        )?;
        let address = server.local_addr()?;
        tokio::spawn(async move {
            let c = server.accept().await.ok_or("no phone")?.await?;
            let mut control = Control::new(c.accept_bi().await?);
            let advertised = routes(&ports, Vec::new());
            let mut stream = Streaming::new(&c, &mut control, &mut ports, &hub, advertised);
            stream.serve().await.map(|_| ())
        });
        let mut client = transport::client_endpoint("127.0.0.1:0".parse()?)?;
        client.set_default_client_config(transport::client(cert, phone, phone_key)?);
        let connection = client.connect(address, "omamic.local")?.await?;
        let control = Control::new(connection.open_bi().await?);
        Ok((client, control))
    }

    #[tokio::test]
    async fn every_voice_state_change_reaches_the_phone_as_it_happens() -> Result<()> {
        let mut ports = ports(answering_audio_thread())?;
        ports.voice.voice_chain = omamic_core::protocol::VoiceChainConfig {
            high_pass: false,
            voice_gate_expander: false,
            auto_leveling: false,
        };
        let (_client, mut control) = phone(ports).await?;
        let runtime = async |control: &mut Control| -> Result<Option<VoiceRuntime>> {
            let Message::Capabilities {
                desktop: Some(desktop),
            } = pushed(control).await?
            else {
                return Err("expected the voice state".into());
            };
            Ok(desktop.voice_runtime)
        };
        let mic = Config {
            stream: Stream::Mic,
            epoch: NonZeroU32::MIN,
        };
        control.write(&Record::new(1, Message::Start(mic))).await?;
        reply(&mut control, 1).await?;
        assert_eq!(runtime(&mut control).await?, Some(VoiceRuntime::Off));
        control
            .write(&Record::new(
                2,
                Message::Stop {
                    stream: Stream::Mic,
                },
            ))
            .await?;
        reply(&mut control, 2).await?;
        assert_eq!(runtime(&mut control).await?, None);
        Ok(())
    }

    #[tokio::test]
    async fn microphone_keeps_flowing_while_the_audio_thread_lists_outputs() -> Result<()> {
        // Nothing answers audio-thread commands, like an audio loop that is busy.
        #[cfg(target_os = "linux")]
        let (commands, _audio_thread) = pipewire::channel::channel();
        #[cfg(target_os = "linux")]
        let commands = crate::audio::CommandSender::PipeWire(commands);
        #[cfg(windows)]
        let (commands, _audio_thread) = crate::audio::CommandSender::channel();
        let (mic, mut heard) = omamic_core::pcm::channel();
        let (mut demands, demand) = rtrb::RingBuffer::new(8);
        let mut ports = ports(commands)?;
        let wake = ports.wake.clone();
        ports.mic = mic;
        ports.demand = demand;
        let (_client, mut control) = phone(ports).await?;
        let start = Message::Start(Config {
            stream: Stream::Mic,
            epoch: NonZeroU32::MIN,
        });
        control.write(&Record::new(1, start)).await?;
        let started = tokio::time::timeout(Duration::from_secs(5), control.read()).await??;
        assert!(matches!(started.message, Message::Status { .. }));
        control
            .write(&Record::new(2, Message::Capabilities { desktop: None }))
            .await?;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut bytes = [0; 480 * 4];
        heard.render(&mut bytes);
        let mut served = 0;
        for _ in 0..50 {
            let _ = demands.push(Demand {
                frames: 480,
                at: Instant::now(),
                reset: false,
            });
            wake.signal();
            tokio::time::sleep(Duration::from_millis(10)).await;
            served += heard.render(&mut bytes);
        }
        assert!(served > 0, "the listing stalled the microphone");
        Ok(())
    }

    fn answering_audio_thread() -> crate::audio::CommandSender {
        audio_thread(|operation| match operation {
            CaptureOperation::Active(_, reply) => drop(reply.send(true)),
            CaptureOperation::Inventory(reply) => drop(reply.send(Ok(Vec::new()))),
            CaptureOperation::Route(_, reply) => drop(reply.send(None)),
        })
    }

    #[tokio::test]
    async fn a_failed_output_listing_still_answers_the_phone() -> Result<()> {
        let ports = ports(audio_thread(|operation| match operation {
            CaptureOperation::Active(_, reply) => drop(reply.send(true)),
            CaptureOperation::Inventory(reply) => drop(reply.send(Err("unavailable".into()))),
            CaptureOperation::Route(_, reply) => drop(reply.send(None)),
        }))?;
        let (_client, mut control) = phone(ports).await?;
        control
            .write(&Record::new(1, Message::Capabilities { desktop: None }))
            .await?;
        let reply = tokio::time::timeout(Duration::from_secs(5), control.read()).await??;
        assert_eq!(reply.request_id, 1);
        assert!(matches!(
            reply.message,
            Message::Capabilities { desktop: Some(_) }
        ));
        Ok(())
    }

    async fn reply(control: &mut Control, request_id: u32) -> Result<Message> {
        loop {
            let record = tokio::time::timeout(Duration::from_secs(10), control.read()).await??;
            if record.request_id == request_id {
                return Ok(record.message);
            }
            assert!(matches!(record.message, Message::Capabilities { .. }));
        }
    }

    fn listening(message: &Message) -> bool {
        matches!(
            message,
            Message::Status {
                running: [None, Some(_)],
                ..
            }
        )
    }

    #[tokio::test]
    async fn listening_reopens_a_capture_invalidated_while_idle() -> Result<()> {
        let chosen = Route::Mirror {
            name: Some("headphones".into()),
        };
        let reopened = Arc::new(std::sync::Mutex::new(None));
        let opened = reopened.clone();
        let mut ports = ports(audio_thread(move |operation| match operation {
            CaptureOperation::Active(active, reply) => {
                let fresh = opened.lock().unwrap().is_some();
                let _ = reply.send(!active || fresh);
            }
            CaptureOperation::Inventory(reply) => drop(reply.send(Ok(Vec::new()))),
            CaptureOperation::Route(route, reply) => {
                *opened.lock().unwrap() = Some(route);
                drop(reply.send(Some(capture(Some("headphones")))));
            }
        }))?;
        ports.capture = Some(capture(Some("headphones")));
        ports.route = chosen.clone();
        let (_client, mut control) = phone(ports).await?;
        let playback = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        control
            .write(&Record::new(1, Message::Start(playback)))
            .await?;
        assert!(listening(&reply(&mut control, 1).await?));
        assert_eq!(*reopened.lock().unwrap(), Some(chosen));
        Ok(())
    }

    /// An audio thread where the chosen "headphones" can come and go. It
    /// records every route it is asked to open.
    fn headphones(
        present: Arc<AtomicBool>,
        opened: Arc<std::sync::Mutex<Vec<Route>>>,
    ) -> crate::audio::CommandSender {
        audio_thread(move |operation| match operation {
            CaptureOperation::Active(_, reply) => drop(reply.send(present.load(Ordering::Acquire))),
            CaptureOperation::Inventory(reply) => {
                let endpoints = present.load(Ordering::Acquire).then(|| Endpoint {
                    name: "headphones".into(),
                    label: "Headphones".into(),
                });
                drop(reply.send(Ok(endpoints.into_iter().collect())));
            }
            CaptureOperation::Route(route, reply) => {
                opened.lock().unwrap().push(route.clone());
                let resolved = match &route {
                    Route::Mirror { name: None } => Some("speakers".to_owned()),
                    Route::Mirror { name: Some(name) } => {
                        present.load(Ordering::Acquire).then(|| name.clone())
                    }
                };
                drop(reply.send(resolved.map(|resolved| capture(Some(&resolved)))));
            }
        })
    }

    /// The routes the phone is told about until one satisfies `done`.
    async fn advertised_until(
        control: &mut Control,
        done: impl Fn(&DesktopRoutes) -> bool,
    ) -> Result<DesktopRoutes> {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let record = tokio::time::timeout_at(deadline, control.read()).await??;
            if let Message::Capabilities {
                desktop: Some(desktop),
            } = record.message
                && done(&desktop)
            {
                return Ok(desktop);
            }
        }
    }

    fn headphones_route() -> Route {
        Route::Mirror {
            name: Some("headphones".into()),
        }
    }

    #[tokio::test]
    async fn listening_to_a_chosen_output_that_is_gone_waits_for_it() -> Result<()> {
        let present = Arc::new(AtomicBool::new(false));
        let opened = Arc::default();
        let mut ports = ports(headphones(present.clone(), Arc::clone(&opened)))?;
        let (outputs, changed) = tokio::sync::watch::channel(());
        ports.outputs = changed;
        ports.capture = Some(capture(Some("headphones")));
        ports.route = headphones_route();
        ports.label = Some("Headphones".into());
        let (_client, mut control) = phone(ports).await?;
        let playback = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        control
            .write(&Record::new(1, Message::Start(playback)))
            .await?;
        assert!(listening(&reply(&mut control, 1).await?));
        let gone = advertised_until(&mut control, |_| true).await?;
        assert_eq!(gone.effective, Some(headphones_route()));
        assert_eq!(gone.resolved, None);
        assert!(
            gone.endpoints
                .iter()
                .any(|e| e.name == "headphones" && e.label == "Headphones"),
            "the chosen output must stay listed while it is gone"
        );
        present.store(true, Ordering::Release);
        outputs.send_replace(());
        let back = advertised_until(&mut control, |d| d.resolved.is_some()).await?;
        assert_eq!(back.resolved.as_deref(), Some("headphones"));
        assert_eq!(back.effective, Some(headphones_route()));
        control.write(&Record::new(2, Message::GetState {})).await?;
        assert!(listening(&reply(&mut control, 2).await?));
        assert!(
            !opened
                .lock()
                .unwrap()
                .contains(&Route::Mirror { name: None }),
            "the default output must never be captured instead"
        );
        Ok(())
    }

    #[tokio::test]
    async fn listening_keeps_the_chosen_output_while_it_comes_and_goes() -> Result<()> {
        let present = Arc::new(AtomicBool::new(true));
        let opened = Arc::default();
        let mut ports = ports(headphones(present.clone(), Arc::clone(&opened)))?;
        let (outputs, changed) = tokio::sync::watch::channel(());
        ports.outputs = changed;
        let headphones = capture(Some("headphones"));
        let fault = headphones.fault.clone();
        let wake = ports.wake.clone();
        ports.capture = Some(headphones);
        ports.route = headphones_route();
        let (_client, mut control) = phone(ports).await?;
        let playback = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        control
            .write(&Record::new(1, Message::Start(playback)))
            .await?;
        assert!(listening(&reply(&mut control, 1).await?));
        control
            .write(&Record::new(2, Message::Capabilities { desktop: None }))
            .await?;
        reply(&mut control, 2).await?;
        present.store(false, Ordering::Release);
        fault.store(true, Ordering::Release);
        wake.signal();
        let gone = advertised_until(&mut control, |d| d.resolved.is_none()).await?;
        assert_eq!(gone.effective, Some(headphones_route()));
        assert!(gone.endpoints.iter().any(|e| e.label == "Headphones"));
        control.write(&Record::new(3, Message::GetState {})).await?;
        assert!(listening(&reply(&mut control, 3).await?));
        present.store(true, Ordering::Release);
        outputs.send_replace(());
        let back = advertised_until(&mut control, |d| d.resolved.is_some()).await?;
        assert_eq!(back.resolved.as_deref(), Some("headphones"));
        assert!(
            !opened
                .lock()
                .unwrap()
                .contains(&Route::Mirror { name: None }),
            "the default output must never be captured instead"
        );
        Ok(())
    }

    #[tokio::test]
    async fn an_output_lost_while_listing_outputs_keeps_listening() -> Result<()> {
        let mut ports = ports(audio_thread(|operation| match operation {
            CaptureOperation::Active(_, reply) => drop(reply.send(true)),
            CaptureOperation::Inventory(reply) => {
                std::thread::sleep(Duration::from_millis(300));
                drop(reply.send(Ok(Vec::new())));
            }
            CaptureOperation::Route(_, reply) => drop(reply.send(None)),
        }))?;
        let headphones = capture(Some("headphones"));
        let fault = headphones.fault.clone();
        let wake = ports.wake.clone();
        ports.capture = Some(headphones);
        ports.route = headphones_route();
        let (_client, mut control) = phone(ports).await?;
        let playback = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        control
            .write(&Record::new(1, Message::Start(playback)))
            .await?;
        assert!(listening(&reply(&mut control, 1).await?));
        control
            .write(&Record::new(2, Message::Capabilities { desktop: None }))
            .await?;
        tokio::time::sleep(Duration::from_millis(50)).await;
        fault.store(true, Ordering::Release);
        wake.signal();
        reply(&mut control, 2).await?;
        let gone = advertised_until(&mut control, |d| d.resolved.is_none()).await?;
        assert_eq!(gone.effective, Some(headphones_route()));
        control.write(&Record::new(3, Message::GetState {})).await?;
        assert!(listening(&reply(&mut control, 3).await?));
        Ok(())
    }

    /// The virtual microphone going away mid-stream must stop the mic
    /// direction and tell the phone, not end the session.
    #[tokio::test]
    async fn a_virtual_microphone_that_goes_away_stops_the_mic_not_the_session() -> Result<()> {
        let (mic, mut heard) = omamic_core::pcm::channel();
        let (_, demand) = rtrb::RingBuffer::new(8);
        let mut ports = ports(answering_audio_thread())?;
        let wake = ports.wake.clone();
        let mic_available = Arc::clone(&ports.mic_available);
        ports.mic = mic;
        ports.demand = demand;
        let (_client, mut control) = phone(ports).await?;
        control
            .write(&Record::new(
                1,
                Message::Start(Config {
                    stream: Stream::Mic,
                    epoch: NonZeroU32::MIN,
                }),
            ))
            .await?;
        let started = tokio::time::timeout(Duration::from_secs(5), control.read()).await??;
        assert!(matches!(started.message, Message::Status { .. }));
        mic_available.store(false, Ordering::Release);
        wake.signal();
        // Start also pushed the voice state, so read pushes until the
        // availability change arrives.
        loop {
            let Message::Capabilities {
                desktop: Some(desktop),
            } = pushed(&mut control).await?
            else {
                return Err("expected the availability push".into());
            };
            if desktop.mic_available == Some(false) {
                break;
            }
        }
        // the control plane still answers
        control.write(&Record::new(2, Message::GetState {})).await?;
        let answer = tokio::time::timeout(Duration::from_secs(5), control.read()).await??;
        assert!(matches!(
            answer.message,
            Message::Status {
                running: [None, _],
                ..
            }
        ));
        // and the mic ring is no longer fed
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(heard.render(&mut [0u8; 480 * 4].map(|_| 0)), 0);
        Ok(())
    }

    async fn pushed(control: &mut Control) -> Result<Message> {
        let record = tokio::time::timeout(Duration::from_millis(500), control.read())
            .await
            .map_err(|_| "nothing was pushed")??;
        assert_eq!(record.request_id, 0);
        Ok(record.message)
    }

    #[tokio::test]
    async fn a_followed_output_change_reaches_the_phone_at_once() -> Result<()> {
        let mut ports = ports(answering_audio_thread())?;
        let (output, resolved) = tokio::sync::watch::channel(Some("first".into()));
        ports.capture = Some(CaptureRoute {
            resolved,
            ..capture(None)
        });
        let (_client, mut control) = phone(ports).await?;
        control.write(&Record::new(1, Message::GetState {})).await?;
        control.read().await?;
        output.send_replace(Some("second".into()));
        let Message::Capabilities {
            desktop: Some(desktop),
        } = pushed(&mut control).await?
        else {
            return Err("expected the new output".into());
        };
        assert_eq!(desktop.resolved.as_deref(), Some("second"));
        assert_eq!(desktop.effective, Some(Route::Mirror { name: None }));
        Ok(())
    }

    #[tokio::test]
    async fn falling_behind_keeps_listening_to_a_chosen_output() -> Result<()> {
        let mut ports = ports(answering_audio_thread())?;
        let (mut captured, samples) = rtrb::RingBuffer::new(crate::audio::CAPACITY);
        let wake = ports.wake.clone();
        let chosen = Route::Mirror {
            name: Some("speakers".into()),
        };
        ports.capture = Some(CaptureRoute {
            samples,
            ..capture(Some("speakers"))
        });
        ports.route = chosen.clone();
        let (_client, mut control) = phone(ports).await?;
        let playback = Config {
            stream: Stream::Playback,
            epoch: NonZeroU32::MIN,
        };
        control
            .write(&Record::new(1, Message::Start(playback)))
            .await?;
        assert!(matches!(
            control.read().await?.message,
            Message::Status {
                running: [None, Some(_)],
                ..
            }
        ));
        let late = Instant::now() - Duration::from_millis(100);
        let gap = Arc::new(AtomicBool::new(false));
        for _ in 0..FRAME * 2 {
            let _ = captured.push(crate::audio::Captured::new([0.1, 0.1], late, gap.clone()));
        }
        wake.signal();
        assert!(pushed(&mut control).await.is_err(), "the route was dropped");
        control.write(&Record::new(2, Message::GetState {})).await?;
        assert!(matches!(
            control.read().await?.message,
            Message::Status {
                running: [None, Some(config)],
                ..
            } if config == playback
        ));
        Ok(())
    }
}
