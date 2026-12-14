use crate::protocol::{Config, FRAME, HEADER, Header, MAX_DATAGRAM, Stream};
use opusic_c::{Application, Bitrate, Channels, SampleRate};
use std::time::{Duration, Instant};

/// Decoder complexity at which libopus 1.6 uses the DNN-based packet loss
/// concealment instead of the old fallback synthesizer.
const DEEP_PLC_COMPLEXITY: u8 = 5;
/// A redundant tail carries a two-byte length. It may be any frame that
/// fits a datagram: stereo frames at high bitrate pass 255 bytes, so one
/// byte is not enough.
const MAX_TAIL: usize = MAX_DATAGRAM - HEADER;

fn channels(stream: Stream) -> Channels {
    match stream {
        Stream::Mic => Channels::Mono,
        Stream::Playback => Channels::Stereo,
    }
}

/// Splits a media payload into its primary frame and, when the header said
/// the packet carries one, the redundant copy of the previous frame.
/// Layout: `[primary frame][previous frame][previous length as u16]`.
pub fn payload_parts(
    payload: &[u8],
    redundant: bool,
) -> Result<(&[u8], Option<&[u8]>), &'static str> {
    if !redundant {
        return Ok((payload, None));
    }
    if payload.len() < 5 {
        return Err("malformed redundant payload");
    }
    let tail =
        u16::from_be_bytes(payload[payload.len() - 2..].try_into().expect("two bytes")) as usize;
    if tail == 0 || payload.len() <= tail + 2 {
        return Err("malformed redundant payload");
    }
    let body = payload.len() - 2 - tail;
    Ok((&payload[..body], Some(&payload[body..body + tail])))
}

