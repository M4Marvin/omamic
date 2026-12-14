use fframes::{
    AudioData, CombinedMediaProvider, DynamicMediaProvider, EncoderOptions, MediaProvider,
    RenderOptions, cli,
};
use fframes_media::{ImageData, PreloadedAudioData, VideoMedia};
use fframes_skia_renderer::{
    SkiaFFramesRenderer, SkiaPipelineConcurrencyPolicy, SkiaPipelineConfig,
    vulkan::SkiaVulkanCtx,
};
use omamic_launch::{Assets, OmamicLaunchMedia, OmamicLaunchVideo, HEIGHT, WIDTH};
use std::borrow::Cow;
use std::collections::HashMap;
use std::path::Path;
use std::process::ExitCode;

/// Minimal WAV loader for the optional A/B mics (16-bit PCM only; anything
/// else is treated as absent so the build never crashes on assets).
fn load_wav_mono(path: &str) -> Option<(u32, Vec<f32>)> {
    let bytes = std::fs::read(path).ok()?;
    if &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let mut i = 12;
    let (mut rate, mut channels, mut bits) = (0u32, 0u16, 16u16);
    let mut data: Option<&[u8]> = None;
    while i + 8 <= bytes.len() {
        let id = &bytes[i..i + 4];
        let size = u32::from_le_bytes(bytes[i + 4..i + 8].try_into().ok()?) as usize;
        let body = bytes.get(i + 8..i + 8 + size)?;
        match id {
            b"fmt " => {
                channels = u16::from_le_bytes(body[2..4].try_into().ok()?);
                rate = u32::from_le_bytes(body[4..8].try_into().ok()?);
                bits = u16::from_le_bytes(body[14..16].try_into().ok()?);
            }
            b"data" => data = Some(body),
            _ => {}
        }
        i += 8 + size + (size % 2);
    }
    let data = data.filter(|_| bits == 16 && rate > 0 && channels > 0)?;
    let samples: Vec<f32> = data
        .chunks_exact(2 * channels as usize)
        .map(|c| {
            let mix: i32 = c
                .chunks_exact(2)
                .map(|s| i16::from_le_bytes(s.try_into().unwrap()) as i32)
                .sum::<i32>();
            mix as f32 / (channels as f32 * 32768.0)
        })
        .collect();
    (!samples.is_empty()).then_some((rate, samples))
}

/// Probe `assets/` and build a runtime media provider for whatever exists.
fn load_assets() -> (Assets, Option<DynamicMediaProvider<'static>>) {
    let mut flags = Assets::default();
    let mut audio = HashMap::new();
    let mut images: HashMap<String, ImageData<'static>> = HashMap::new();
    let mut videos = HashMap::new();

    for (name, flag) in
        [("clip-fail.mp4", &mut flags.fail_clip), ("clip-fix.mp4", &mut flags.fix_clip)]
    {
        let p = format!("assets/{name}");
        if Path::new(&p).exists() {
            videos.insert(name.to_string(), VideoMedia { metadata: None, path: p.into() });
            *flag = true;
        }
    }
    for (name, flag) in [("audio-raw.wav", &mut flags.raw), ("audio-clean.wav", &mut flags.clean)] {
        if let Some((rate, samples)) = load_wav_mono(&format!("assets/{name}")) {
            audio.insert(
                name.to_string(),
                AudioData::Preloaded(PreloadedAudioData {
                    samples: Cow::Owned(samples),
                    sample_rate: rate,
                    right: None,
                }),
            );
            *flag = true;
        }
    }
    for (i, name) in ["superwhisper", "wispr-flow", "hex"].iter().enumerate() {
        for ext in ["png", "jpg"] {
            let p = format!("assets/logos/{name}.{ext}");
            if let Ok(bytes) = std::fs::read(&p) {
                let leaked: &'static [u8] = Box::leak(bytes.into_boxed_slice());
                if let Ok(img) = ImageData::new_from_bytes(&p, leaked) {
                    images.insert(format!("logos/{name}.{ext}"), img);
                    flags.logos[i] = true;
                }
                break;
            }
        }
    }

    if audio.is_empty() && images.is_empty() && videos.is_empty() {
        return (flags, None);
    }
    (flags, Some(DynamicMediaProvider::new(audio, images, HashMap::new(), videos, vec![])))
}

fn main() -> ExitCode {
    let args = cli::parse::<()>();
    let static_media = OmamicLaunchMedia::new().expect("media");
    let (assets, dynamic) = load_assets();
    let _ = omamic_launch::RUNTIME_ASSETS.set(assets);

    let video = OmamicLaunchVideo::new(&static_media, assets);
    let gpu = SkiaVulkanCtx::new(WIDTH, HEIGHT).expect("GPU context");

    // Static (embedded fonts) + runtime assets, with () as the no-assets stub.
    let no_assets = ();
    let second: &dyn MediaProvider = match dynamic.as_ref() {
        Some(d) => d,
        None => &no_assets,
    };
    let combined = CombinedMediaProvider::from([&static_media as &dyn MediaProvider, second]);
    let media: &dyn MediaProvider = &combined;

    cli::new(
        &video,
        RenderOptions {
            media: Some(media),
            video_encoder_options: EncoderOptions {
                preferred_encoder: Some("libx264"),
                codec_params: Some(&[("crf", "20"), ("preset", "medium"), ("tune", "animation")]),
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .args(args)
    // Frame previews (frame, strip, onion, snapshot) render with the same Skia backend.
    .backend(
        SkiaFFramesRenderer::new_vulkan(
            &gpu,
            SkiaPipelineConfig {
                concurrency_policy: SkiaPipelineConcurrencyPolicy::MaxPerformance,
                ..Default::default()
            },
        )
        .expect("skia renderer"),
    )
    // `preview` opens the real-time GPU player.
    .preview(fframes_native_player::cli_preview)
    .run()
}
