use serde::{Deserialize, Serialize};
use std::num::NonZeroU32;

pub mod types;
pub use types::*;

pub const VERSION: u8 = 3;
pub const ALPN: &[u8] = omamic_state::wire::ALPN;
pub const PORT: u16 = omamic_state::wire::DEFAULT_PORT;
pub const HEADER: usize = omamic_state::wire::HEADER;
pub const MAX_DATAGRAM: usize = omamic_state::wire::MAX_DATAGRAM;
pub const MAX_CONTROL: usize = omamic_state::wire::MAX_CONTROL;
pub const FRAME: usize = omamic_state::wire::FRAME;
pub const APPROVAL_WINDOW: std::time::Duration =
    std::time::Duration::from_millis(omamic_state::wire::APPROVAL_WINDOW_MS);

/// The mDNS host name a computer answers to. `id` is its certificate
/// fingerprint in hex; `None` when it is too short to be one.
pub fn mdns_host(id: &str) -> Option<String> {
    Some(format!("omamic-{}.local", id.get(..16)?))
}

pub mod close {
    use quinn::VarInt;

    pub const ENDED: VarInt = VarInt::from_u32(0);
    /// QUIC's transport error for the TLS alert no_application_protocol: the
    /// peer speaks another protocol version.
    pub const NO_COMMON_PROTOCOL: u64 = 0x178;
}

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
    pub fn channels(self) -> usize {
        match self {
            Self::Mic => 1,
            Self::Playback => 2,
        }
    }
    /// Opus bitrate ceiling, in bits per second.
    pub fn max_bitrate(self) -> i32 {
        match self {
            Self::Mic => 80_000,
            Self::Playback => 192_000,
        }
    }
    pub fn min_bitrate(self) -> i32 {
        self.max_bitrate() / 2
    }
    fn wire(self) -> u16 {
        self as u16 + 1
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    pub stream: Stream,
    pub epoch: NonZeroU32,
}
impl Config {
    pub fn index(self) -> usize {
        self.stream.index()
    }
    pub fn channels(self) -> usize {
        self.stream.channels()
    }
}

