//! Derived aliases from the separately licensed, unmodified iso-codes data.
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::OnceLock,
};
#[derive(Deserialize)]
struct Source {
    #[serde(rename = "639-2")]
    rows: Vec<Language>,
}
#[derive(Deserialize)]
struct Language {
    alpha_2: Option<String>,
    alpha_3: String,
    bibliographic: Option<String>,
    name: String,
}
fn table() -> &'static BTreeMap<String, &'static str> {
    static TABLE: OnceLock<BTreeMap<String, &'static str>> = OnceLock::new();
    TABLE.get_or_init(|| {
        let data: Source = serde_json::from_str(include_str!("../data/iso_639-2.json"))
            .expect("pinned language source");
        let mut out = BTreeMap::new();
        let mut ambiguous = BTreeSet::new();
        for row in data.rows {
            let Some(code) = row.alpha_2 else {
                continue;
            };
            let code: &'static str = Box::leak(code.into_boxed_str());
            let mut aliases = vec![code.into(), row.alpha_3];
            if let Some(b) = row.bibliographic {
                aliases.push(b);
            }
            for name in row.name.split(';') {
                let name = name.trim().to_ascii_lowercase();
                aliases.push(name.clone());
                if name.ends_with(')') {
                    if let Some(pos) = name.rfind('(') {
                        aliases.push(name[..pos].trim().into());
                    }
                }
            }
            for alias in aliases {
                let alias = alias.to_ascii_lowercase();
                if let Some(old) = out.insert(alias.clone(), code) {
                    if old != code {
                        ambiguous.insert(alias);
                    }
                }
            }
        }
        out.insert("scc".into(), "sr");
        assert!(ambiguous.is_empty(), "ambiguous language aliases");
        out
    })
}
pub fn code(raw: &str) -> Option<&'static str> {
    table().get(&raw.trim().to_ascii_lowercase()).copied()
}
pub fn canonical_codes() -> BTreeSet<&'static str> {
    table().values().copied().collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn complete_pinned_aliases() {
        assert_eq!(table().len(), 601);
        assert_eq!(canonical_codes().len(), 183);
        for (a, c) in [
            ("fre", "fr"),
            ("fra", "fr"),
            ("French", "fr"),
            ("ger", "de"),
            ("deu", "de"),
            ("scc", "sr"),
            ("English", "en"),
            ("ara", "ar"),
        ] {
            assert_eq!(code(a), Some(c));
        }
        for s in [
            "Greek",
            "mul",
            "und",
            "zxx",
            "mis",
            "eng; fre",
            "english-handwritten",
            "FRANÇAIS",
        ] {
            assert_eq!(code(s), None, "{s}");
        }
    }
    #[test]
    fn measured_feed_expectations() {
        let rows: serde_json::Value = serde_json::from_str(include_str!(
            "../tests/fixtures/feed-language-expectations.json"
        ))
        .unwrap();
        for r in rows.as_array().unwrap() {
            assert_eq!(code(r["raw"].as_str().unwrap()), r["code"].as_str());
        }
    }
    #[test]
    fn source_digest() {
        use sha2::{Digest, Sha256};
        assert_eq!(
            format!(
                "{:x}",
                Sha256::digest(include_bytes!("../data/iso_639-2.json"))
            ),
            "0e9c25b3860cec74ce9367b0434c538caac4a3128a4c91c5fc7824fdc648d479"
        );
    }
}
