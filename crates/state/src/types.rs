//! Bounded value types for wire v3. Every invariant lives in a private
//! field plus a checked constructor AND a validating `Deserialize`, so an
//! illegal value cannot be constructed, encoded, or decoded.
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sha2::{Digest, Sha256};
use std::fmt;
use std::num::NonZeroU32;
use std::ops::Deref;

/// Phone/computer display names (legacy protocol bound).
pub const MAX_DISPLAY_NAME: usize = 64;
/// Endpoint name/label and desktop name characters (legacy bound).
pub const MAX_ENDPOINT_TEXT: usize = 256;
/// Outputs one inventory can carry (legacy bound).
pub const MAX_ENDPOINTS: usize = 32;
/// Platform strings such as "Linux" (legacy bound).
pub const MAX_PLATFORM_TEXT: usize = 32;
/// Suppression algorithms a desktop may advertise (legacy bound).
pub const MAX_SUPPRESSION_ALGORITHMS: usize = 8;
/// Certificate DER bytes: legacy pairing rejects certs over 4096 bytes.
pub const MAX_CERT_DER: usize = 4096;
/// Pairing token characters (legacy PairRequest token bound).
pub const MAX_PAIR_TOKEN: usize = 64;

/// Monotonic milliseconds, supplied by the caller's clock.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct MonoMs(pub u64);
/// Unix epoch seconds, supplied by the caller's clock.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct UnixSecs(pub u64);
/// Opaque connection identifier, assigned by the transport owner.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct ConnId(pub u64);
/// Opaque operation identifier, assigned monotonically by its owner.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct OpId(pub u64);
/// Audio ownership generation; every owner change increments it.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Generation(pub u64);
/// Settings revision, compared-and-swapped by `StreamSession`.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Revision(pub u64);

/// A request identifier. Zero is reserved for server pushes and is
/// unrepresentable here, in memory and on the wire.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ReqId(NonZeroU32);
impl ReqId {
    pub const MIN: Self = Self(NonZeroU32::MIN);
    pub fn new(value: u32) -> Option<Self> {
        NonZeroU32::new(value).map(Self)
    }
    pub fn get(self) -> NonZeroU32 {
        self.0
    }
}
impl Default for ReqId {
    fn default() -> Self {
        Self::MIN
    }
}

/// A stream epoch. Epochs only move forward within a session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Epoch(NonZeroU32);
impl Epoch {
    pub const MIN: Self = Self(NonZeroU32::MIN);
    pub const MAX: Self = Self(NonZeroU32::MAX);
    pub fn new(value: u32) -> Option<Self> {
        NonZeroU32::new(value).map(Self)
    }
    pub fn get(self) -> NonZeroU32 {
        self.0
    }
}
impl Default for Epoch {
    fn default() -> Self {
        Self::MIN
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The phone's device id from legacy pairing (16 raw bytes).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceId(pub [u8; 16]);
impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex(&self.0))
    }
}

/// SHA-256 of a certificate DER, rendered as lowercase hex.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
#[serde(transparent)]
pub struct Fingerprint(pub [u8; 32]);
impl Fingerprint {
    pub fn from_cert(cert: &CertDer) -> Self {
        Self(Sha256::digest(cert.as_bytes()).into())
    }
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
    /// Strict canonical form: exactly 64 lowercase hex characters.
    /// Uppercase is rejected, never normalized.
    pub fn parse_hex(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != 64 {
            return None;
        }
        let mut out = [0u8; 32];
        for (index, slot) in out.iter_mut().enumerate() {
            let hi = lowercase_hex(bytes[index * 2])?;
            let lo = lowercase_hex(bytes[index * 2 + 1])?;
            *slot = (hi << 4) | lo;
        }
        Some(Self(out))
    }
}
impl fmt::Display for Fingerprint {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&hex(&self.0))
    }
}
fn lowercase_hex(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        _ => None,
    }
}

/// A certificate in DER form, bounded to `1..=MAX_CERT_DER` bytes.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct CertDer(Vec<u8>);
impl fmt::Debug for CertDer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CertDer(<{} bytes>)", self.0.len())
    }
}
impl CertDer {
    pub fn new(bytes: Vec<u8>) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > MAX_CERT_DER {
            return None;
        }
        Some(Self(bytes))
    }
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint::from_cert(self)
    }
    pub fn into_vec(self) -> Vec<u8> {
        self.0
    }
}
impl Serialize for CertDer {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for CertDer {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let bytes = Vec::<u8>::deserialize(deserializer)?;
        CertDer::new(bytes)
            .ok_or_else(|| de::Error::custom("certificate DER must be 1..=4096 bytes"))
    }
}

