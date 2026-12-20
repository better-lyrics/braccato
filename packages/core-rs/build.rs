//! Validate exactly the WGSL sources the browser receives.

use naga::valid::{Capabilities, ValidationFlags, Validator};

fn main() {
    for name in ["quad", "blur", "glow", "pages", "glyphs", "glyphs_texture"] {
        let shader = if name == "glyphs_texture" { "glyphs" } else { name };
        let path = format!("src/shaders/{shader}.wgsl");
        println!("cargo:rerun-if-changed={path}");
        let source = std::fs::read_to_string(&path).expect("read WGSL");
        let source = if shader == "glyphs" {
            let input = if name == "glyphs" {
                "@group(0) @binding(0) var<storage, read> records: array<vec4<u32>>;
                 fn load_record(i: u32) -> vec4<u32> { return records[i]; }"
            } else {
                "@group(0) @binding(0) var records: texture_2d<u32>;
                 fn load_record(i: u32) -> vec4<u32> { let width = textureDimensions(records).x;
                   return textureLoad(records, vec2<u32>(i % width, i / width), 0); }"
            };
            let combined = format!("{input}\n{source}");
            let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
            std::fs::write(out.join(format!("{name}.wgsl")), &combined).unwrap();
            combined
        } else {
            source
        };
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string_with_path(&source, &path)));
        Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string_with_path(&source, &path)));
        #[cfg(feature = "webgl")]
        {
            let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
            std::fs::write(out.join(format!("{name}.ir")), postcard::to_allocvec(&module).unwrap()).unwrap();
        }
    }
}
