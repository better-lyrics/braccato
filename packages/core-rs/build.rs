//! Validate exactly the WGSL sources the browser receives.

use naga::valid::{Capabilities, ValidationFlags, Validator};
#[cfg(all(feature = "native-text", not(feature = "full-dictionaries")))]
use std::path::Path;

fn main() {
    #[cfg(all(feature = "native-text", not(feature = "full-dictionaries")))]
    extract_thai(Path::new(&std::env::var_os("OUT_DIR").expect("OUT_DIR")));
    for name in ["quad", "blur", "pages", "glyphs"] {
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

// The automatic module needs one of ICU's five segmentation dictionaries.
// Resolve it on the build host so the other four never reach the WASM linker.
#[cfg(all(feature = "native-text", not(feature = "full-dictionaries")))]
fn extract_thai(out: &Path) {
    use icu_provider::prelude::*;
    use icu_segmenter::provider::{Baked, DictionaryBreakData, SegmenterDictionaryExtendedV2};

    let response: DataResponse<SegmenterDictionaryExtendedV2> = Baked
        .load(DataRequest {
            id: DataIdentifierBorrowed::for_marker_attributes(DataMarkerAttributes::from_str_or_panic("thaidict")),
            ..Default::default()
        })
        .expect("ICU Thai segmentation dictionary");
    let DictionaryBreakData::ZeroTrie { alphabet, trie } = response.payload.get() else {
        panic!("Unexpected ICU Thai dictionary format");
    };
    let ranges: Vec<_> = alphabet.iter_ranges().flat_map(|r| [*r.start(), r.end() + 1]).collect();
    std::fs::write(out.join("thai-alphabet.rs"), format!("{ranges:?}")).unwrap();
    std::fs::write(out.join("thai.trie"), trie.store.as_bytes()).unwrap();
}
