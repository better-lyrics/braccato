//! Render an arbitrary playback time to a transparent PNG or a raw HDR frame, without a window.
#[cfg(target_arch = "wasm32")]
fn main() {}
#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use braccato_core_rs::{
        layout::native::{decode_web_font, Typesetter},
        model::Lyric,
        offscreen::Renderer,
        program::{Host, ThemeProgram, ThemeSource},
        song::{build_song, Decorations},
    };
    use std::{env, fs, io::BufWriter};
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() < 6 {
        return Err(
            "Usage: render lyrics.json theme.css|theme.json seconds width height output.png [--mode scroll|stage|pip|pip-stage] [--hdr (output.rgba16f)] [--paused] [--fullscreen] [--root px] [--page-width px] [--stage-scale ratio] [font.ttf|font.woff2 ...]"
                .into(),
        );
    }
    let lyrics: Vec<Lyric> = serde_json::from_slice(&fs::read(&args[0])?)?;
    let source = fs::read_to_string(&args[1])?;
    let mut host = Host::default();
    let mut scale = None;
    let mut hdr = false;
    let mut paths = vec![];
    let mut options = args[6..].iter();
    while let Some(option) = options.next() {
        match option.as_str() {
            "--mode" => {
                host.mode =
                    serde_json::from_value(serde_json::Value::String(options.next().ok_or("Missing mode")?.clone()))?
            }
            "--page-width" => host.page_width = Some(options.next().ok_or("Missing page width")?.parse()?),
            "--paused" => host.playing = false,
            "--fullscreen" => host.fullscreen = true,
            "--reduced-motion" => host.reduced_motion = true,
            "--hdr" => hdr = true,
            "--root" => host.root = options.next().ok_or("Missing root size")?.parse()?,
            "--stage-scale" => scale = Some(options.next().ok_or("Missing scale")?.parse::<f32>()?),
            name if name.starts_with("--") => return Err(format!("Unknown option {name}").into()),
            _ => paths.push(option),
        }
    }
    if hdr != args[5].ends_with(".rgba16f") {
        return Err("Use --hdr and an .rgba16f path together".into());
    }
    if host.page_width.is_some_and(|w| !w.is_finite() || w <= 0.)
        || !(1. ..=256.).contains(&host.root)
        || scale.is_some_and(|s| !(0.1..=4.).contains(&s))
    {
        return Err("Invalid page width, root size or stage scale".into());
    }
    let sync = braccato_core_rs::model::detect_sync_type(&lyrics, false);
    let (width, height): (u32, u32) = (args[3].parse()?, args[4].parse()?);
    let size = (host.page_width.unwrap_or(width as f32), height as f32);
    let program = if args[1].ends_with(".json") {
        serde_json::from_str::<ThemeSource>(&source)?.select_for_display(sync, host.playing, host.fullscreen, size, hdr)
    } else {
        ThemeProgram::from_stylesheet_for_display(&source, sync, host.playing, host.fullscreen, size, hdr)
    };

    host.stage_scale = scale.unwrap_or_else(|| {
        let (w, h) = (width as f32, height as f32);
        let base = host.root * 3.;
        let fit = if w <= 0.8 * h { (w / 15.).min((h - w * 9. / 16.) / 6.) / base } else { (w / 1920.).min(h / 1080.) };
        fit.max(17. / base).min(1.)
    });
    let song = build_song(
        &lyrics,
        &[],
        &Default::default(),
        &program.settings,
        Decorations { translations: true, romanizations: true },
    );

    let mut files = vec![];
    for path in paths {
        let bytes = fs::read(path)?;
        files.push(if bytes.starts_with(b"wOF2") {
            decode_web_font(&bytes).ok_or("Invalid WOFF2 font")?
        } else {
            bytes
        });
    }
    let fonts = if files.is_empty() { Typesetter::bundled() } else { Typesetter::new(files).ok_or("Invalid font")? };
    let mut renderer = pollster::block_on(Renderer::from_program(song, program, host, fonts, (width, height), hdr))?;
    renderer.render(args[2].parse()?)?;
    let mut rgba = renderer.readback()?;
    if hdr {
        fs::write(&args[5], rgba)?;
        return Ok(());
    }
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let a = pixel[3] as u32;
        if let Some(alpha) = std::num::NonZeroU32::new(a) {
            for c in &mut pixel[..3] {
                *c = ((u32::from(*c) * 255 + a / 2) / alpha).min(255) as u8;
            }
        }
    }
    let mut encoder = png::Encoder::new(BufWriter::new(fs::File::create(&args[5])?), width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(&rgba)?;
    writer.finish()?;
    Ok(())
}
