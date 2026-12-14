//! Versioned combined schema; query/ranking policy belongs to successors.
use anyhow::Result;
use index_format::Record;
use library_format::{Field as SourceField, Row};
use serde::{Deserialize, Serialize};
use tantivy::{
    schema::{
        Field, IndexRecordOption, Schema, TextFieldIndexing, TextOptions, FAST, INDEXED, STORED,
        STRING,
    },
    tokenizer::{PreTokenizedString, TokenStream},
    Index, TantivyDocument,
};
pub const FORMAT: &str = "library/1";
pub const VALUE_GAP: usize = 64;
#[derive(Clone, Debug)]
pub struct Fields {
    pub id: Field,
    pub btih: Field,
    pub ident: Field,
    pub title: Field,
    pub title_plain: Field,
    pub mediatype: Field,
    pub collections: Field,
    pub creator: Field,
    pub subject: Field,
    pub description: Field,
    pub year: Field,
    pub language: Field,
    pub evidence: Field,
}
fn text(tokenizer: &str, positions: bool) -> TextOptions {
    TextOptions::default().set_indexing_options(
        TextFieldIndexing::default()
            .set_tokenizer(tokenizer)
            .set_index_option(if positions {
                IndexRecordOption::WithFreqsAndPositions
            } else {
                IndexRecordOption::WithFreqs
            }),
    )
}
pub fn schema() -> Schema {
    let mut b = Schema::builder();
    b.add_text_field("id", STRING | STORED | FAST);
    b.add_bytes_field("btih", STORED);
    b.add_text_field("ident", text("ident_split", false));
    b.add_text_field("title", text("en_stem", true));
    b.add_text_field("title_plain", text("default", true));
    b.add_text_field("mediatype", STRING | FAST);
    b.add_text_field("collections", STRING);
    b.add_text_field("creator", text("default", true));
    b.add_text_field("subject", text("en_stem", true));
    b.add_text_field("description", text("en_stem", false));
    b.add_u64_field("year", INDEXED | FAST);
    b.add_text_field("language", STRING | FAST);
    b.add_text_field("evidence", STORED);
    b.build()
}
pub fn fields(index: &Index) -> Result<Fields> {
    let s = index.schema();
    Ok(Fields {
        id: s.get_field("id")?,
        btih: s.get_field("btih")?,
        ident: s.get_field("ident")?,
        title: s.get_field("title")?,
        title_plain: s.get_field("title_plain")?,
        mediatype: s.get_field("mediatype")?,
        collections: s.get_field("collections")?,
        creator: s.get_field("creator")?,
        subject: s.get_field("subject")?,
        description: s.get_field("description")?,
        year: s.get_field("year")?,
        language: s.get_field("language")?,
        evidence: s.get_field("evidence")?,
    })
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Evidence {
    pub state: String,
    pub creators: Vec<String>,
    pub year: Option<u16>,
    pub languages: Vec<String>,
    pub date_raw: Vec<String>,
    pub language_raw: Vec<String>,
    pub flags: Vec<FieldFlags>,
    pub index_clipped: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct FieldFlags {
    pub name: String,
    pub requested: bool,
    pub present: bool,
    pub malformed: bool,
    pub clipped: bool,
}
fn flags(name: &str, f: &SourceField) -> FieldFlags {
    FieldFlags {
        name: name.into(),
        requested: f.requested,
        present: f.present,
        malformed: f.malformed,
        clipped: f.clipped,
    }
}
fn bounded(values: Vec<String>, count: usize, bytes: usize, clipped: &mut bool) -> Vec<String> {
    *clipped |= values.len() > count;
    values
        .into_iter()
        .take(count)
        .map(|s| {
            let (v, c) = library_format::clip(&s, bytes);
            *clipped |= c;
            v.to_owned()
        })
        .collect()
}
fn separated(
    d: &mut TantivyDocument,
    f: Field,
    values: &[String],
    index: &Index,
    analyzer: &str,
) -> Result<()> {
    let mut a = index
        .tokenizers()
        .get(analyzer)
        .ok_or_else(|| anyhow::anyhow!("missing library analyzer"))?;
    let mut tokens = Vec::new();
    let mut position = 0;
    let mut text = String::new();
    for value in values {
        let offset = text.len();
        text.push_str(value);
        text.push(' ');
        let mut stream = a.token_stream(value);
        let mut end = position;
        while stream.advance() {
            let mut t = stream.token().clone();
            t.position += position;
            t.offset_from += offset;
            t.offset_to += offset;
            end = end.max(t.position + 1);
            tokens.push(t);
        }
        position = end + VALUE_GAP;
    }
    d.add_pre_tokenized_text(f, PreTokenizedString { text, tokens });
    Ok(())
}
pub fn document(
    index: &Index,
    f: &Fields,
    r: &Record,
    row: Option<&Row>,
    description: bool,
) -> Result<(TantivyDocument, Evidence)> {
    let mut d = TantivyDocument::default();
    d.add_text(f.id, &r.identifier);
    d.add_bytes(f.btih, &r.infohash);
    d.add_text(f.ident, &r.identifier);
    d.add_text(f.title, &r.title);
    d.add_text(f.title_plain, &r.title);
    d.add_text(f.mediatype, crate::ranked::schema::media_term(&r.mediatype));
    for c in &r.collections {
        d.add_text(f.collections, c);
    }
    let mut e = Evidence {
        state: if row.is_none() { "absent" } else { "mismatch" }.into(),
        ..Default::default()
    };
    if let Some(row) = row.filter(|row| row.binds(&r.identifier, &r.infohash)) {
        e.state = "bound".into();
        e.creators = bounded(row.creator.normalized(), 32, 512, &mut e.index_clipped);
        let subjects = bounded(row.subject.normalized(), 64, 512, &mut e.index_clipped);
        separated(&mut d, f.creator, &e.creators, index, "default")?;
        separated(&mut d, f.subject, &subjects, index, "en_stem")?;
        e.year = row.year();
        e.languages = row.languages().into_iter().map(str::to_owned).collect();
        if let Some(year) = e.year {
            d.add_u64(f.year, year.into());
        }
        for l in &e.languages {
            d.add_text(f.language, l);
        }
        e.date_raw = bounded(row.date.values.clone(), 4, 128, &mut e.index_clipped);
        e.language_raw = bounded(row.language.values.clone(), 4, 128, &mut e.index_clipped);
        for (name, field) in [
            ("creator", &row.creator),
            ("subject", &row.subject),
            ("date", &row.date),
            ("language", &row.language),
            ("description", &row.description),
        ] {
            e.flags.push(flags(name, field));
        }
        if description {
            for value in &row.description.values {
                d.add_text(f.description, value);
            }
        }
    }
    d.add_text(f.evidence, serde_json::to_string(&e)?);
    Ok((d, e))
}
