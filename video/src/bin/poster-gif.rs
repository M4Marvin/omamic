use fframes::{MediaProvider, RenderOptions, cli};
use omamic_launch::{OmamicLaunchMedia, PosterGifVideo};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args = cli::parse::<()>();
    let media = OmamicLaunchMedia::new().expect("media");
    let video = PosterGifVideo::new();
    cli::new(
        &video,
        RenderOptions {
            media: Some(&media as &dyn MediaProvider),
            ..Default::default()
        },
    )
    .args(args)
    .run()
}
