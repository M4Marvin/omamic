use crate::audio::{CAPACITY, Captured, wasapi_policy};
use crate::log::warning;
use omamic_core::protocol::{Endpoint, MAX_ENDPOINTS, Route};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};
use wasapi::{
    AudioClient, Device, DeviceEnumerator, DeviceState, Direction, Handle, SampleType, StreamMode,
    WaveFormat,
};
use windows::Win32::Media::Audio::{
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_NOPERSIST,
    IAudioCaptureClient, IAudioClient, IAudioRenderClient,
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn device_metadata(device: &Device) -> (Option<String>, String, Option<String>, Option<String>) {
    let id = device.get_id().ok();
    let friendly = device.get_friendlyname().unwrap_or_default();
    let description = device.get_description().ok();
    let service = id.as_deref().and_then(super::adapter_service_for_id);
    (id, friendly, service, description)
}

pub fn outputs() -> Result<Vec<Endpoint>> {
    // Ensure COM is initialized for callers outside the audio worker thread, such as `doctor`.
    let _com = wasapi::initialize_mta().ok().map(|_| super::Com);
    let devices = DeviceEnumerator::new()?.get_device_collection(Direction::Render)?;
    Ok((0..devices.get_nbr_devices()?)
        .filter_map(|i| devices.get_device_at_index(i).ok())
        .filter_map(|device| {
            let (id, friendly, service, description) = device_metadata(&device);
            if wasapi_policy::is_forbidden_loopback_device(
                &friendly,
                service.as_deref(),
                description.as_deref(),
            ) {
                return None;
            }
            Endpoint::new(id?, friendly)
        })
        .take(MAX_ENDPOINTS)
        .collect())
}
pub fn select(route: &Route) -> Result<Device> {
    let enumerator = DeviceEnumerator::new()?;
    let device = match route {
        Route::Mirror { name: Some(id) } => match enumerator.get_device(id)? {
            device if device.get_state()? == DeviceState::Active => device,
            _ => return Err("the chosen output is not connected".into()),
        },
        Route::Mirror { name: None } => enumerator.get_default_device(Direction::Render)?,
    };
    if device.get_direction() != Direction::Render {
        return Err("the chosen device is not an output".into());
    }

    let (_, friendly, service, description) = device_metadata(&device);
    if wasapi_policy::is_forbidden_loopback_device(
        &friendly,
        service.as_deref(),
        description.as_deref(),
    ) {
        if matches!(route, Route::Mirror { name: None }) {
            return Err(wasapi_policy::DEFAULT_PLAYBACK_IS_VBCABLE_MSG.into());
        }
        return Err("cannot mirror VB-CABLE output (would create an audio feedback loop)".into());
    }
    Ok(device)
}

struct SilentKeepalive {
    client: IAudioClient,
    render: IAudioRenderClient,
    buffer_frames: u32,
}

impl SilentKeepalive {
    fn open(device: &Device) -> Result<Self> {
        let client = device.get_iaudioclient()?;
        let mix_format = client.get_mixformat()?;
        let raw = client.as_iaudioclient().clone();
        // SAFETY: `raw` is a fresh uninitialized shared-mode IAudioClient on the
        // render endpoint and `mix_format` stays alive for the call.
        unsafe {
            raw.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_NOPERSIST,
                1_000_000,
                0,
                mix_format.as_waveformatex_ref(),
                None,
            )?;
        }
        // SAFETY: `raw` was initialized above.
        let buffer_frames = unsafe { raw.GetBufferSize()? };
        // SAFETY: `raw` was initialized for shared render above.
        let render = unsafe { raw.GetService::<IAudioRenderClient>()? };
        let keepalive = Self {
            client: raw,
            render,
            buffer_frames,
        };
        keepalive.fill_silence(buffer_frames)?;
        // SAFETY: `keepalive.client` is initialized and pre-filled with silence.
        unsafe { keepalive.client.Start()? };
        Ok(keepalive)
    }

    fn fill_silence(&self, frames: u32) -> Result<()> {
        if frames == 0 {
            return Ok(());
        }
        // SAFETY: `render` belongs to this initialized stream and `frames` does
        // not exceed available buffer space.
        let _ptr = unsafe { self.render.GetBuffer(frames)? };
        // SAFETY: releases the exact frame count acquired above marked silent,
        // so the audio engine outputs zero-amplitude frames without reading `_ptr`.
        unsafe {
            self.render
                .ReleaseBuffer(frames, AUDCLNT_BUFFERFLAGS_SILENT.0 as u32)?;
        }
        Ok(())
    }

    fn top_up(&self) -> Result<()> {
        // SAFETY: `client` is initialized and started on this audio thread.
        let padding = unsafe { self.client.GetCurrentPadding()? };
        let available = self.buffer_frames.saturating_sub(padding);
        self.fill_silence(available)
    }
}

