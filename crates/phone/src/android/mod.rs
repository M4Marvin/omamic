//! The Android audio device: the Oboe streams in `oboe_adapter.cpp`, and what
//! an Android process does for the thread that feeds them.
use crate::audio::AudioInfo;
use std::ffi::{CStr, c_void};
use std::sync::OnceLock;

/// Mirrors `omamicInfo` in `oboe_adapter.h`.
#[repr(C)]
#[derive(Default)]
struct Info {
    input_rate: i32,
    output_rate: i32,
    input_exclusive: i32,
    output_exclusive: i32,
    input_low_latency: i32,
    output_low_latency: i32,
    input_buffer: i32,
    output_buffer: i32,
    input_xruns: i32,
    output_xruns: i32,
    error: i32,
    source: i32,
}

/// The adapter's entry points. The adapter may live in its own shared object
/// (`libomamic_audio.so`), so they are looked up at runtime: the process loads
/// that object before any audio opens.
#[repr(C)]
struct Fns {
    open: unsafe extern "C" fn(
        bridge: *mut c_void,
        mic: bool,
        playback: bool,
        input: i32,
        output: i32,
        source: i32,
        capture: unsafe extern "C" fn(*mut c_void, *const f32, i32),
        render: unsafe extern "C" fn(*mut c_void, *mut f32, i32),
        fault: unsafe extern "C" fn(*mut c_void),
    ) -> *mut c_void,
    start: unsafe extern "C" fn(*mut c_void) -> i32,
    info: unsafe extern "C" fn(*mut c_void, *mut Info),
    close: unsafe extern "C" fn(*mut c_void),
}

fn adapter() -> Option<&'static Fns> {
    static FNS: OnceLock<Option<Fns>> = OnceLock::new();
    FNS.get_or_init(|| {
        /// Resolves one adapter entry point. A missing symbol is a build
        /// of the shell without the audio adapter.
        ///
        /// # Safety
        /// `name` must name a symbol whose real type is exactly `T`.
        unsafe fn lookup<T: Copy>(name: &'static CStr) -> Option<T> {
            // SAFETY: dlsym only reads the symbol table; RTLD_DEFAULT
            // searches the objects the process has already loaded.
            let found = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
            if found.is_null() {
                return None;
            }
            // SAFETY: dlsym found a symbol whose real type is the same
            // function pointer the caller named; `found` is a pointer
            // value, so a copy is enough.
            Some(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&found) })
        }
        // SAFETY: the adapter defines this symbol; a shell without the
        // audio adapter finds nothing and reports audio unavailable.
        let open = unsafe { lookup(c"omamic_audio_open") }?;
        // SAFETY: the adapter defines this symbol.
        let start = unsafe { lookup(c"omamic_audio_start") }?;
        // SAFETY: the adapter defines this symbol.
        let info = unsafe { lookup(c"omamic_audio_info") }?;
        // SAFETY: the adapter defines this symbol.
        let close = unsafe { lookup(c"omamic_audio_close") }?;
        Some(Fns {
            open,
            start,
            info,
            close,
        })
    })
    .as_ref()
}

/// Open Oboe streams that call `omamic_capture` and `omamic_render`.
pub struct Device(*mut c_void);

impl Device {
    /// # Safety
    /// `bridge` is what the callbacks receive: it must stay at this address
    /// and live until the device is dropped.
    pub unsafe fn open(
        bridge: *mut c_void,
        mic: bool,
        playback: bool,
        input: i32,
        output: i32,
        source: i32,
    ) -> Option<Self> {
        let fns = adapter()?;
        let callbacks = crate::audio::callbacks();
        // SAFETY: the caller keeps `bridge` live for the device's lifetime,
        // and the callbacks are realtime-safe and stay live as long as the
        // process does.
        let native = unsafe {
            (fns.open)(
                bridge,
                mic,
                playback,
                input,
                output,
                source,
                callbacks.capture,
                callbacks.render,
                callbacks.fault,
            )
        };
        (!native.is_null()).then_some(Self(native))
    }

    pub fn start(&self) -> bool {
        let Some(fns) = adapter() else { return false };
        // SAFETY: the handle came from omamic_audio_open and is closed only on drop.
        unsafe { (fns.start)(self.0) == 0 }
    }

    pub fn info(&self) -> AudioInfo {
        let Some(fns) = adapter() else {
            return AudioInfo::default();
        };
        let mut info = Info::default();
        // SAFETY: the handle is live; C++ writes only the provided Info.
        unsafe { (fns.info)(self.0, &mut info) };
        AudioInfo {
            input_rate: info.input_rate,
            output_rate: info.output_rate,
            input_exclusive: info.input_exclusive,
            output_exclusive: info.output_exclusive,
            input_low_latency: info.input_low_latency,
            output_low_latency: info.output_low_latency,
            input_buffer: info.input_buffer,
            output_buffer: info.output_buffer,
            input_xruns: info.input_xruns,
            output_xruns: info.output_xruns,
            error: info.error,
            source: info.source,
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        let Some(fns) = adapter() else { return };
        // SAFETY: the handle is closed once; close joins the callbacks.
        unsafe { (fns.close)(self.0) };
    }
}

// SAFETY: a device handle is an opaque pointer used from one owner at a time;
// realtime callbacks receive the stable bridge pointer, not the Device.
unsafe impl Send for Device {}
unsafe impl Sync for Device {}

/// Android shows a native panic only if it reaches logcat.
pub fn log_panics() {
    static PANIC_LOG: std::sync::Once = std::sync::Once::new();
    PANIC_LOG.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            unsafe extern "C" {
                fn __android_log_write(
                    priority: libc::c_int,
                    tag: *const libc::c_char,
                    text: *const libc::c_char,
                ) -> libc::c_int;
            }
            if let Ok(message) = std::ffi::CString::new(info.to_string()) {
                // SAFETY: both C strings stay live for the synchronous log call.
                unsafe { __android_log_write(6, c"OmamicNative".as_ptr(), message.as_ptr()) };
            }
            previous(info);
        }));
    });
}

/// One warning line to logcat; called from the engine thread, never realtime.
pub fn log_warning(message: &str) {
    unsafe extern "C" {
        fn __android_log_write(
            priority: libc::c_int,
            tag: *const libc::c_char,
            text: *const libc::c_char,
        ) -> libc::c_int;
    }
    if let Ok(text) = std::ffi::CString::new(message) {
        // SAFETY: both C strings stay live for the synchronous log call.
        // Priority 5 is Android's WARN level.
        unsafe { __android_log_write(5, c"OmamicNative".as_ptr(), text.as_ptr()) };
    }
}

pub fn raise_thread_priority() {
    // SAFETY: gettid has no preconditions.
    let thread = unsafe { libc::gettid() };
    // SAFETY: adjusts only the calling thread; failure keeps the default.
    unsafe { libc::setpriority(libc::PRIO_PROCESS as _, thread as _, -16) };
}