fn valid_text(text: &str, max_chars: usize) -> bool {
    !text.is_empty() && text.chars().count() <= max_chars && !text.chars().any(char::is_control)
}

macro_rules! bounded_text {
    ($name:ident, $max:expr) => {
        #[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);
        impl $name {
            /// Validates the exact legacy rule for this text kind: between
            /// one and the maximum number of characters, none of them
            /// control characters. Nothing is trimmed or normalized.
            pub fn new(text: impl Into<String>) -> Option<Self> {
                let text = text.into();
                if valid_text(&text, $max) {
                    Some(Self(text))
                } else {
                    None
                }
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
        impl Deref for $name {
            type Target = str;
            fn deref(&self) -> &str {
                &self.0
            }
        }
        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = String::deserialize(deserializer)?;
                Self::new(text).ok_or_else(|| de::Error::custom("invalid text value"))
            }
        }
    };
}

bounded_text!(DisplayName, MAX_DISPLAY_NAME);
impl DisplayName {
    pub(crate) fn phone_fallback() -> Self {
        Self("Phone".to_string())
    }
}
bounded_text!(EndpointText, MAX_ENDPOINT_TEXT);
bounded_text!(PlatformText, MAX_PLATFORM_TEXT);
bounded_text!(PairToken, MAX_PAIR_TOKEN);

/// EQ gain in decibels; the legacy wire admitted -12..=12 only.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GainDb(i8);
impl GainDb {
    pub const MIN: i8 = -12;
    pub const MAX: i8 = 12;
    pub fn new(value: i8) -> Option<Self> {
        if (Self::MIN..=Self::MAX).contains(&value) {
            Some(Self(value))
        } else {
            None
        }
    }
    pub fn get(self) -> i8 {
        self.0
    }
}
impl Serialize for GainDb {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_i8(self.0)
    }
}
impl<'de> Deserialize<'de> for GainDb {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct VisitorImpl;
        impl de::Visitor<'_> for VisitorImpl {
            type Value = GainDb;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("EQ gain within -12..=12 dB")
            }
            fn visit_i64<E: de::Error>(self, value: i64) -> Result<GainDb, E> {
                i8::try_from(value)
                    .ok()
                    .and_then(GainDb::new)
                    .ok_or_else(|| E::custom("EQ gain within -12..=12 dB"))
            }
            fn visit_u64<E: de::Error>(self, value: u64) -> Result<GainDb, E> {
                i64::try_from(value)
                    .ok()
                    .and_then(|value| i8::try_from(value).ok())
                    .and_then(GainDb::new)
                    .ok_or_else(|| E::custom("EQ gain within -12..=12 dB"))
            }
        }
        deserializer.deserialize_any(VisitorImpl)
    }
}

/// Custom suppression ceiling in decibels; legacy decoding admitted 3..=100.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CustomSuppressionDb(u8);
impl CustomSuppressionDb {
    pub const MIN: u8 = 3;
    pub const MAX: u8 = 100;
    pub fn new(value: u8) -> Option<Self> {
        if (Self::MIN..=Self::MAX).contains(&value) {
            Some(Self(value))
        } else {
            None
        }
    }
    pub fn get(self) -> u8 {
        self.0
    }
}
impl Default for CustomSuppressionDb {
    fn default() -> Self {
        Self(Self::MIN)
    }
}
impl Serialize for CustomSuppressionDb {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_u8(self.0)
    }
}
impl<'de> Deserialize<'de> for CustomSuppressionDb {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct VisitorImpl;
        impl de::Visitor<'_> for VisitorImpl {
            type Value = CustomSuppressionDb;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("custom suppression within 3..=100 dB")
            }
            fn visit_i64<E: de::Error>(self, value: i64) -> Result<CustomSuppressionDb, E> {
                u8::try_from(value)
                    .ok()
                    .and_then(CustomSuppressionDb::new)
                    .ok_or_else(|| E::custom("custom suppression within 3..=100 dB"))
            }
            fn visit_u64<E: de::Error>(self, value: u64) -> Result<CustomSuppressionDb, E> {
                u8::try_from(value)
                    .ok()
                    .and_then(CustomSuppressionDb::new)
                    .ok_or_else(|| E::custom("custom suppression within 3..=100 dB"))
            }
        }
        deserializer.deserialize_any(VisitorImpl)
    }
}