pub const FLAG_REDUNDANT: u8 = 1;
pub const FLAG_KNOWN: u8 = FLAG_REDUNDANT;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Header {
    pub config: Config,
    pub sequence: u32,
    pub timestamp: u64,
    pub redundant: bool,
}
impl Header {
    pub fn write(self, out: &mut [u8]) -> Result<(), &'static str> {
        if out.len() < HEADER {
            return Err("invalid header");
        }
        out[0] = VERSION;
        out[1] = if self.redundant { FLAG_REDUNDANT } else { 0 };
        out[2..4].copy_from_slice(&self.config.stream.wire().to_be_bytes());
        out[4..8].copy_from_slice(&self.config.epoch.get().to_be_bytes());
        out[8..12].copy_from_slice(&self.sequence.to_be_bytes());
        out[12..20].copy_from_slice(&self.timestamp.to_be_bytes());
        Ok(())
    }
    pub fn parse(
        bytes: &[u8],
        config: Config,
        limit: usize,
    ) -> Result<(Self, &[u8]), &'static str> {
        if bytes.len() <= HEADER
            || bytes.len() > limit.min(MAX_DATAGRAM)
            || bytes[0] != VERSION
            || bytes[1] & !FLAG_KNOWN != 0
            || bytes[2..4] != config.stream.wire().to_be_bytes()
            || bytes[4..8] != config.epoch.get().to_be_bytes()
        {
            return Err("invalid media packet");
        }
        Ok((
            Self {
                config,
                sequence: u32::from_be_bytes(bytes[8..12].try_into().expect("checked header size")),
                timestamp: u64::from_be_bytes(
                    bytes[12..20].try_into().expect("checked header size"),
                ),
                redundant: bytes[1] & FLAG_REDUNDANT != 0,
            },
            &bytes[HEADER..],
        ))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Route {
    Mirror {
        #[serde(deserialize_with = "bounds::optional_text::<_, MAX_ENDPOINT_TEXT>")]
        name: Option<String>,
    },
}
impl Route {
    pub fn output(&self) -> Option<&str> {
        let Route::Mirror { name } = self;
        name.as_deref()
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Endpoint {
    #[serde(deserialize_with = "bounds::text::<_, MAX_ENDPOINT_TEXT>")]
    pub name: String,
    #[serde(deserialize_with = "bounds::text::<_, MAX_ENDPOINT_TEXT>")]
    pub label: String,
}
pub const MAX_ENDPOINT_TEXT: usize = 256;
pub const MAX_ENDPOINTS: usize = 32;
impl Endpoint {
    pub fn new(name: String, label: String) -> Option<Self> {
        if name.is_empty() || name.chars().count() > MAX_ENDPOINT_TEXT {
            return None;
        }
        let mut label = if label.is_empty() {
            name.clone()
        } else {
            label
        };
        if let Some((end, _)) = label.char_indices().nth(MAX_ENDPOINT_TEXT) {
            label.truncate(end);
        }
        Some(Self { name, label })
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceRuntime {
    Off,
    Active,
    Bypassed,
    Recovering,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceSettings {
    pub suppression: Suppression,
    #[serde(
        default,
        skip_serializing_if = "SuppressionLevel::is_balanced",
        deserialize_with = "bounds::level"
    )]
    pub level: SuppressionLevel,
    #[serde(default, skip_serializing_if = "VoiceChainConfig::is_default")]
    pub voice_chain: VoiceChainConfig,
    #[serde(deserialize_with = "bounds::gains")]
    pub eq_db: [i8; 3],
}
impl VoiceSettings {
    pub fn enabled(&self) -> bool {
        self.suppression != Suppression::None
            || self.voice_chain.high_pass
            || self.voice_chain.auto_leveling
            || self.voice_chain.voice_gate_expander
            || self.eq_db != [0; 3]
    }
}
fn default_true() -> bool {
    true
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceChainConfig {
    #[serde(default = "default_true")]
    pub high_pass: bool,
    #[serde(default = "default_true")]
    pub voice_gate_expander: bool,
    #[serde(default = "default_true")]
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
impl VoiceChainConfig {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Suppression {
    #[default]
    None,
    Rnnoise,
    DeepFilterNet,
    DpdfNet,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SuppressionLevel {
    Light,
    #[default]
    Balanced,
    Max,
    CustomDb(u8),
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
            Self::CustomDb(db) => f32::from(db.clamp(3, 100)),
        }
    }
}
mod bounds {
    use super::SuppressionLevel;
    use serde::{Deserialize, Deserializer, de::Error};

    fn check<E: Error>(text: String, max: usize) -> Result<String, E> {
        if text.is_empty() || text.chars().count() > max {
            return Err(E::custom(format!("text must be 1 to {max} characters")));
        }
        Ok(text)
    }

    pub fn text<'de, D: Deserializer<'de>, const MAX: usize>(d: D) -> Result<String, D::Error> {
        check(String::deserialize(d)?, MAX)
    }

    pub fn optional_text<'de, D: Deserializer<'de>, const MAX: usize>(
        d: D,
    ) -> Result<Option<String>, D::Error> {
        Option::<String>::deserialize(d)?
            .map(|text| check(text, MAX))
            .transpose()
    }

    pub fn gains<'de, D: Deserializer<'de>>(d: D) -> Result<[i8; 3], D::Error> {
        let gains = <[i8; 3]>::deserialize(d)?;
        if gains.iter().any(|gain| !(-12..=12).contains(gain)) {
            return Err(D::Error::custom("EQ gains must be within ±12 dB"));
        }
        Ok(gains)
    }

    pub fn level<'de, D: Deserializer<'de>>(d: D) -> Result<SuppressionLevel, D::Error> {
        let value = SuppressionLevel::deserialize(d)?;
        if matches!(value, SuppressionLevel::CustomDb(db) if !(3..=100).contains(&db)) {
            return Err(D::Error::custom("custom level must be 3 to 100 dB"));
        }
        Ok(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mdns_host_is_the_start_of_the_fingerprint() {
        assert_eq!(
            mdns_host(&"0123456789abcdef".repeat(4)).as_deref(),
            Some("omamic-0123456789abcdef.local")
        );
        assert_eq!(mdns_host("abc"), None);
    }

    #[test]
    fn active_close_codes_keep_their_wire_values() {
        assert_eq!(u64::from(close::ENDED), 0);
        assert_eq!(close::NO_COMMON_PROTOCOL, 0x100 + 120);
    }

    #[test]
    fn voice_settings_high_pass_only_is_enabled() {
        let only_high_pass = VoiceSettings {
            suppression: Suppression::None,
            voice_chain: VoiceChainConfig {
                high_pass: true,
                voice_gate_expander: false,
                auto_leveling: false,
            },
            eq_db: [0; 3],
            ..VoiceSettings::default()
        };
        assert!(only_high_pass.enabled());
        let all_off = VoiceSettings {
            voice_chain: VoiceChainConfig {
                high_pass: false,
                voice_gate_expander: false,
                auto_leveling: false,
            },
            ..only_high_pass
        };
        assert!(!all_off.enabled());
    }

    #[test]
    fn every_output_with_a_sendable_name_truncates_whatever_its_label() {
        let named = |label: &str| Endpoint::new("out".into(), label.into()).unwrap();
        assert_eq!(named("").label, "out");
        let long = named(&"ñ".repeat(MAX_ENDPOINT_TEXT + 1));
        assert_eq!(long.label.chars().count(), MAX_ENDPOINT_TEXT);
        let wide = Endpoint::new("スピーカー".repeat(50), "スピーカー".into()).unwrap();
        assert_eq!(wide.label.chars().count(), "スピーカー".chars().count());
        assert!(Endpoint::new(String::new(), "Speakers".into()).is_none());
        assert!(Endpoint::new("x".repeat(MAX_ENDPOINT_TEXT + 1), "Speakers".into()).is_none());
    }

    #[test]
    fn suppression_level_and_chain_are_optional_and_bounded() {
        let plain = r#"{"suppression":"none","eq_db":[0,0,0]}"#;
        let settings: VoiceSettings = serde_json::from_str(plain).unwrap();
        assert_eq!(settings.level, SuppressionLevel::Balanced);
        assert_eq!(settings.voice_chain, VoiceChainConfig::default());
        assert_eq!(serde_json::to_string(&settings).unwrap(), plain);
        let custom: VoiceSettings =
            serde_json::from_str(r#"{"suppression":"deep_filter_net","level":{"custom_db":40},"voice_chain":{"high_pass":false},"eq_db":[0,0,0]}"#)
                .unwrap();
        assert_eq!(custom.level, SuppressionLevel::CustomDb(40));
        assert_eq!(custom.level.atten_lim_db(), 40.0);
        assert!(!custom.voice_chain.high_pass);
        assert!(custom.voice_chain.voice_gate_expander);
        assert!(
            serde_json::from_str::<VoiceSettings>(r#"{"level":{"custom_db":2},"eq_db":[0,0,0]}"#)
                .is_err()
        );
        assert!(serde_json::from_str::<VoiceSettings>(r#"{"eq_db":[13,0,0]}"#).is_err());
    }

    #[test]
    fn framing_and_validation() {
        let config = Config {
            stream: Stream::Mic,
            epoch: NonZeroU32::MIN,
        };
        let mut packet = [0; HEADER + 1];
        Header {
            config,
            sequence: u32::MAX,
            timestamp: 480,
            redundant: false,
        }
        .write(&mut packet)
        .unwrap();
        assert_eq!(packet[0], 3);
        assert_eq!(
            Header::parse(&packet, config, 1100).unwrap().0.sequence,
            u32::MAX
        );
        packet[0] = 2;
        assert!(Header::parse(&packet, config, 1100).is_err());
        packet[0] = 3;
        packet[1] = FLAG_KNOWN + 1;
        assert!(Header::parse(&packet, config, 1100).is_err());
        packet[1] = FLAG_REDUNDANT;
        let (header, _) = Header::parse(&packet, config, 1100).unwrap();
        assert!(header.redundant);
        packet[1] = 0;
        packet[7] = 2;
        assert!(Header::parse(&packet, config, 1100).is_err());
        assert!(Header::parse(&packet[..HEADER], config, 1100).is_err());
        let playback = Config {
            stream: Stream::Playback,
            ..config
        };
        assert!(Header::parse(&packet, playback, 1100).is_err());
    }

    use proptest::prelude::*;

    proptest! {
        #[test]
        fn arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..2048)) {
            let config = Config { stream: Stream::Mic, epoch: NonZeroU32::MIN };
            let _ = Header::parse(&bytes, config, MAX_DATAGRAM);
        }
    }
}
