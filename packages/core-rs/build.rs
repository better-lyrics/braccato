//! Validate exactly the WGSL sources the browser receives.

use naga::valid::{Capabilities, ValidationFlags, Validator};

fn main() {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        dictionaries();
    }
    for name in ["quad", "blur", "glow", "pages", "background", "background-native", "glyphs", "glyphs_texture"] {
        let shader = match name {
            "glyphs_texture" => "glyphs",
            "background-native" => "background",
            _ => name,
        };
        let path = format!("src/shaders/{shader}.wgsl");
        println!("cargo:rerun-if-changed={path}");
        let source = std::fs::read_to_string(&path).expect("read WGSL");
        let source = if matches!(shader, "quad" | "glow") {
            let mut combined = source;
            for shared in ["src/shaders/mask.wgsl", "src/shaders/ink.wgsl"] {
                println!("cargo:rerun-if-changed={shared}");
                combined.push('\n');
                combined.push_str(&std::fs::read_to_string(shared).expect("read shared WGSL"));
            }
            let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
            std::fs::write(out.join(format!("{name}.wgsl")), &combined).unwrap();
            combined
        } else if shader == "background" {
            let colors = "src/shaders/color.wgsl";
            println!("cargo:rerun-if-changed={colors}");
            let input = if name == "background" {
                "src/shaders/background-web.wgsl"
            } else {
                "src/shaders/background-native.wgsl"
            };
            println!("cargo:rerun-if-changed={input}");
            let combined = format!(
                "{source}\n{}\n{}",
                std::fs::read_to_string(input).unwrap(),
                std::fs::read_to_string(colors).unwrap()
            );
            if name == "background-native" {
                let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
                std::fs::write(out.join("background-native.wgsl"), &combined).unwrap();
            }
            combined
        } else if shader == "glyphs" {
            let input = if name == "glyphs" {
                "@group(0) @binding(0) var<storage, read> records: array<vec4<u32>>;
                 fn load(i: u32) -> vec4<u32> { return records[i]; }"
            } else {
                "@group(0) @binding(0) var records: texture_2d<u32>;
                 fn load(i: u32) -> vec4<u32> { let width = textureDimensions(records).x;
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
        Validator::new(
            ValidationFlags::all(),
            if name == "background" { Capabilities::TEXTURE_EXTERNAL } else { Capabilities::empty() },
        )
        .validate(&module)
        .unwrap_or_else(|e| panic!("{}", e.emit_to_string_with_path(&source, &path)));
        #[cfg(feature = "webgl")]
        {
            let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
            std::fs::write(out.join(format!("{name}.ir")), postcard::to_allocvec(&module).unwrap()).unwrap();
        }
    }
}

fn dictionaries() {
    use icu_provider::prelude::*;
    use icu_segmenter::provider::{
        Baked, DictionaryBreakData, SegmenterDictionaryAutoV2, SegmenterDictionaryExtendedV2,
    };
    use std::{fs, path::PathBuf};

    let dir = PathBuf::from("target/dictionaries");
    fs::create_dir_all(&dir).unwrap();
    let mut entries = String::from("&[");
    for name in ["cjdict", "thaidict", "laodict", "khmerdict", "burmesedict"] {
        let request = DataRequest {
            id: DataIdentifierBorrowed::for_marker_attributes(DataMarkerAttributes::from_str_or_panic(name)),
            ..Default::default()
        };
        let data: DataResponse<SegmenterDictionaryExtendedV2> = if name == "cjdict" {
            DataProvider::<SegmenterDictionaryAutoV2>::load(&Baked, request).unwrap().cast()
        } else {
            Baked.load(request).unwrap()
        };
        let (bytes, alphabet) = match data.payload.get() {
            DictionaryBreakData::Char16Trie(trie) => (trie.data.as_bytes(), vec![]),
            DictionaryBreakData::ZeroTrie { alphabet, trie } => {
                (trie.as_bytes(), alphabet.iter_ranges().flat_map(|r| [*r.start(), r.end() + 1]).collect::<Vec<_>>())
            }
        };
        let path = dir.join(format!("{name}.bin"));
        println!("cargo:rerun-if-changed={}", path.display());
        if fs::read(&path).as_deref().ok() != Some(bytes) {
            fs::write(path, bytes).unwrap();
        }
        entries.push_str(&format!("({name:?}, {}, &{alphabet:?}),", crc32fast::hash(bytes)));
    }
    entries.push(']');
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("dictionaries.rs"), entries).unwrap();
}
