//! Validate exactly the WGSL sources the browser receives.

use naga::valid::{Capabilities, ValidationFlags, Validator};

fn main() {
    for name in ["quad", "blur", "glow", "pages", "glyphs"] {
        let path = format!("src/shaders/{name}.wgsl");
        println!("cargo:rerun-if-changed={path}");
        let source = std::fs::read_to_string(&path).expect("read WGSL");
        let module = naga::front::wgsl::parse_str(&source)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string_with_path(&source, &path)));
        Validator::new(ValidationFlags::all(), Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string_with_path(&source, &path)));
    }
}