/// One named audio output in a desktop inventory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Endpoint {
    pub name: EndpointText,
    pub label: EndpointText,
}

/// A bounded endpoint inventory. Deserialization checks the length during
/// iteration, before element `MAX_ENDPOINTS + 1` is pushed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EndpointList(Vec<Endpoint>);
impl EndpointList {
    pub fn new(endpoints: Vec<Endpoint>) -> Option<Self> {
        if endpoints.len() > MAX_ENDPOINTS {
            return None;
        }
        Some(Self(endpoints))
    }
    pub fn as_slice(&self) -> &[Endpoint] {
        &self.0
    }
    pub fn into_vec(self) -> Vec<Endpoint> {
        self.0
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn iter(&self) -> std::slice::Iter<'_, Endpoint> {
        self.0.iter()
    }
}
impl Serialize for EndpointList {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for EndpointList {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ListVisitor;
        impl<'de> de::Visitor<'de> for ListVisitor {
            type Value = EndpointList;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("at most 32 endpoints")
            }
            fn visit_seq<A: de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<EndpointList, A::Error> {
                let mut endpoints = Vec::new();
                while let Some(endpoint) = seq.next_element()? {
                    if endpoints.len() >= MAX_ENDPOINTS {
                        return Err(de::Error::custom("at most 32 endpoints"));
                    }
                    endpoints.push(endpoint);
                }
                Ok(EndpointList(endpoints))
            }
        }
        deserializer.deserialize_seq(ListVisitor)
    }
}

/// Which direction of audio a stream belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stream {
    Mic,
    Playback,
}
impl Stream {
    pub const ALL: [Self; 2] = [Self::Mic, Self::Playback];
    pub fn index(self) -> usize {
        self as usize
    }
}

/// Why the desktop refused a request; part of the wire protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Code {
    Busy,
    Unauthorized,
    Unsupported,
    Invalid,
    RevisionConflict,
    RouteConflict,
}

/// Why a connection was closed; values match legacy QUIC application codes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseCode {
    Ended,
    Failed,
    Moved,
    Forgotten,
    Storage,
}
impl CloseCode {
    pub fn wire_value(self) -> u32 {
        match self {
            CloseCode::Ended => 0,
            CloseCode::Failed => 1,
            CloseCode::Moved => 0x20,
            CloseCode::Forgotten => 0x21,
            CloseCode::Storage => 0x22,
        }
    }
}

/// A phone-visible failure. `InUse` carries the current owner and
/// generation so a takeover must be re-confirmed explicitly by the user.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Failure {
    InUse {
        owner: Option<DisplayName>,
        generation: Generation,
    },
    Revoked,
    ConnectTimeout,
    ControlTimeout,
    IdentityChanged,
    ProtocolMismatch,
    ComputerRefused {
        code: Code,
    },
    UnexpectedReply,
    Cancelled,
    NoDesktopSelected,
    AudioUnavailable,
    PairingRejected,
    PairingTimedOut,
    DesktopUnavailable,
    PairingFailed {
        outcome: crate::wire::PairFinalOutcome,
    },
    AudioFault {
        stream: Stream,
    },
    DesktopStorageFailed,
}

/// Settings as persisted by the desktop shell. Every save carries every
/// field explicitly, so `check_updates` and `saved_trusted` can never be
/// clobbered by a voice/route save built from a partial struct.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PersistedSettings {
    pub revision: Revision,
    pub route: Route,
    pub label: Option<EndpointText>,
    pub voice: VoiceSettings,
    pub saved_trusted: bool,
    pub check_updates: bool,
}
impl Default for PersistedSettings {
    fn default() -> Self {
        Self {
            revision: Revision(0),
            route: Route::Mirror { name: None },
            label: None,
            voice: VoiceSettings::default(),
            saved_trusted: true,
            check_updates: true,
        }
    }
}
/// Actual voice-effects state, independent of the saved preference.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceRuntime {
    Off,
    Active,
    Bypassed,
    Recovering,
}