pub struct Encoder {
    encoder: opusic_c::Encoder,
    config: Config,
    sequence: u32,
    timestamp: u64,
    bitrate: i32,
    adapted_at: Instant,
    /// The previous frame's payload, sent again with the next packet.
    previous: Option<(usize, [u8; MAX_TAIL])>,
}
impl Encoder {
    pub fn try_new(config: Config) -> Result<Self, &'static str> {
        Self::try_new_at(config, Instant::now())
    }
    /// Creates an encoder whose adaptation clock starts at `now`, so tests
    /// can drive `adapt` deterministically.
    pub fn try_new_at(config: Config, now: Instant) -> Result<Self, &'static str> {
        // CELT-only: these bitrates never select SILK, and the other
        // applications add 4 ms of encoder lookahead for mode switching.
        let bitrate = config.stream.max_bitrate();
        let mut encoder = opusic_c::Encoder::new(
            channels(config.stream),
            SampleRate::Hz48000,
            Application::LowDelay,
        )
        .map_err(|_| "Opus encoder")?;
        encoder
            .set_bitrate(Bitrate::Value(bitrate as u32))
            .map_err(|_| "Opus bitrate")?;
        encoder.set_vbr(true).map_err(|_| "Opus vbr")?;
        encoder.set_vbr_constraint(true).map_err(|_| "Opus vbr")?;
        encoder.set_dtx(false).map_err(|_| "Opus dtx")?;
        encoder.set_complexity(7).map_err(|_| "Opus complexity")?;
        // No in-band FEC: CELT-only frames carry no decodable FEC
        // redundancy, so Mode1 plus a loss hint was a no-op. Loss recovery
        // is the custom redundant tail in encode below plus libopus DNN
        // packet-loss concealment on empty decode.
        Ok(Self {
            encoder,
            config,
            sequence: 0,
            timestamp: 0,
            bitrate,
            adapted_at: now,
            previous: None,
        })
    }
    /// Follows congestion: a packet the transport dropped lowers the bitrate
    /// at most once a second, and ten seconds without drops raise it again.
    pub fn adapt(&mut self, sent: bool, now: Instant) -> Result<(), &'static str> {
        let since = now
            .checked_duration_since(self.adapted_at)
            .unwrap_or_default();
        if !sent && since > Duration::from_secs(1) {
            self.reduce_bitrate()?;
        } else if sent && since > Duration::from_secs(10) {
            self.recover_bitrate()?;
        } else {
            return Ok(());
        }
        self.adapted_at = now;
        Ok(())
    }
    fn reduce_bitrate(&mut self) -> Result<(), &'static str> {
        let next = (self.bitrate * 4 / 5).max(self.config.stream.min_bitrate());
        self.encoder
            .set_bitrate(Bitrate::Value(next as u32))
            .map_err(|_| "Opus bitrate")?;
        self.bitrate = next;
        Ok(())
    }
    fn recover_bitrate(&mut self) -> Result<(), &'static str> {
        let next = (self.bitrate * 5 / 4).min(self.config.stream.max_bitrate());
        self.encoder
            .set_bitrate(Bitrate::Value(next as u32))
            .map_err(|_| "Opus bitrate")?;
        self.bitrate = next;
        Ok(())
    }
    /// Smallest datagram `encode` can take at the current bitrate: header
    /// plus one second of media at `bitrate` bits/s over 8000 (10 ms frames).
    pub fn min_frame_bytes(&self) -> usize {
        HEADER + self.bitrate as usize / 800
    }

    /// Whether `limit` can carry even the smallest frame right now. A
    /// transiently tight path limit fails this check: callers drop the frame
    /// and step the bitrate down instead of failing the session.
    pub fn fits(&self, limit: usize) -> bool {
        limit >= self.min_frame_bytes()
    }

    /// Encodes one frame into `[header][primary][previous length][previous]`,
    /// repeating the last frame so a single lost datagram costs nothing. A
    /// tail too long or a path too small simply ships without it.
    pub fn encode(
        &mut self,
        pcm: &[f32],
        packet: &mut [u8],
        path_limit: usize,
    ) -> Result<usize, &'static str> {
        let limit = packet.len().min(path_limit).min(MAX_DATAGRAM);
        if limit < self.min_frame_bytes() || pcm.len() != FRAME * self.config.channels() {
            return Err("codec frame/limit");
        }
        let size = self
            .encoder
            .encode_float_to_slice(pcm, &mut packet[HEADER..limit])
            .map_err(|_| "Opus encode")?;
        let redundant = self
            .previous
            .as_ref()
            .is_some_and(|(len, _)| HEADER + size + 2 + len <= limit);
        Header {
            config: self.config,
            sequence: self.sequence,
            timestamp: self.timestamp,
            redundant,
        }
        .write(packet)?;
        let mut total = HEADER + size;
        if redundant {
            let (len, data) = self.previous.as_ref().expect("checked above");
            packet[total..total + len].copy_from_slice(&data[..*len]);
            packet[total + len..total + len + 2].copy_from_slice(&(*len as u16).to_be_bytes());
            total += 2 + len;
        }
        if size <= MAX_TAIL {
            let mut stash = (size, [0; MAX_TAIL]);
            stash.1[..size].copy_from_slice(&packet[HEADER..HEADER + size]);
            self.previous = Some(stash);
        } else {
            self.previous = None;
        }
        self.sequence = self.sequence.wrapping_add(1);
        self.timestamp = self.timestamp.wrapping_add(FRAME as u64);
        Ok(total)
    }
}