impl Drop for SilentKeepalive {
    fn drop(&mut self) {
        // SAFETY: stopping our own initialized keepalive stream; ignore errors on drop.
        let _ = unsafe { self.client.Stop() };
        // SAFETY: resetting our own stopped keepalive stream; ignore errors on drop.
        let _ = unsafe { self.client.Reset() };
    }
}

pub struct Capture {
    device: Device,
    pub client: AudioClient,
    capture: IAudioCaptureClient,
    keepalive: Option<SilentKeepalive>,
    pub event: Handle,
    pub id: String,
    pub active: bool,
    gap: Arc<AtomicBool>,
    bytes: [u8; CAPACITY * 8],
}
impl Capture {
    pub fn open(route: &Route) -> Result<Self> {
        let device = select(route)?;
        let id = device.get_id()?;
        let mut client = device.get_iaudioclient()?;
        let rate = omamic_core::pcm::RATE as usize;
        let format = WaveFormat::new(32, 32, SampleType::Float, rate, 2, None);
        client.initialize_client(
            &format,
            Direction::Capture,
            StreamMode::EventsShared {
                autoconvert: true,
                buffer_duration_hns: 200000,
            },
            None,
        )?;
        let event = client.set_get_eventhandle()?;
        // SAFETY: WASAPI initialized for capture; COM keeps this service alive.
        let capture = unsafe {
            client
                .as_iaudioclient()
                .GetService::<IAudioCaptureClient>()?
        };
        Ok(Self {
            device,
            client,
            capture,
            keepalive: None,
            event,
            id,
            active: false,
            gap: Arc::new(AtomicBool::new(false)),
            bytes: [0; CAPACITY * 8],
        })
    }
    pub fn set_active(&mut self, active: bool) -> Result<()> {
        if active != self.active {
            if active {
                self.keepalive = match SilentKeepalive::open(&self.device) {
                    Ok(keepalive) => Some(keepalive),
                    Err(error) => {
                        warning!(
                            "WASAPI silent keepalive unavailable ({error}); falling back to {} ms wait timeout",
                            wasapi_policy::LOOPBACK_WAIT_TIMEOUT_MS
                        );
                        None
                    }
                };
                if let Err(error) = self.client.start_stream() {
                    self.keepalive = None;
                    return Err(error.into());
                }
            } else {
                let stop_res = self.client.stop_stream();
                let reset_res = self.client.reset_stream();
                self.keepalive = None;
                stop_res?;
                reset_res?;
            }
            self.active = active;
        }
        Ok(())
    }
    pub fn drain(&mut self, output: &mut rtrb::Producer<Captured>) -> Result<()> {
        if !self.active {
            return Ok(());
        }
        if let Some(keepalive) = self.keepalive.as_ref()
            && let Err(error) = keepalive.top_up()
        {
            warning!(
                "WASAPI silent keepalive stopped ({error}); falling back to {} ms wait timeout",
                wasapi_policy::LOOPBACK_WAIT_TIMEOUT_MS
            );
            self.keepalive = None;
        }
        for _ in 0..8 {
            // SAFETY: capture COM object belongs to this audio thread.
            let available = unsafe { self.capture.GetNextPacketSize()? } as usize;
            if available == 0 {
                break;
            }
            if available > CAPACITY {
                return Err("WASAPI capture backlog".into());
            }
            let mut pointer = std::ptr::null_mut();
            let (mut frames, mut flags) = (0u32, 0u32);

            // SAFETY: the out pointers are valid locals; the returned buffer
            // stays ours until ReleaseBuffer below.
            unsafe {
                self.capture
                    .GetBuffer(&mut pointer, &mut frames, &mut flags, None, None)
            }?;
            let copied = if frames as usize > CAPACITY {
                Err("Oversized WASAPI packet")
            } else {
                let bytes = &mut self.bytes[..frames as usize * 8];
                if flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32 != 0 {
                    bytes.fill(0);
                    Ok(())
                } else if pointer.is_null() {
                    Err("Missing WASAPI PCM")
                } else {
                    // SAFETY: GetBuffer returned `frames` stereo float frames,
                    // 8 bytes each, at `pointer`, not yet released.
                    bytes.copy_from_slice(unsafe {
                        std::slice::from_raw_parts(pointer, bytes.len())
                    });
                    Ok(())
                }
            };
            // SAFETY: releases exactly the frames GetBuffer handed out.
            unsafe { self.capture.ReleaseBuffer(frames) }?;
            copied?;
            let at = Instant::now();
            for frame in crate::audio::stereo(&self.bytes[..frames as usize * 8]) {
                if output
                    .push(Captured::new(frame, at, self.gap.clone()))
                    .is_err()
                {
                    self.gap.store(true, Ordering::Release);
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}
impl Drop for Capture {
    fn drop(&mut self) {
        self.keepalive = None;
        let _ = self.client.stop_stream();
    }
}