/// Noise-suppression algorithms shippable in wire v3. `DpdfNet` is parked
/// upstream (its Tract lowering diverges from ONNX Runtime and it is not
/// advertised or shipped), so v3 excludes it rather than documenting a
/// variant that can never run; a stored v2 `DpdfNet` setting maps to the
/// runtime fallback at cutover, not through this enum.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Suppression {
    #[default]
    None,
    Rnnoise,
    DeepFilterNet,
}

/// Attenuation ceiling applied inside the denoiser's spectral mask.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuppressionLevel {
    Light,
    #[default]
    Balanced,
    Max,
    CustomDb(CustomSuppressionDb),
}
impl SuppressionLevel {
    pub fn is_balanced(&self) -> bool {
        matches!(self, Self::Balanced)
    }
    pub fn atten_lim_db(self) -> f32 {
        match self {
            Self::Light => 9.0,
            Self::Balanced => 18.0,
            Self::Max => 100.0,
            Self::CustomDb(db) => f32::from(db.get()),
        }
    }
}

/// Toggles for the fixed voice chain. Defaults are the shipped chain.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoiceChainConfig {
    pub high_pass: bool,
    pub voice_gate_expander: bool,
    pub auto_leveling: bool,
}
impl Default for VoiceChainConfig {
    fn default() -> Self {
        Self {
            high_pass: true,
            voice_gate_expander: true,
            auto_leveling: true,
        }
    }
}
/// Computer-wide microphone preferences, with validated integer gains.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoiceSettings {
    pub suppression: Suppression,
    pub level: SuppressionLevel,
    pub voice_chain: VoiceChainConfig,
    pub eq_db: [GainDb; 3],
}
impl VoiceSettings {
    pub fn enabled(&self) -> bool {
        self.suppression != Suppression::None
            || self.voice_chain.high_pass
            || self.voice_chain.auto_leveling
            || self.voice_chain.voice_gate_expander
            || self.eq_db.iter().any(|gain| gain.get() != 0)
    }
}

/// Where playback is mirrored. `name: None` follows the default output.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub enum Route {
    Mirror { name: Option<EndpointText> },
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct MirrorPayload {
    name: Option<EndpointText>,
}
#[derive(Deserialize)]
enum RouteShadow {
    Mirror(MirrorPayload),
}
impl<'de> Deserialize<'de> for Route {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match RouteShadow::deserialize(deserializer)? {
            RouteShadow::Mirror(payload) => Ok(Route::Mirror { name: payload.name }),
        }
    }
}
impl Route {
    pub fn output(&self) -> Option<&EndpointText> {
        match self {
            Route::Mirror { name } => name.as_ref(),
        }
    }
}

/// A bounded list of suppression algorithms a desktop advertises.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SuppressionList(Vec<Suppression>);
impl SuppressionList {
    pub fn new(algorithms: Vec<Suppression>) -> Option<Self> {
        if algorithms.len() > MAX_SUPPRESSION_ALGORITHMS {
            return None;
        }
        Some(Self(algorithms))
    }
    pub fn as_slice(&self) -> &[Suppression] {
        &self.0
    }
    pub fn into_vec(self) -> Vec<Suppression> {
        self.0
    }
    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}
impl Serialize for SuppressionList {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}
impl<'de> Deserialize<'de> for SuppressionList {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct ListVisitor;
        impl<'de> de::Visitor<'de> for ListVisitor {
            type Value = SuppressionList;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("at most 8 suppression algorithms")
            }
            fn visit_seq<A: de::SeqAccess<'de>>(
                self,
                mut seq: A,
            ) -> Result<SuppressionList, A::Error> {
                let mut algorithms = Vec::new();
                while let Some(algorithm) = seq.next_element()? {
                    if algorithms.len() >= MAX_SUPPRESSION_ALGORITHMS {
                        return Err(de::Error::custom("at most 8 suppression algorithms"));
                    }
                    algorithms.push(algorithm);
                }
                Ok(SuppressionList(algorithms))
            }
        }
        deserializer.deserialize_seq(ListVisitor)
    }
}

