#[cfg(any(windows, test))]
pub const LOOPBACK_WAIT_TIMEOUT_MS: u32 = 20;

#[cfg(any(windows, test))]
pub const AUDCLNT_E_DEVICE_INVALIDATED_CODE: i32 = 0x8889_0004_u32 as i32;
#[cfg(any(windows, test))]
pub const AUDCLNT_E_DEVICE_IN_USE_CODE: i32 = 0x8889_000A_u32 as i32;
#[cfg(any(windows, test))]
pub const AUDCLNT_E_SERVICE_NOT_RUNNING_CODE: i32 = 0x8889_0010_u32 as i32;

#[cfg(windows)]
pub const DEFAULT_PLAYBACK_IS_VBCABLE_MSG: &str = "Windows Default Playback Device is set to CABLE Input — switch default playback back to your speakers/headphones";

#[cfg(any(windows, test))]
const VBCABLE_SERVICES: &[&str] = &["vbaudiovacmme", "vbaudiovacwdm"];
#[cfg(any(windows, test))]
const VBCABLE_LOOPBACK_TOKENS: &[&str] = &[
    "cable input",
    "cable output",
    "vb-audio virtual cable",
    "vbaudiovacmme",
    "vbaudiovacwdm",
];

#[cfg(any(windows, test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WasapiErrorKind {
    DeviceInUse,
    DeviceInvalidated,
    ServiceNotRunning,
    Other,
}

#[cfg(any(windows, test))]
pub fn is_vbcable_service(pnp_service: Option<&str>) -> bool {
    let Some(service) = pnp_service else {
        return false;
    };
    let lower = service.to_ascii_lowercase();
    VBCABLE_SERVICES.iter().any(|needle| lower.contains(needle))
}

#[cfg(any(windows, test))]
pub fn is_forbidden_loopback_device(
    friendly_name: &str,
    pnp_service: Option<&str>,
    description: Option<&str>,
) -> bool {
    if is_vbcable_service(pnp_service) {
        return true;
    }
    let friendly = friendly_name.to_ascii_lowercase();
    let desc = description.map(str::to_ascii_lowercase).unwrap_or_default();
    VBCABLE_LOOPBACK_TOKENS
        .iter()
        .any(|needle| friendly.contains(needle) || desc.contains(needle))
}

#[cfg(any(windows, test))]
pub fn is_vbcable_render_device(
    friendly_name: &str,
    pnp_service: Option<&str>,
    description: Option<&str>,
) -> bool {
    if is_vbcable_service(pnp_service) {
        return true;
    }
    let friendly = friendly_name.to_ascii_lowercase();
    let desc = description.map(str::to_ascii_lowercase).unwrap_or_default();
    let has_cable_input = friendly.contains("cable input") || desc.contains("cable input");
    let has_vb_desc =
        friendly.contains("vb-audio virtual cable") || desc.contains("vb-audio virtual cable");
    has_cable_input && has_vb_desc
}

#[cfg(any(windows, test))]
pub fn classify_wasapi_hresult(hr: i32) -> WasapiErrorKind {
    match hr {
        AUDCLNT_E_DEVICE_IN_USE_CODE => WasapiErrorKind::DeviceInUse,
        AUDCLNT_E_DEVICE_INVALIDATED_CODE => WasapiErrorKind::DeviceInvalidated,
        AUDCLNT_E_SERVICE_NOT_RUNNING_CODE => WasapiErrorKind::ServiceNotRunning,
        _ => WasapiErrorKind::Other,
    }
}

