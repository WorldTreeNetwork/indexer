//! Tantivy schema and analyzers of the ranked title index (design decision 4).
//! Shape measured by the spike `docs/spikes/title-index-at-scale/`.

use index_format::Record;
use tantivy::schema::{
    Field, IndexRecordOption, NumericOptions, Schema, TextFieldIndexing, TextOptions, FAST, STORED,
    STRING,
};
use tantivy::tokenizer::{LowerCaser, RegexTokenizer, TextAnalyzer, TokenStream};
use tantivy::{Index, TantivyDocument};

/// Schema and analyzer version, recorded in every commit payload. Changing the
/// schema, an analyzer or the document mapping requires a new value: an index
/// with another format is never opened or updated (it is rebuilt).
pub const FORMAT: &str = "ranked-title/1;title=en_stem;ident=split[_.-]+lower;mediatype=raw";

/// Title analyzer: Tantivy's built-in English stemmer pipeline
/// (simple tokenizer, drop tokens of 40+ bytes, lowercase, Snowball English).
pub const TITLE_TOKENIZER: &str = "en_stem";
/// Identifier analyzer: split on `_`, `-`, `.`, then lowercase.
pub const IDENT_TOKENIZER: &str = "ident_split";
/// Query-side pre-stem analyzer (Tantivy's `default`: the title pipeline
/// without the stemmer), used for identifier components.
const PLAIN_TOKENIZER: &str = "default";

/// Indexed value of an empty mediatype.
pub const UNCLASSIFIED: &str = "unclassified";

/// Relative weight of an identifier-component match against a title match.
pub const IDENT_BOOST: f32 = 0.5;

pub const F_TITLE: &str = "title";
pub const F_IDENT: &str = "ident";
pub const F_ID: &str = "id";
pub const F_MEDIATYPE: &str = "mediatype";
pub const F_COLLECTIONS: &str = "collections";
pub const F_SEQ: &str = "seq";

#[derive(Clone, Copy, Debug)]
pub struct Fields {
    pub title: Field,
    pub ident: Field,
    pub id: Field,
    pub mediatype: Field,
    pub collections: Field,
    pub seq: Field,
}

pub fn schema() -> Schema {
    let mut b = Schema::builder();
    b.add_text_field(
        F_TITLE,
        TextOptions::default().set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(TITLE_TOKENIZER)
                .set_index_option(IndexRecordOption::WithFreqsAndPositions),
        ),
    );
    b.add_text_field(
        F_IDENT,
        TextOptions::default().set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(IDENT_TOKENIZER)
                .set_index_option(IndexRecordOption::WithFreqs),
        ),
    );
    b.add_text_field(F_ID, STRING | STORED | FAST);
    b.add_text_field(F_MEDIATYPE, STRING | FAST);
    b.add_text_field(F_COLLECTIONS, STRING);
    b.add_u64_field(F_SEQ, NumericOptions::default().set_fast());
    b.build()
}

/// Register the custom analyzers. Tantivy does not persist them, so every
/// opened or created index needs this before it reads or writes.
pub fn register(index: &Index) -> tantivy::Result<()> {
    let ident = TextAnalyzer::builder(RegexTokenizer::new("[^_.\\-]+")?)
        .filter(LowerCaser)
        .build();
    index.tokenizers().register(IDENT_TOKENIZER, ident);
    Ok(())
}

pub fn fields(index: &Index) -> tantivy::Result<Fields> {
    let s = index.schema();
    Ok(Fields {
        title: s.get_field(F_TITLE)?,
        ident: s.get_field(F_IDENT)?,
        id: s.get_field(F_ID)?,
        mediatype: s.get_field(F_MEDIATYPE)?,
        collections: s.get_field(F_COLLECTIONS)?,
        seq: s.get_field(F_SEQ)?,
    })
}

/// The indexed mediatype term of a record mediatype (or of a `type` filter).
pub fn media_term(mediatype: &str) -> &str {
    if mediatype.is_empty() {
        UNCLASSIFIED
    } else {
        mediatype
    }
}

/// The API mediatype (`""` for unclassified) of an indexed term.
pub fn media_api(term: &str) -> &str {
    if term == UNCLASSIFIED {
        ""
    } else {
        term
    }
}

pub fn document(f: &Fields, r: &Record, seq: u64) -> TantivyDocument {
    let mut d = TantivyDocument::default();
    d.add_text(f.id, &r.identifier);
    d.add_text(f.ident, &r.identifier);
    d.add_text(f.title, &r.title);
    d.add_text(f.mediatype, media_term(&r.mediatype));
    for c in &r.collections {
        d.add_text(f.collections, c);
    }
    d.add_u64(f.seq, seq);
    d
}

/// One analyzed query term: its title form (stemmed) and its identifier
/// form (lowercased, not stemmed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryTerm {
    pub title: String,
    pub ident: String,
}

/// Analyze `q` the way titles are analyzed. Duplicate terms are dropped;
/// an empty result means "no terms after analysis".
pub fn analyze(index: &Index, q: &str) -> Vec<QueryTerm> {
    let tm = index.tokenizers();
    let (Some(mut plain), Some(mut stem)) = (tm.get(PLAIN_TOKENIZER), tm.get(TITLE_TOKENIZER))
    else {
        return Vec::new();
    };
    let mut out: Vec<QueryTerm> = Vec::new();
    let mut raw = Vec::new();
    {
        let mut ts = plain.token_stream(q);
        while ts.advance() {
            raw.push(ts.token().text.clone());
        }
    }
    for w in raw {
        let title = {
            let mut ts = stem.token_stream(&w);
            if !ts.advance() {
                continue;
            }
            ts.token().text.clone()
        };
        if !out.iter().any(|t| t.title == title && t.ident == w) {
            out.push(QueryTerm { title, ident: w });
        }
    }
    out
}
