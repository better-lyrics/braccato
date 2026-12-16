//! The compact font stack supports Thai. Other dictionary scripts use
//! browser fallback. Standalone builds use Parley's full set instead.
use icu_provider::prelude::*;
use icu_segmenter::provider::{DictionaryBreakData, SegmenterDictionaryAutoV2, SegmenterDictionaryExtendedV2};
use zerotrie::ZeroTrieSimpleAscii;
use zerovec::ZeroVec;

pub(super) struct Thai;

impl DataProvider<SegmenterDictionaryAutoV2> for Thai {
    fn load(&self, req: DataRequest) -> Result<DataResponse<SegmenterDictionaryAutoV2>, DataError> {
        Err(DataErrorKind::IdentifierNotFound.with_req(SegmenterDictionaryAutoV2::INFO, req))
    }
}

impl DataProvider<SegmenterDictionaryExtendedV2> for Thai {
    fn load(&self, req: DataRequest) -> Result<DataResponse<SegmenterDictionaryExtendedV2>, DataError> {
        if req.id.marker_attributes.as_str() != "thaidict" {
            return Err(DataErrorKind::IdentifierNotFound.with_req(SegmenterDictionaryExtendedV2::INFO, req));
        }
        let alphabet = icu_collections::codepointinvlist::CodePointInversionList::try_from_u32_inversion_list_slice(
            &include!(concat!(env!("OUT_DIR"), "/thai-alphabet.rs")),
        )
        .unwrap();
        let trie = ZeroTrieSimpleAscii::from_store(ZeroVec::new_borrowed(include_bytes!(concat!(
            env!("OUT_DIR"),
            "/thai.trie"
        ))));
        Ok(DataResponse {
            metadata: Default::default(),
            payload: DataPayload::from_owned(DictionaryBreakData::ZeroTrie { alphabet, trie }),
        })
    }
}

#[cfg(test)]
#[test]
fn thai_line_breaks_match_full_icu() {
    use icu_segmenter::LineSegmenter;
    let text = "ภาษาไทยเป็นภาษาที่สวยงาม";
    let full = LineSegmenter::new_dictionary(Default::default());
    let mut compact = LineSegmenter::new_for_non_complex_scripts(Default::default()).static_to_owned();
    let breaks: Vec<_> = full.segment_str(text).collect();
    assert_ne!(breaks, compact.as_borrowed().segment_str(text).collect::<Vec<_>>());
    compact.load_dictionary_unstable(&Thai).unwrap();
    assert_eq!(breaks, compact.as_borrowed().segment_str(text).collect::<Vec<_>>());
}
