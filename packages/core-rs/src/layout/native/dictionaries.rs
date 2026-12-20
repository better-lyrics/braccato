use icu_collections::{char16trie::Char16Trie, codepointinvlist::CodePointInversionList};
use icu_properties::props::Script;
use icu_provider::prelude::*;
use icu_segmenter::provider::{DictionaryBreakData, SegmenterDictionaryExtendedV2};
use parley_data::Properties;
use zerotrie::ZeroTrieSimpleAscii;
use zerovec::ZeroVec;

const FILES: &[(&str, u32, &[u32])] = include!(concat!(env!("OUT_DIR"), "/dictionaries.rs"));

#[derive(Default)]
pub(crate) struct Dictionaries {
    loaded: std::collections::HashMap<&'static str, DataPayload<SegmenterDictionaryExtendedV2>>,
}

fn scripts(text: &str) -> impl Iterator<Item = &'static str> + '_ {
    text.chars().filter_map(|ch| match Properties::get(ch).script() {
        Script::Han | Script::Hiragana => Some("cjdict"),
        Script::Thai => Some("thaidict"),
        Script::Khmer => Some("khmerdict"),
        Script::Lao => Some("laodict"),
        Script::Myanmar => Some("burmesedict"),
        _ => None,
    })
}

impl Dictionaries {
    pub fn missing(&self, text: &str) -> Vec<String> {
        let mut names = Vec::new();
        for name in scripts(text) {
            if !self.loaded.contains_key(name) && !names.contains(&name) {
                names.push(name);
            }
        }
        names.into_iter().map(String::from).collect()
    }

    pub fn covers(&self, text: &str) -> bool {
        if self.loaded.is_empty() || text.is_ascii() {
            return false;
        }
        let mut needed = scripts(text).peekable();
        needed.peek().is_some() && needed.all(|name| self.loaded.contains_key(name))
    }

    pub fn insert(&mut self, name: &str, bytes: Box<[u8]>) -> Result<(), &'static str> {
        let &(key, checksum, alphabet) = FILES.iter().find(|entry| entry.0 == name).ok_or("Unknown dictionary")?;
        if crc32fast::hash(&bytes) != checksum {
            return Err("Invalid dictionary");
        }
        let data = DataPayload::from_owned_buffer(bytes).try_map_project(|bytes, _| {
            if alphabet.is_empty() {
                let trie = ZeroVec::parse_bytes(bytes).map_err(|_| "Invalid CJ trie")?;
                Ok::<_, &'static str>(DictionaryBreakData::Char16Trie(Char16Trie::new(trie)))
            } else {
                let alphabet = CodePointInversionList::try_from_u32_inversion_list_slice(alphabet)
                    .map_err(|_| "Invalid alphabet")?;
                let trie = ZeroTrieSimpleAscii::from_store(ZeroVec::new_borrowed(bytes));
                Ok(DictionaryBreakData::ZeroTrie { alphabet, trie })
            }
        })?;
        self.loaded.insert(key, data);
        Ok(())
    }
}

impl<M: DataMarker<DataStruct = DictionaryBreakData<'static>>> DataProvider<M> for Dictionaries {
    fn load(&self, req: DataRequest) -> Result<DataResponse<M>, DataError> {
        let payload = self
            .loaded
            .get(req.id.marker_attributes.as_str())
            .ok_or_else(|| DataErrorKind::IdentifierNotFound.with_req(M::INFO, req))?;
        Ok(DataResponse { metadata: Default::default(), payload: payload.clone().cast() })
    }
}
