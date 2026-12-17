//! Render an arbitrary playback time to a transparent PNG, without a window.
#[cfg(target_arch = "wasm32")]
fn main() {}
#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use braccato_core_rs::{
        layout::native::{decode_web_font, Typesetter},
        model::Lyric,
        offscreen::Renderer,
        program::ThemeProgram,
        song::{build_song, Decorations},
    };
    use std::{env, fs, io::BufWriter};
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() < 6 {
        return Err(
            "Usage: render lyrics.json theme.css|theme.json seconds width height output.png [font.ttf|font.woff2 ...]"
                .into(),
        );
    }
    let lyrics: Vec<Lyric> = serde_json::from_slice(&fs::read(&args[0])?)?;
    let source = fs::read_to_string(&args[1])?;
    let program: ThemeProgram = if args[1].ends_with(".json") {
        serde_json::from_str(&source)?
    } else {
        ThemeProgram::from_stylesheet_for(
            &source,
            braccato_core_rs::model::detect_sync_type(&lyrics, false),
            true,
            false,
        )
    };
    let root = 10.;
    let (width, height): (u32, u32) = (args[3].parse()?, args[4].parse()?);
    let theme = program.for_viewport(root, (width as f32, height as f32));
    let song = build_song(
        &lyrics,
        &[],
        &Default::default(),
        &theme.settings,
        Decorations { translations: true, romanizations: true },
    );

    let mut files = vec![];
    for path in &args[6..] {
        let bytes = fs::read(path)?;
        files.push(if bytes.starts_with(b"wOF2") {
            decode_web_font(&bytes).ok_or("Invalid WOFF2 font")?
        } else {
            bytes
        });
    }
    let fonts = if files.is_empty() { Typesetter::bundled() } else { Typesetter::new(files).ok_or("Invalid font")? };
    let mut renderer = pollster::block_on(Renderer::new(song, theme, fonts, (width, height), root))?;
    renderer.render(args[2].parse()?)?;
    let mut rgba = renderer.readback()?;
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