/// A snapshot of a desktop's outputs and effective routing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DesktopRoutes {
    pub voice_runtime: Option<VoiceRuntime>,
    pub mic_available: Option<bool>,
    pub platform: PlatformText,
    pub name: EndpointText,
    pub endpoints: EndpointList,
    pub effective: Option<Route>,
    pub resolved: Option<EndpointText>,
    pub revision: Revision,
    pub voice: VoiceSettings,
    pub suppression_algorithms: SuppressionList,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_text_counts_chars_and_rejects_controls() {
        assert!(DisplayName::new("").is_none());
        assert!(DisplayName::new("x".repeat(64)).is_some());
        assert!(DisplayName::new("x".repeat(65)).is_none());
        assert!(DisplayName::new("é".repeat(64)).is_some());
        assert!(DisplayName::new("é".repeat(65)).is_none());
        for bad in ["a\nb", "a\rb", "a\u{0}b", "a\u{1f}b"] {
            assert!(DisplayName::new(bad).is_none(), "{bad:?}");
            assert!(EndpointText::new(bad).is_none(), "{bad:?}");
            assert!(PlatformText::new(bad).is_none(), "{bad:?}");
        }
        assert!(EndpointText::new("x".repeat(256)).is_some());
        assert!(EndpointText::new("x".repeat(257)).is_none());
        assert!(PlatformText::new("x".repeat(32)).is_some());
        assert!(PlatformText::new("x".repeat(33)).is_none());
        assert!(PairToken::new("x".repeat(64)).is_some());
        assert!(PairToken::new("x".repeat(65)).is_none());
        // Deserialize applies the same rule as the constructor.
        assert!(serde_json::from_str::<DisplayName>("\"bad\\nname\"").is_err());
        assert!(serde_json::from_str::<DisplayName>("\"ok name\"").is_ok());
    }

    #[test]
    fn gain_and_custom_db_ranges_are_exact() {
        for value in [-128i8, -13, 13, 127] {
            assert!(GainDb::new(value).is_none(), "{value}");
            assert!(
                serde_json::from_str::<GainDb>(&value.to_string()).is_err(),
                "{value}"
            );
        }
        for value in [-12i8, 0, 12] {
            assert_eq!(GainDb::new(value).map(GainDb::get), Some(value));
            assert_eq!(
                serde_json::from_str::<GainDb>(&value.to_string())
                    .unwrap()
                    .get(),
                value
            );
        }
        for value in [0u8, 1, 2, 101, 255] {
            assert!(CustomSuppressionDb::new(value).is_none(), "{value}");
            assert!(
                serde_json::from_str::<CustomSuppressionDb>(&value.to_string()).is_err(),
                "{value}"
            );
        }
        for value in [3u8, 100] {
            assert_eq!(
                CustomSuppressionDb::new(value).map(CustomSuppressionDb::get),
                Some(value)
            );
        }
        assert!(
            serde_json::from_str::<VoiceSettings>(r#"{"suppression":"none","eq_db":[13,0,0]}"#)
                .is_err()
        );
    }

    #[test]
    fn cert_and_fingerprint_boundaries() {
        assert!(CertDer::new(Vec::new()).is_none());
        assert!(CertDer::new(vec![1u8; MAX_CERT_DER]).is_some());
        assert!(CertDer::new(vec![1u8; MAX_CERT_DER + 1]).is_none());
        assert!(serde_json::from_str::<CertDer>("[]").is_err());
        let cert = CertDer::new(vec![1, 2, 3]).unwrap();
        assert_eq!(serde_json::from_str::<CertDer>("[1,2,3]").unwrap(), cert);
        let fingerprint = cert.fingerprint();
        let text = fingerprint.to_string();
        assert_eq!(text.len(), 64);
        assert_eq!(Fingerprint::parse_hex(&text), Some(fingerprint));
        assert_eq!(Fingerprint::parse_hex(&text.to_uppercase()), None);
        assert_eq!(Fingerprint::parse_hex(&text[..63]), None);
        assert_eq!(Fingerprint::parse_hex(&format!("{text}0")), None);
    }

    #[test]
    fn endpoint_list_deserialize_rejects_33rd_element() {
        let endpoint = |name: &str| serde_json::json!({"name": name, "label": name});
        let ok = serde_json::json!(
            (0..32)
                .map(|i| endpoint(&format!("e{i}")))
                .collect::<Vec<_>>()
        );
        assert!(serde_json::from_value::<EndpointList>(ok).is_ok());
        let too_many = serde_json::json!(
            (0..33)
                .map(|i| endpoint(&format!("e{i}")))
                .collect::<Vec<_>>()
        );
        assert!(serde_json::from_value::<EndpointList>(too_many).is_err());
        let algorithms: Vec<_> = (0..9).map(|_| serde_json::json!("rnnoise")).collect();
        assert!(serde_json::from_value::<SuppressionList>(serde_json::json!(algorithms)).is_err());
    }
}