#[cfg(any(windows, test))]
pub fn error_remediation(kind: WasapiErrorKind) -> Option<&'static str> {
    match kind {
        WasapiErrorKind::DeviceInUse => Some(
            "VB-CABLE (CABLE Input) is held in Exclusive Mode by another app. Open Sound Settings -> More sound settings -> Playback -> CABLE Input -> Properties -> Advanced, uncheck 'Allow applications to take exclusive control of this device', and restart omamic.",
        ),
        WasapiErrorKind::ServiceNotRunning => Some(
            "Windows Audio service (Audiosrv) is restarting or stopped; omamic will retry automatically once audio services return.",
        ),
        WasapiErrorKind::DeviceInvalidated => Some(
            "The audio device was disconnected or invalidated; omamic will rebind when an endpoint is available.",
        ),
        WasapiErrorKind::Other => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forbidden_loopback_rejects_vbcable_endpoints_case_insensitively() {
        assert!(is_forbidden_loopback_device(
            "CABLE Input (VB-Audio Virtual Cable)",
            None,
            None,
        ));
        assert!(is_forbidden_loopback_device(
            "cable output (vb-audio virtual cable)",
            None,
            None,
        ));
        assert!(is_forbidden_loopback_device(
            "Renamed Endpoint",
            Some("VBAudioVACMME"),
            None,
        ));
        assert!(is_forbidden_loopback_device(
            "Renamed Endpoint",
            Some("vbaudiovacwdm"),
            None,
        ));
        assert!(is_forbidden_loopback_device(
            "Speakers",
            None,
            Some("VB-Audio Virtual Cable"),
        ));
        assert!(is_forbidden_loopback_device(
            "Speakers",
            None,
            Some("CABLE INPUT"),
        ));
        assert!(is_forbidden_loopback_device(
            "VBAudioVACWDM Device",
            None,
            None,
        ));
    }

    #[test]
    fn forbidden_loopback_allows_normal_speakers_and_headphones() {
        assert!(!is_forbidden_loopback_device(
            "Speakers (Realtek(R) Audio)",
            Some("IntcAzAudAddService"),
            Some("Realtek(R) Audio"),
        ));
        assert!(!is_forbidden_loopback_device(
            "Headphones (Sony WH-1000XM5)",
            Some("BthA2dp"),
            Some("Headphones"),
        ));
        assert!(!is_forbidden_loopback_device(
            "Digital Output (USB Audio Cable)",
            Some("usbaudio"),
            Some("USB Audio"),
        ));
    }

    #[test]
    fn vbcable_render_matches_service_or_cable_input_plus_description() {
        assert!(is_vbcable_render_device(
            "Renamed Virtual Mic",
            Some("VBAudioVACMME"),
            None,
        ));
        assert!(is_vbcable_render_device(
            "Renamed Virtual Mic",
            Some("vbaudiovacwdm"),
            None,
        ));
        assert!(is_vbcable_render_device(
            "CABLE Input (VB-Audio Virtual Cable)",
            None,
            None,
        ));
        assert!(is_vbcable_render_device(
            "CABLE Input",
            None,
            Some("VB-Audio Virtual Cable"),
        ));
        assert!(is_vbcable_render_device(
            "VB-Audio Virtual Cable",
            None,
            Some("cable input"),
        ));

        assert!(!is_vbcable_render_device(
            "CABLE Output (VB-Audio Virtual Cable)",
            None,
            Some("CABLE Output"),
        ));
        assert!(!is_vbcable_render_device(
            "CABLE Input",
            None,
            Some("Generic USB Audio"),
        ));
        assert!(!is_vbcable_render_device(
            "Speakers (Realtek(R) Audio)",
            Some("IntcAzAudAddService"),
            Some("Speakers"),
        ));
    }

    #[test]
    fn classify_hresult_maps_known_and_unknown_codes() {
        assert_eq!(
            classify_wasapi_hresult(0x8889_000A_u32 as i32),
            WasapiErrorKind::DeviceInUse
        );
        assert_eq!(
            classify_wasapi_hresult(0x8889_0004_u32 as i32),
            WasapiErrorKind::DeviceInvalidated
        );
        assert_eq!(
            classify_wasapi_hresult(0x8889_0010_u32 as i32),
            WasapiErrorKind::ServiceNotRunning
        );
        assert_eq!(classify_wasapi_hresult(0), WasapiErrorKind::Other);
        assert_eq!(
            classify_wasapi_hresult(0x8007_0005_u32 as i32),
            WasapiErrorKind::Other
        );
        assert_eq!(classify_wasapi_hresult(-1), WasapiErrorKind::Other);
    }

    #[test]
    fn error_remediation_covers_actionable_wasapi_errors() {
        let in_use = error_remediation(WasapiErrorKind::DeviceInUse)
            .expect("DeviceInUse must provide remediation");
        assert!(in_use.contains("Exclusive Mode"));
        assert!(in_use.contains("CABLE Input"));

        let service = error_remediation(WasapiErrorKind::ServiceNotRunning)
            .expect("ServiceNotRunning must provide remediation");
        assert!(service.contains("Windows Audio service"));

        assert!(error_remediation(WasapiErrorKind::DeviceInvalidated).is_some());
        assert_eq!(error_remediation(WasapiErrorKind::Other), None);
    }

    #[test]
    fn loopback_wait_timeout_is_bounded_to_20ms() {
        assert_eq!(LOOPBACK_WAIT_TIMEOUT_MS, 20);
    }
}