pub struct Decoder {
    decoder: opusic_c::Decoder,
    channels: usize,
}
impl Decoder {
    pub fn reset(&mut self) {
        let _ = self.decoder.reset();
    }
    pub fn try_new(config: Config) -> Result<Self, &'static str> {
        let mut decoder = opusic_c::Decoder::new(channels(config.stream), SampleRate::Hz48000)
            .map_err(|_| "Opus decoder")?;
        decoder
            .set_complexity(DEEP_PLC_COMPLEXITY)
            .map_err(|_| "Opus complexity")?;
        Ok(Self {
            decoder,
            channels: config.channels(),
        })
    }
    pub fn decode(&mut self, packet: &[u8], out: &mut [f32]) -> Result<(), &'static str> {
        self.decode_packet(packet, out)
    }
    fn decode_packet(&mut self, packet: &[u8], out: &mut [f32]) -> Result<(), &'static str> {
        if out.len() != FRAME * self.channels {
            return Err("decode buffer");
        }
        if !packet.is_empty()
            && self
                .decoder
                .get_nb_samples(packet)
                .map_err(|_| "Opus packet")?
                != FRAME
        {
            return Err("Opus duration");
        }
        let frames = self
            .decoder
            .decode_float_to_slice(packet, out, false)
            .map_err(|_| "Opus decode")?;
        if frames != FRAME {
            return Err("Opus duration");
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::num::NonZeroU32;
    #[test]
    fn congestion_bitrate_recovers_to_original_ceiling() {
        for stream in Stream::ALL {
            let mut encoder = Encoder::try_new(Config {
                stream,
                epoch: NonZeroU32::MIN,
            })
            .unwrap();
            let original = encoder.bitrate;
            for _ in 0..8 {
                encoder.reduce_bitrate().unwrap();
            }
            assert!(encoder.bitrate < original);
            for _ in 0..16 {
                encoder.recover_bitrate().unwrap();
            }
            assert_eq!(encoder.bitrate, original);
        }
    }
    #[test]
    fn balanced_packet_bounds() {
        for stream in Stream::ALL {
            let config = Config {
                stream,
                epoch: NonZeroU32::MIN,
            };
            let mut encoder = Encoder::try_new(config).unwrap();
            let mut decoder = Decoder::try_new(config).unwrap();
            let pcm = [0.1; FRAME * 2];
            let mut decoded = [0.0; FRAME * 2];
            let mut packet = [0; MAX_DATAGRAM];
            for limit in [MAX_DATAGRAM, 576, 576, 576, 576, 576] {
                let len = encoder
                    .encode(&pcm[..FRAME * config.channels()], &mut packet, limit)
                    .unwrap();
                assert!(len <= limit);
                let (header, payload) = Header::parse(&packet[..len], config, limit).unwrap();
                let (primary, _) = payload_parts(payload, header.redundant).unwrap();
                decoder
                    .decode(primary, &mut decoded[..FRAME * config.channels()])
                    .unwrap();
                encoder.reduce_bitrate().unwrap();
            }
            assert!(
                encoder
                    .encode(&pcm[..FRAME * config.channels()], &mut packet, HEADER)
                    .is_err()
            );
        }
    }
    #[test]
    fn a_tight_path_limit_fails_fits_instead_of_encoding() {
        for stream in Stream::ALL {
            let config = Config {
                stream,
                epoch: NonZeroU32::MIN,
            };
            let mut encoder = Encoder::try_new(config).unwrap();
            let pcm = [0.0; FRAME * 2];
            let pcm = &pcm[..FRAME * config.channels()];
            let mut packet = [0; MAX_DATAGRAM];
            // A zero/tight path MTU cannot carry any frame, at any bitrate:
            // callers use fits() to drop the frame gracefully (step the
            // bitrate down) rather than letting encode's Err kill the session.
            assert!(!encoder.fits(0));
            assert!(!encoder.fits(50));
            assert!(encoder.encode(pcm, &mut packet, 0).is_err());
            assert!(encoder.encode(pcm, &mut packet, 50).is_err());
            assert!(encoder.fits(MAX_DATAGRAM));
            assert!(encoder.encode(pcm, &mut packet, MAX_DATAGRAM).is_ok());
        }
    }

    #[test]
    fn every_packet_after_the_first_carries_the_previous_frame() {
        let config = Config {
            stream: Stream::Mic,
            epoch: NonZeroU32::MIN,
        };
        let mut encoder = Encoder::try_new(config).unwrap();
        let mut decoder = Decoder::try_new(config).unwrap();
        let mut packet = [0; MAX_DATAGRAM];
        let pcm = [0.05; FRAME];
        let first = encoder.encode(&pcm, &mut packet, MAX_DATAGRAM).unwrap();
        let (header, _) = Header::parse(&packet[..first], config, MAX_DATAGRAM).unwrap();
        assert!(!header.redundant, "the first packet has no previous frame");

        // Second packet: primary frame 1 plus a redundant copy of frame 0.
        let second = encoder.encode(&pcm, &mut packet, MAX_DATAGRAM).unwrap();
        let (header, payload) = Header::parse(&packet[..second], config, MAX_DATAGRAM).unwrap();
        assert!(header.redundant);
        let (primary, tail) = payload_parts(payload, header.redundant).unwrap();
        let tail = tail.expect("flagged packets carry a tail");
        assert!(primary.len() < payload.len());

        // Both parts decode to whole frames.
        let mut out = [0.0; FRAME];
        decoder.decode(primary, &mut out).unwrap();
        decoder.decode(tail, &mut out).unwrap();
    }
    #[test]
    fn a_tight_path_ships_without_redundancy() {
        let config = Config {
            stream: Stream::Mic,
            epoch: NonZeroU32::MIN,
        };
        let mut encoder = Encoder::try_new(config).unwrap();
        let pcm = [0.05; FRAME];
        let mut packet = [0; MAX_DATAGRAM];
        encoder.encode(&pcm, &mut packet, MAX_DATAGRAM).unwrap();
        let plain = encoder.encode(&pcm, &mut packet, MAX_DATAGRAM).unwrap();
        assert!(plain > HEADER);
        // Just enough for one frame at the floor bitrate, no room for a tail.
        let tight = HEADER + encoder.bitrate as usize / 800 + 40;
        let size = encoder.encode(&pcm, &mut packet, tight).unwrap();
        let (header, payload) = Header::parse(&packet[..size], config, tight).unwrap();
        assert!(!header.redundant, "a tail that does not fit is dropped");
        assert!(
            payload_parts(payload, header.redundant)
                .unwrap()
                .1
                .is_none()
        );
    }
    #[test]
    fn malformed_redundant_payload_is_rejected() {
        // Too short to carry a tail length.
        assert!(payload_parts(&[1, 2, 3], true).is_err());
        // Tail length corrupt: zero.
        assert!(payload_parts(&[1, 2, 3, 4, 0, 0], true).is_err());
        // Tail length corrupt: claims more than the payload holds.
        let mut corrupt = vec![1u8; 10];
        corrupt[8..].copy_from_slice(&100u16.to_be_bytes());
        assert!(payload_parts(&corrupt, true).is_err());
        // Non-redundant payloads pass through untouched either way.
        assert_eq!(payload_parts(&[1, 2, 3], false).unwrap().0, [1, 2, 3]);
    }

    #[test]
    fn plc_decode_after_history_runs_cleanly_without_fec_signaling() {
        // CELT-only encoding emits no in-band FEC redundancy (removed as a
        // no-op in 1C); loss recovery is the redundant tail plus libopus
        // DNN PLC on empty decode. Pin that PLC after real history runs
        // cleanly and is not silent.
        let config = Config {
            stream: Stream::Mic,
            epoch: NonZeroU32::MIN,
        };
        let mut encoder = Encoder::try_new(config).unwrap();
        let mut packet = [0u8; MAX_DATAGRAM];
        let frame = |hz: f32| -> [f32; FRAME] {
            std::array::from_fn(|i| {
                (2.0 * std::f32::consts::PI * hz * i as f32 / 48000.0).sin() * 0.2
            })
        };
        let f0 = frame(440.0);
        let l0 = encoder.encode(&f0, &mut packet, MAX_DATAGRAM).unwrap();
        let (h0, pay0) = Header::parse(&packet[..l0], config, MAX_DATAGRAM).unwrap();
        let (prim0, _) = payload_parts(pay0, h0.redundant).unwrap();
        let prim0: Vec<u8> = prim0.to_vec();
        let mut decoder = Decoder::try_new(config).unwrap();
        let mut out = [0.0f32; FRAME];
        decoder.decode(&prim0, &mut out).unwrap();
        let mut plc_out = [0.0f32; FRAME];
        decoder.decode(&[], &mut plc_out).unwrap();
        assert!(plc_out.iter().all(|s| s.is_finite()));
        let rms = (plc_out.iter().map(|x| x * x).sum::<f32>() / FRAME as f32).sqrt();
        assert!(
            rms > 0.01,
            "plc output must not be silent after history: {rms}"
        );
    }
    #[test]
    fn adapt_boundaries_are_exact() {
        let config = Config {
            stream: Stream::Mic,
            epoch: NonZeroU32::MIN,
        };
        let started = Instant::now();
        let mut encoder = Encoder::try_new_at(config, started).unwrap();
        let ceiling = encoder.bitrate;
        // Reduction requires strictly more than one second without a send.
        encoder
            .adapt(false, started + Duration::from_millis(999))
            .unwrap();
        assert_eq!(encoder.bitrate, ceiling);
        encoder
            .adapt(false, started + Duration::from_millis(1_000))
            .unwrap();
        assert_eq!(encoder.bitrate, ceiling);
        let dropped_at = started + Duration::from_millis(1_001);
        encoder.adapt(false, dropped_at).unwrap();
        let reduced = encoder.bitrate;
        assert!(reduced < ceiling);
        // Recovery requires strictly more than ten clean seconds.
        encoder
            .adapt(true, dropped_at + Duration::from_millis(9_999))
            .unwrap();
        assert_eq!(encoder.bitrate, reduced);
        encoder
            .adapt(true, dropped_at + Duration::from_millis(10_000))
            .unwrap();
        assert_eq!(encoder.bitrate, reduced);
        encoder
            .adapt(true, dropped_at + Duration::from_millis(10_001))
            .unwrap();
        assert!(encoder.bitrate > reduced);
    }

    #[test]
    fn adapt_follows_the_injected_clock() {
        let config = Config {
            stream: Stream::Mic,
            epoch: NonZeroU32::MIN,
        };
        let started = Instant::now();
        let mut encoder = Encoder::try_new_at(config, started).unwrap();
        let ceiling = encoder.bitrate;
        encoder
            .adapt(false, started + Duration::from_millis(500))
            .unwrap();
        assert_eq!(encoder.bitrate, ceiling, "no drop inside one second");
        let dropped_at = started + Duration::from_millis(1_001);
        encoder.adapt(false, dropped_at).unwrap();
        let reduced = encoder.bitrate;
        assert!(
            reduced < ceiling,
            "a drop after one second lowers the bitrate"
        );
        encoder
            .adapt(true, dropped_at + Duration::from_secs(9))
            .unwrap();
        assert_eq!(encoder.bitrate, reduced, "no recovery inside ten seconds");
        encoder
            .adapt(true, dropped_at + Duration::from_millis(10_001))
            .unwrap();
        assert!(encoder.bitrate > reduced, "ten clean seconds recover");
        let adapted = encoder.adapted_at;
        let recovered = encoder.bitrate;
        encoder.adapt(false, started).unwrap();
        assert_eq!(
            encoder.bitrate, recovered,
            "a backwards clock never panics or adapts"
        );
        assert_eq!(encoder.adapted_at, adapted);
    }

    use proptest::prelude::*;

    proptest! {
        #[test]
        fn opus_encode_decode_proptest(
            samples in prop::collection::vec(-1.0f32..1.0f32, FRAME)
        ) {
            let config = Config { stream: Stream::Mic, epoch: NonZeroU32::MIN };
            let mut encoder = Encoder::try_new(config).unwrap();
            let mut decoder = Decoder::try_new(config).unwrap();
            let mut packet = [0u8; MAX_DATAGRAM];
            let len = encoder.encode(&samples, &mut packet, MAX_DATAGRAM).unwrap();
            prop_assert!(len <= MAX_DATAGRAM);
            prop_assert!(len > HEADER);

            let (header, payload) = Header::parse(&packet[..len], config, MAX_DATAGRAM).unwrap();
            prop_assert_eq!(header.config, config);
            let (primary, _) = payload_parts(payload, header.redundant).unwrap();

            let mut output = [0.0f32; FRAME];
            decoder.decode(primary, &mut output).unwrap();
            prop_assert!(output.iter().all(|s| s.is_finite()));
        }
    }
}
