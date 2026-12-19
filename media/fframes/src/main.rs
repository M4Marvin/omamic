#[cfg(all(
    not(test),
    feature = "dynamic-linking",
    any(target_os = "macos", target_os = "linux"),
    not(target_feature = "crt-static"),
))]
use fframes_dylib as _;

use std::{env, path::PathBuf, process::ExitCode};

use fframes::{
    AudioData, CombinedMediaProvider, DynamicMediaProvider, EncoderOptions, MediaProvider,
    RenderOptions, StaticMediaProvider, cli,
};
use fframes_media::PreloadedAudioData;
use fframes_skia_renderer::{
    SkiaFFramesRenderer, SkiaPipelineConcurrencyPolicy, SkiaPipelineConfig,
    vulkan::SkiaVulkanCtx,
};
use omamic_launch::{HEIGHT, LaunchMedia, OmamicLaunchVideo, WIDTH, tokens::FONT_SANS};

fn load_optional_vo() -> Option<DynamicMediaProvider<'static>> {
    let raw = env::var_os("OMAMIC_VO_WAV")?;
    if raw.is_empty() {
        return None;
    }
    let path = PathBuf::from(raw);
    if !path.is_file() {
        eprintln!(
            "OMAMIC_VO_WAV={} does not exist; rendering silent master.",
            path.display()
        );
        return None;
    }
    let preloaded = PreloadedAudioData::decode_raw_file_stereo(None, &path)
        .unwrap_or_else(|err| panic!("failed to decode OMAMIC_VO_WAV ({}): {err:?}", path.display()));
    Some(DynamicMediaProvider::default().with_audio("vo.wav", AudioData::Preloaded(preloaded)))
}

fn main() -> ExitCode {
    let args = cli::parse::<()>();
    let static_media = LaunchMedia::prepare().expect("embedded media");
    let vo_media = load_optional_vo();
    let vo_attached = vo_media.is_some();

    let combined_media;
    let media_provider: &dyn MediaProvider<'_> = match vo_media.as_ref() {
        Some(vo) => {
            combined_media = CombinedMediaProvider::from([
                &static_media as &dyn MediaProvider<'_>,
                vo as &dyn MediaProvider<'_>,
            ]);
            &combined_media
        }
        None => &static_media,
    };

    let video = OmamicLaunchVideo::new(&static_media, vo_attached);
    let gpu = SkiaVulkanCtx::new(WIDTH, HEIGHT).expect("Vulkan GPU context");

    cli::new(
        &video,
        RenderOptions {
            media: Some(media_provider),
            default_font: FONT_SANS,
            video_encoder_options: EncoderOptions {
                preferred_encoder: Some("libx264"),
                codec_params: Some(&[("crf", "18"), ("preset", "medium"), ("tune", "animation")]),
                ..Default::default()
            },
            ..Default::default()
        },
    )
    .args(args)
    .backend(
        SkiaFFramesRenderer::new_vulkan(
            &gpu,
            SkiaPipelineConfig {
                concurrency_policy: SkiaPipelineConcurrencyPolicy::MaxPerformance,
                ..Default::default()
            },
        )
        .expect("skia vulkan renderer"),
    )
    .preview(fframes_native_player::cli_preview)
    .default_output("omamic-launch.mp4")
    .run()
}
