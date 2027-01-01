//! A source's lift, its mapping and its mode; a document's lift; and ingest into the store.
//!
//! A source declaration may say how its documents become RDF, with four terms beside
//! `knowledge:documentBase`, each read from the Turtle file the same way:
//!
//! ```turtle
//! <> knowledge:documentBase <urn:knowledge:file:path:notes/> ;
//!    knowledge:lift <urn:example:lift> ;                     # answers RDF, given src=
//!    knowledge:mapping <urn:knowledge:file:path:mapping/notes.rq> ;  # a SPARQL CONSTRUCT
//!    knowledge:include "**/*.txt" ;                          # a glob over the base
//!    knowledge:mode knowledge:Mirror .                       # Mirror, Seed or Read
//! ```
//!
//! None of them names a format: the lift is a resource the host binds, the mapping a query a
//! person writes, and this crate only issues them, under the CALLER's capability.
//!
//! - **`urn:knowledge:structure:document:{d}`** is the lift's own answer for the document:
//!   the lift issued with `src={d}`, or, with no lift declared, the document itself when it
//!   is already RDF. N-Triples.
//! - **`urn:knowledge:lift:document:{d}`** is that structure with the source's mapping
//!   applied: a SPARQL CONSTRUCT run by `urn:sparql:construct` (ikigai-sparql, which the
//!   host binds) over the structure. With no mapping, it is the structure.
//! - **`urn:knowledge:graph:source:{s}`**, as a `Sink`, is ingest: it brings the store's
//!   named graph of that name in step with the source's documents, replacing exactly the
//!   triples of each document that changed and removing those of each document that is gone.
//!
//! # One graph per source, each document's triples replaceable
//!
//! A source's documents land in ONE named graph, `urn:knowledge:graph:source:{s}`, and a
//! companion graph, `urn:knowledge:record:source:{s}`, records each document's revision and
//! the statements it contributed. Replacing a document deletes what it alone stated and
//! inserts what it states now; a statement another document still states stays. A caller is
//! granted a whole source with one exact token, `urn:cap:store:read:graph:<that graph>`,
//! however many documents it holds and however many are added later. The README gives the
//! measurement behind the choice (`tests/ingest_measure.rs`).

use std::collections::{BTreeMap, BTreeSet};

use async_trait::async_trait;
use ikigai_core::{
    ArgRef, ArgSpec, Denial, Description, Endpoint, Error, Invocation, ReprType, Representation,
    Request, Result, Verb,
};
use oxrdf::{Literal, NamedNode, NamedOrBlankNode, Term, Triple};
use oxttl::{NQuadsParser, NTriplesParser, TriGParser, TurtleParser};

use crate::document::{document_iri, split_alias, DOCUMENT_BASE, DOCUMENT_PREFIX};
use crate::graph::{
    as_input, graph_face, iri, write_graph, STORE_GRAPH_READ, STORE_GRAPH_READ_PREFIX,
};
use crate::{
    check_name, read_turtle, source_file, source_iri, source_scope, FS_READ, SOURCE_READ,
    XSD_STRING,
};

/// The term a source declaration names its lift with: the IRI of a resource that answers a
/// document's structure as RDF, given `src=` the document's IRI.
pub const LIFT: &str = "https://ikigai-rs.dev/ns/knowledge#lift";
/// The term a source declaration names its mapping with: the IRI of a resource whose text is
/// a SPARQL CONSTRUCT, run over each document's structure.
pub const MAPPING: &str = "https://ikigai-rs.dev/ns/knowledge#mapping";
/// The term a source declaration says which documents under its base it holds with: a glob,
/// `*` and `?` within one path segment, `**` across any number of them.
pub const INCLUDE: &str = "https://ikigai-rs.dev/ns/knowledge#include";
/// The term a source declaration states its mode with: [`MIRROR`], [`SEED`] or [`READ`].
pub const MODE: &str = "https://ikigai-rs.dev/ns/knowledge#mode";
/// The mode in which the store's copy follows the files, and whatever writes may write back.
pub const MIRROR: &str = "https://ikigai-rs.dev/ns/knowledge#Mirror";
/// The mode in which the files seed the store's copy once, and the copy is then its own.
pub const SEED: &str = "https://ikigai-rs.dev/ns/knowledge#Seed";
/// The mode in which the files are read and nothing writes them: the default.
pub const READ: &str = "https://ikigai-rs.dev/ns/knowledge#Read";

/// The IRI template a document's lift is served at.
pub const LIFT_TEMPLATE: &str = "urn:knowledge:lift:document:{d}";
/// The IRI prefix of [`LIFT_TEMPLATE`]: a document's IRI follows it.
pub const LIFT_PREFIX: &str = "urn:knowledge:lift:document:";
/// The lift endpoint's description id.
pub const LIFT_ID: &str = "knowledge-lift";
/// The IRI template a document's structure, the lift's own answer, is served at.
pub const STRUCTURE_TEMPLATE: &str = "urn:knowledge:structure:document:{d}";
/// The IRI prefix of [`STRUCTURE_TEMPLATE`].
pub const STRUCTURE_PREFIX: &str = "urn:knowledge:structure:document:";
/// The structure endpoint's description id.
pub const STRUCTURE_ID: &str = "knowledge-structure";
/// The IRI template ingest is a `Sink` on; also the store's named graph it writes.
pub const INGEST_TEMPLATE: &str = "urn:knowledge:graph:source:{s}";
/// The IRI prefix of [`INGEST_TEMPLATE`]: a source's name follows it.
pub const INGEST_PREFIX: &str = "urn:knowledge:graph:source:";
/// The ingest endpoint's description id.
pub const INGEST_ID: &str = "knowledge-ingest";
/// The store graph ingest records each document's revision and statements in: this followed
/// by the source's name.
pub const RECORD_PREFIX: &str = "urn:knowledge:record:source:";
/// Where a mapping is run: ikigai-sparql's CONSTRUCT, which the host binds.
pub const SPARQL_CONSTRUCT: &str = "urn:sparql:construct";
/// ikigai-store's narrow write of one named graph is this followed by the graph's IRI.
pub const STORE_GRAPH_WRITE_PREFIX: &str = "urn:cap:store:write:graph:";
/// What ingest declares of the store: some named-graph write grant.
pub const STORE_GRAPH_WRITE: &str = "urn:cap:store:write:graph:*";
/// The most statements one document's lift answers, after its mapping: past it, the lift is
/// refused, never cut.
pub const LIFT_STATEMENTS: usize = 10_000;
/// The most statements one document's structure (its lift's answer, before any mapping) may
/// have: refused past it, in words of its own, before a mapping runs over it.
const STRUCTURE_STATEMENTS: usize = 10_000;
/// The most documents one ingest takes: past it, ingest is refused before anything is written.
pub const INGEST_DOCUMENTS: usize = 10_000;

const OA_START: &str = "http://www.w3.org/ns/oa#start";
const OA_END: &str = "http://www.w3.org/ns/oa#end";
const REVISION: &str = "https://ikigai-rs.dev/ns/knowledge#revision";
const STATEMENTS: &str = "https://ikigai-rs.dev/ns/knowledge#statements";
const LIFTED_UNDER: &str = "https://ikigai-rs.dev/ns/knowledge#liftedUnder";
const TEXT: &str = "text/plain";
const TURTLE: &str = "text/turtle";
const NTRIPLES: &str = "application/n-triples";
const NQUADS: &str = "application/n-quads";
const TRIG: &str = "application/trig";
/// How many directories below a base ingest walks; a deeper one refuses the ingest.
const WALK_DEPTH: usize = 32;

/// The name of the store graph ingest writes the source `source`'s documents to.
///
/// ```
/// assert_eq!(
///     ikigai_knowledge::source_graph("docs"),
///     "urn:knowledge:graph:source:docs"
/// );
/// ```
pub fn source_graph(source: &str) -> String {
    format!("{INGEST_PREFIX}{source}")
}

/// The name of the store graph ingest records the source `source`'s documents in.
///
/// ```
/// assert_eq!(
///     ikigai_knowledge::record_graph("docs"),
///     "urn:knowledge:record:source:docs"
/// );
/// ```
pub fn record_graph(source: &str) -> String {
    format!("{RECORD_PREFIX}{source}")
}

/// The name of the lift of `document`.
///
/// ```
/// assert_eq!(
///     ikigai_knowledge::lift_iri("urn:knowledge:document:source:docs:id:a.txt"),
///     "urn:knowledge:lift:document:urn:knowledge:document:source:docs:id:a.txt"
/// );
/// ```
pub fn lift_iri(document: &str) -> String {
    format!("{LIFT_PREFIX}{document}")
}

/// Whether `glob` matches the relative path `path`, as [`globset`] reads it with
/// `literal_separator`: `*`, `?` and `[...]` stay within one segment, `**` matches any number
/// of segments, none included, `{a,b}` is either, and `\` escapes. A glob [`globset`]
/// refuses, or one longer than 1024 bytes, matches nothing (a declaration stating one is
/// refused when it is read). The match
/// takes time linear in the path, whatever the pattern.
///
/// ```
/// use ikigai_knowledge::glob_matches;
/// assert!(glob_matches("**/*.txt", "a.txt"));
/// assert!(glob_matches("**/*.txt", "guide/intro.txt"));
/// assert!(!glob_matches("*.txt", "guide/intro.txt"));
/// assert!(glob_matches("guide/?.ttl", "guide/a.ttl"));
/// assert!(!glob_matches("**/*.txt", "a.ttl"));
/// ```
pub fn glob_matches(glob: &str, path: &str) -> bool {
    parse_glob(glob).is_ok_and(|g| g.compile_matcher().is_match(path))
}

/// The most bytes of one glob, [`glob_matches`] and a declaration's include alike: a glob
/// past it matches nothing, and a declaration stating one is refused. The glob compiler's
/// size is not bounded by its parser, so a longer glob is refused before it is compiled.
pub(crate) const GLOB_BYTES: usize = 1024;

/// How many characters of a glob past [`GLOB_BYTES`] a refusal quotes.
const GLOB_QUOTE_CHARS: usize = 64;

/// `glob` as a refusal quotes it: whole when it is within [`GLOB_BYTES`], else its first
/// [`GLOB_QUOTE_CHARS`] characters (cut on a character boundary) and `…`. The sentence states
/// the glob's length separately, so a declaration of megabytes is not echoed back.
fn quoted_glob(glob: &str) -> String {
    if glob.len() <= GLOB_BYTES {
        return glob.to_string();
    }
    let mut cut: String = glob.chars().take(GLOB_QUOTE_CHARS).collect();
    cut.push('…');
    cut
}

/// `glob` as [`glob_matches`] reads it, or the sentence its parser refused it with.
fn parse_glob(glob: &str) -> std::result::Result<globset::Glob, String> {
    if glob.len() > GLOB_BYTES {
        return Err(format!(
            "it is {} bytes, more than the {GLOB_BYTES} a glob may have",
            glob.len()
        ));
    }
    globset::GlobBuilder::new(glob)
        .literal_separator(true)
        .backslash_escape(true)
        .build()
        .map_err(|e| e.to_string())
}

/// The globs of `include`, compiled once: `None` when there are none, which takes everything.
fn include_set(source: &str, include: &[String]) -> Result<Option<globset::GlobSet>> {
    if include.is_empty() {
        return Ok(None);
    }
    let mut set = globset::GlobSetBuilder::new();
    for glob in include {
        let parsed = parse_glob(glob).map_err(|e| {
            Error::Endpoint(format!(
                "source `{source}`: its knowledge:include \"{glob}\" is not a glob: {e}"
            ))
        })?;
        set.add(parsed);
    }
    set.build()
        .map(Some)
        .map_err(|e| Error::Endpoint(format!("source `{source}`: its knowledge:include: {e}")))
}

/// What a source declaration says about its documents.
#[derive(Debug, Clone)]
pub(crate) struct SourceConfig {
    pub(crate) base: Option<String>,
    pub(crate) lift: Option<String>,
    pub(crate) mapping: Option<String>,
    pub(crate) include: Vec<String>,
    pub(crate) mode: &'static str,
}

impl SourceConfig {
    /// The mode's short name, as a person reads it.
    pub(crate) fn mode_name(&self) -> &'static str {
        self.mode.rsplit('#').next().unwrap_or(self.mode)
    }
}

/// Read the source `name`'s declaration: its base, lift, mapping, include and mode. A
/// declaration with none of the four new terms reads as before: no lift, no mapping,
/// everything under the base, mode `Read`.
pub(crate) async fn read_config(inv: &Invocation<'_>, name: &str) -> Result<SourceConfig> {
    let file = source_file(name)?;
    let path = format!("knowledge/source/{name}.ttl");
    let base = source_iri(name);
    let what = format!("source `{name}`");
    let triples = read_turtle(inv, &file, &base, &what, &path).await?;
    let stated = |term: &str| -> Vec<&Term> {
        triples
            .iter()
            .filter(|t| {
                matches!(&t.subject, NamedOrBlankNode::NamedNode(s) if s.as_str() == base)
                    && t.predicate.as_str() == term
            })
            .map(|t| &t.object)
            .collect()
    };
    let refuse = |term: &str, how: &str| {
        Error::Endpoint(format!(
            "{what}: {path} states <{term}> {how}; state it at most once, as {}",
            match term {
                INCLUDE => "a string such as \"**/*.txt\"",
                MODE => "knowledge:Mirror, knowledge:Seed or knowledge:Read",
                _ => "an IRI",
            }
        ))
    };
    let one_iri = |term: &str| -> Result<Option<String>> {
        match stated(term).as_slice() {
            [] => Ok(None),
            [Term::NamedNode(n)] => Ok(Some(n.as_str().to_string())),
            [_] => Err(refuse(term, "with a value that is not an IRI")),
            _ => Err(refuse(term, "more than once")),
        }
    };
    let base_iri = match stated(DOCUMENT_BASE).as_slice() {
        [] => None,
        [Term::NamedNode(n)] => Some(n.as_str().to_string()),
        [_] => return Err(refuse(DOCUMENT_BASE, "with a value that is not an IRI")),
        _ => return Err(refuse(DOCUMENT_BASE, "more than once")),
    };
    let lift = one_iri(LIFT)?;
    let mapping = one_iri(MAPPING)?;
    let mut include = Vec::new();
    for object in stated(INCLUDE) {
        match object {
            Term::Literal(l) if !l.value().trim().is_empty() && !l.value().contains('\n') => {
                let glob = l.value().trim();
                if let Err(e) = parse_glob(glob) {
                    let shown = quoted_glob(glob);
                    return Err(refuse(
                        INCLUDE,
                        &format!("as \"{shown}\", which is not a glob ({e})"),
                    ));
                }
                include.push(glob.to_string())
            }
            _ => return Err(refuse(INCLUDE, "with a value that is not a one-line glob")),
        }
    }
    include.sort();
    let mode = match one_iri(MODE) {
        Ok(None) => READ,
        Ok(Some(m)) if m == MIRROR => MIRROR,
        Ok(Some(m)) if m == SEED => SEED,
        Ok(Some(m)) if m == READ => READ,
        Ok(Some(m)) => return Err(refuse(MODE, &format!("as <{m}>, which is not a mode"))),
        Err(_) => return Err(refuse(MODE, "more than once, or not as an IRI")),
    };
    Ok(SourceConfig {
        base: base_iri,
        lift,
        mapping,
        include,
        mode,
    })
}

/// The source alias `{d}` names, refusing a caller who may not read its source before
/// anything is read.
fn alias_arg<'a>(inv: &'a Invocation<'_>) -> Result<(&'a str, &'a str, &'a str)> {
    let d = inv
        .bindings
        .get("d")
        .ok_or_else(|| Error::MissingArgument("d".to_string()))?;
    let Some((source, id)) = split_alias(d) else {
        return Err(Error::InvalidArgument {
            name: "d".to_string(),
            detail: format!(
                "`{d}` is not a source's document: a lift is declared by a source, so name the \
                 document as {DOCUMENT_PREFIX}{{s}}:id:{{id}}"
            ),
        });
    };
    carried(d).map_err(|detail| Error::InvalidArgument {
        name: "d".to_string(),
        detail,
    })?;
    if !inv.capability.allows(&source_scope(source)) {
        return Err(Error::Denied(
            format!(
                "lifting the documents of the source `{source}` takes `{}`",
                source_scope(source)
            )
            .into(),
        ));
    }
    Ok((d, source, id))
}

/// Whether a document's name can be carried in a sub-request: a SPARQL engine reads
/// `graph=` as a comma-separated list, so a name with a comma would name a second resource.
/// The sentence that says why not, when it cannot.
pub(crate) fn carried(document: &str) -> std::result::Result<(), String> {
    if document.contains(',') {
        return Err(format!(
            "`{document}` holds a comma, which a SPARQL engine reads as two graphs, so it \
             cannot be lifted; rename the document"
        ));
    }
    Ok(())
}

/// The RDF media types a lift or a document may answer in, which this crate parses as is.
fn rdf_media(media: &str) -> Option<&'static str> {
    match ikigai_core::media_type_essence(media).as_str() {
        TURTLE => Some(TURTLE),
        NTRIPLES => Some(NTRIPLES),
        NQUADS => Some(NQUADS),
        TRIG => Some(TRIG),
        _ => None,
    }
}

/// Parse RDF answered in `media`, its triples (a quad's graph name dropped).
fn parse_rdf(bytes: &[u8], media: &'static str, base: &str, what: &str) -> Result<Vec<Triple>> {
    rdf_bounded(bytes, what)?;
    let failed = |e: String| Error::Endpoint(format!("{what} is not valid {media}: {e}"));
    let mut out = Vec::new();
    match media {
        NTRIPLES => {
            for t in NTriplesParser::new().for_slice(bytes) {
                out.push(t.map_err(|e| failed(e.to_string()))?);
            }
        }
        NQUADS => {
            for q in NQuadsParser::new().for_slice(bytes) {
                out.push(Triple::from(q.map_err(|e| failed(e.to_string()))?));
            }
        }
        TRIG => {
            let parser = TriGParser::new()
                .with_base_iri(base)
                .map_err(|e| failed(e.to_string()))?;
            for q in parser.for_slice(bytes) {
                out.push(Triple::from(q.map_err(|e| failed(e.to_string()))?));
            }
        }
        _ => {
            let parser = TurtleParser::new()
                .with_base_iri(base)
                .map_err(|e| failed(e.to_string()))?;
            for t in parser.for_slice(bytes) {
                out.push(t.map_err(|e| failed(e.to_string()))?);
            }
        }
    }
    Ok(out)
}

pub use crate::depth::RDF_DEPTH;
/// The most bytes of RDF this crate parses from one lift, structure or document.
pub const RDF_BYTES: usize = 8 * 1024 * 1024;

/// Refuse RDF past [`RDF_BYTES`] or nesting triple terms past [`RDF_DEPTH`], in words, before
/// any parse. The depth is [`crate::depth`]'s one check, whose contract every parse after it keeps.
pub(crate) fn rdf_bounded(bytes: &[u8], what: &str) -> Result<()> {
    if bytes.len() > RDF_BYTES {
        return Err(Error::Endpoint(format!(
            "{what} is {} bytes of RDF, more than the {RDF_BYTES} this crate parses: it was \
             refused, not cut; split the document",
            bytes.len()
        )));
    }
    crate::depth::depth_bounded(bytes, what).map_err(Error::Endpoint)
}

/// Refuse a mapping's answer past [`LIFT_STATEMENTS`], in words: the cap on a lift's OUTPUT.
fn bounded(document: &str, mapping: &str, triples: &[Triple]) -> Result<()> {
    if triples.len() > LIFT_STATEMENTS {
        return Err(Error::Endpoint(format!(
            "the mapping <{mapping}> makes {} statements of `{document}`, more than the \
             {LIFT_STATEMENTS} one document's lift may have: it was refused, not cut; narrow \
             the mapping or split the document",
            triples.len()
        )));
    }
    Ok(())
}

/// Refuse a structure past [`STRUCTURE_STATEMENTS`], in words: the cap on what a lift
/// ANSWERS, before any mapping, so a mapping never runs over more than this.
fn structure_bounded(document: &str, triples: &[Triple]) -> Result<()> {
    if triples.len() > STRUCTURE_STATEMENTS {
        return Err(Error::Endpoint(format!(
            "the structure of `{document}` (what its lift answers, before any mapping) has {} \
             statements, more than the {STRUCTURE_STATEMENTS} this crate reads of one \
             document: it was refused, not cut; have the lift answer less or split the \
             document",
            triples.len()
        )));
    }
    Ok(())
}

/// Read the mapping the source declares: its text, a SPARQL CONSTRUCT. Read under the
/// caller's capability, so a caller without the mapping's scope is refused here, before the
/// document is read.
async fn read_mapping(inv: &Invocation<'_>, source: &str, mapping: &str) -> Result<String> {
    let target = iri(mapping)?;
    let repr = match inv.source(&target).await {
        Ok(repr) => repr,
        Err(Error::NotFound(why)) => {
            inv.depends_on(mapping);
            return Err(Error::NotFound(format!(
                "the source `{source}` declares the mapping <{mapping}>, and nothing is there: \
                 {why}"
            )));
        }
        Err(Error::Unresolved(_)) => {
            inv.depends_on(mapping);
            return Err(Error::NotFound(format!(
                "the source `{source}` declares the mapping <{mapping}>, and nothing serves it \
                 in this kernel"
            )));
        }
        Err(e) => return Err(e),
    };
    String::from_utf8(repr.bytes.to_vec()).map_err(|_| {
        Error::Endpoint(format!(
            "the mapping <{mapping}> of the source `{source}` is not UTF-8 text, so it is no \
             SPARQL query"
        ))
    })
}

/// A document's lift, or why THAT document cannot be lifted: its own answer is no RDF, does
/// not parse, or is past a bound. The outer `Result` is every other refusal (a grant, a lift
/// or an engine not served, the source's own declaration), which no other document escapes.
type Lifted = std::result::Result<Vec<Triple>, Error>;

/// The structure of `document`, bounded: the lift's answer for it, or the document itself when
/// the source declares no lift and it is already RDF.
async fn structure(
    inv: &Invocation<'_>,
    document: &str,
    source: &str,
    config: &SourceConfig,
) -> Result<Lifted> {
    let (repr, what) = match &config.lift {
        Some(lift) => {
            let request = Request::new(Verb::Source, iri(lift)?)
                .with_arg("src", ArgRef::Inline(document.as_bytes().to_vec()));
            let repr = match inv.issue(request).await {
                Ok(repr) => repr,
                Err(Error::Unresolved(_)) => {
                    return Err(Error::NotFound(format!(
                        "the source `{source}` declares the lift <{lift}>, and nothing serves \
                         it in this kernel; the host binds the lift"
                    )))
                }
                Err(e) => return Err(e),
            };
            (repr, format!("the lift <{lift}> of `{document}`"))
        }
        None => {
            let repr = match inv.source(&iri(document)?).await {
                Ok(repr) => repr,
                Err(Error::NotFound(why)) => {
                    inv.depends_on(document);
                    return Err(Error::NotFound(format!("no document `{document}`: {why}")));
                }
                Err(e) => return Err(e),
            };
            if rdf_media(&repr.repr_type.media_type).is_none() {
                return Ok(Err(Error::NotFound(format!(
                    "`{document}` has no lift: the source `{source}` declares no lift \
                     (knowledge:lift), and the document is served as {}, not RDF",
                    repr.repr_type.media_type
                ))));
            }
            (repr, format!("`{document}`"))
        }
    };
    let Some(media) = rdf_media(&repr.repr_type.media_type) else {
        return Ok(Err(Error::Endpoint(format!(
            "{what} answered {}, not RDF: a lift answers Turtle, N-Triples, N-Quads or TriG",
            repr.repr_type.media_type
        ))));
    };
    Ok(parse_rdf(&repr.bytes, media, document, &what)
        .and_then(|triples| structure_bounded(document, &triples).map(|()| triples)))
}

/// The lift of `document`: its structure with the mapping applied, bounded.
pub(crate) async fn lift_of(
    inv: &Invocation<'_>,
    document: &str,
    source: &str,
    config: &SourceConfig,
) -> Result<Vec<Triple>> {
    lift_checked(inv, document, source, config).await?
}

/// The lift of `document`, or why that document cannot be lifted ([`Lifted`]).
async fn lift_checked(
    inv: &Invocation<'_>,
    document: &str,
    source: &str,
    config: &SourceConfig,
) -> Result<Lifted> {
    // Before anything is issued: a name that would read as two graphs reads nothing.
    carried(document).map_err(|detail| Error::InvalidArgument {
        name: "d".to_string(),
        detail,
    })?;
    let Some(mapping) = &config.mapping else {
        return structure(inv, document, source, config).await;
    };
    // The mapping first, then the structure: a caller who may not read either is refused
    // before the document is read.
    let query = read_mapping(inv, source, mapping).await?;
    let request = Request::new(Verb::Source, iri(SPARQL_CONSTRUCT)?)
        .with_arg("query", ArgRef::Inline(query.into_bytes()))
        .with_arg(
            "graph",
            ArgRef::Inline(format!("{STRUCTURE_PREFIX}{document}").into_bytes()),
        )
        .with_arg("as", ArgRef::Inline(NTRIPLES.as_bytes().to_vec()))
        // The engine stops at the bytes this crate would parse, and refuses in its own words,
        // which say whether rows or bytes were past its bound. That refusal is passed on as it
        // is; the statement cap below is counted here, so its sentence is only ever said of a
        // count.
        .with_arg(
            "max_bytes",
            ArgRef::Inline(RDF_BYTES.to_string().into_bytes()),
        );
    let repr = match inv.issue(request).await {
        Ok(repr) => repr,
        Err(Error::Unresolved(_)) => {
            return Err(Error::NotFound(format!(
                "the source `{source}` declares a mapping, and nothing answers \
                 {SPARQL_CONSTRUCT} in this kernel to run it; a host binds ikigai-sparql there"
            )))
        }
        // The engine read the structure through the kernel, so a structure that cannot be
        // lifted reaches here as the engine's refusal: asked again, here, it says so by type.
        Err(e) => {
            return match structure(inv, document, source, config).await {
                Ok(Err(unliftable)) => Ok(Err(unliftable)),
                _ => Err(engine_refusal(e, mapping, document)),
            }
        }
    };
    Ok(parse_rdf(
        &repr.bytes,
        NTRIPLES,
        document,
        &format!("the mapping <{mapping}> over `{document}`"),
    )
    .and_then(|triples| bounded(document, mapping, &triples).map(|()| triples)))
}

/// The engine's own refusal of the mapping's run, as a caller of the lift or of ingest can act
/// on it. The engine refuses a refused bound, a refused clause (SERVICE, for one) and an
/// answer past its own bound as `InvalidArgument` on `query`, an argument the caller never
/// gave, and those are the ones wrapped here. A query that does not parse is an `Endpoint`
/// refusal in the engine's own words, passed on unchanged. The engine offers no typed value that tells an answer past a bound from the rest: the one test it has
/// reads a word of its sentence, which this crate does not do. So an answer past a bound
/// cannot be left out with its document, and refuses the whole ingest, in the engine's words.
fn engine_refusal(error: Error, mapping: &str, document: &str) -> Error {
    match error {
        Error::InvalidArgument { name, detail } if name == "query" => Error::Endpoint(format!(
            "the SPARQL engine refused to run the mapping <{mapping}> over `{document}`: \
             {detail}. The engine gives no typed way to tell an answer past its bound from \
             any other refusal, so this refuses the whole ingest, with nothing written; narrow \
             the mapping or split the document"
        )),
        other => other,
    }
}

/// The blocks a lifted document gives, as character ranges: every subject with one
/// `oa:start` and one `oa:end`, whole numbers, start before end and within `length`, in
/// document order. Empty when the lift gives none.
pub(crate) fn blocks(triples: &[Triple], length: usize) -> Vec<(usize, usize)> {
    let mut starts: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    let mut ends: BTreeMap<String, Vec<usize>> = BTreeMap::new();
    for t in triples {
        let into = match t.predicate.as_str() {
            OA_START => &mut starts,
            OA_END => &mut ends,
            _ => continue,
        };
        if let Term::Literal(l) = &t.object {
            if let Ok(n) = l.value().parse::<usize>() {
                into.entry(t.subject.to_string()).or_default().push(n);
            }
        }
    }
    let mut out: BTreeSet<(usize, usize)> = BTreeSet::new();
    for (subject, s) in &starts {
        if let (Some(e), [start]) = (ends.get(subject), s.as_slice()) {
            if let [end] = e.as_slice() {
                if start < end && *end <= length {
                    out.insert((*start, *end));
                }
            }
        }
    }
    out.into_iter().collect()
}

/// The endpoint at [`STRUCTURE_TEMPLATE`].
pub(crate) struct StructureEndpoint;

#[async_trait]
impl Endpoint for StructureEndpoint {
    async fn invoke(&self, inv: &Invocation<'_>) -> Result<Representation> {
        let (document, source, _) = alias_arg(inv)?;
        let config = read_config(inv, source).await?;
        let triples = structure(inv, document, source, &config).await??;
        write_graph(triples, NTRIPLES)
    }

    fn describe(&self) -> Description {
        Description::new(STRUCTURE_ID)
            .title("Knowledge document structure")
            .summary(
                "A source's document as its lift answers it, before any mapping: the lift the \
                 declaration names with knowledge:lift, issued with src={d} under your \
                 capability, or, with no lift declared, the document itself when it is \
                 already RDF. At most 10000 statements, refused past that. Takes \
                 urn:cap:knowledge:read:source:name:{s} and whatever the lift and the \
                 document take. application/n-triples. Cached under what it read.",
            )
            .verb(Verb::Source)
            .verb(Verb::Meta)
            .requires(SOURCE_READ)
            .requires(FS_READ)
            .input(
                ArgSpec::new("d")
                    .summary("the document: urn:knowledge:document:source:{s}:id:{id}")
                    .class(XSD_STRING)
                    .binding(),
            )
            .output(NTRIPLES)
    }
}

/// The endpoint at [`LIFT_TEMPLATE`].
pub(crate) struct LiftEndpoint;

#[async_trait]
impl Endpoint for LiftEndpoint {
    async fn invoke(&self, inv: &Invocation<'_>) -> Result<Representation> {
        let (document, source, _) = alias_arg(inv)?;
        let media = graph_face(inv, "a lift")?;
        let config = read_config(inv, source).await?;
        let triples = lift_of(inv, document, source, &config).await?;
        write_graph(triples, media)
    }

    fn describe(&self) -> Description {
        Description::new(LIFT_ID)
            .title("Knowledge document lift")
            .summary(
                "A source's document as RDF: its structure (the lift the declaration names \
                 with knowledge:lift, issued with src={d}, or the document itself when it is \
                 already RDF and no lift is declared) with the declaration's knowledge:mapping \
                 applied, a SPARQL CONSTRUCT run by urn:sparql:construct. Every sub-request is \
                 yours: without the lift's or the mapping's scope you are refused before the \
                 document is read. A document that is not RDF, of a source that declares no \
                 lift, is not-found. The structure and the mapped answer each at most 10000 \
                 statements, each refused past that in its own sentence. The SPARQL engine \
                 refusing to run the mapping reaches you as an Endpoint refusal. Takes \
                 urn:cap:knowledge:read:source:name:{s}. text/turtle by default, \
                 as=application/n-triples. Cached under the document's and the mapping's \
                 threads.",
            )
            .verb(Verb::Source)
            .verb(Verb::Meta)
            .requires(SOURCE_READ)
            .requires(FS_READ)
            .input(
                ArgSpec::new("d")
                    .summary("the document: urn:knowledge:document:source:{s}:id:{id}")
                    .class(XSD_STRING)
                    .binding(),
            )
            .input(as_input())
            .output(TURTLE)
            .output(NTRIPLES)
    }
}

/// The documents under `base` that `include` takes, sorted by name, as the ids their IRIs carry:
/// each path segment spelled with the file module's canonical percent escapes, so a name with a
/// space, a parenthesis or an accented letter is one IRI. A glob is matched against the name as
/// people write it.
async fn documents(
    inv: &Invocation<'_>,
    source: &str,
    base: &str,
    include: &[String],
) -> Result<Vec<String>> {
    let Some(dir) = base.strip_suffix('/') else {
        return Err(Error::Endpoint(format!(
            "source `{source}`: its documentBase <{base}> does not end in `/`, so it names no \
             directory to ingest; end it with `/`"
        )));
    };
    let include = include_set(source, include)?;
    let mut found = Vec::new();
    let mut pending: Vec<(String, String, usize)> = vec![(String::new(), String::new(), 0)];
    while let Some((prefix, encoded_prefix, depth)) = pending.pop() {
        let listing = if prefix.is_empty() {
            dir.to_string()
        } else {
            format!("{base}{}", encoded_prefix.trim_end_matches('/'))
        };
        // The same listing twice: the names as people write them (what a glob is matched
        // against) and the file module's `text/uri-list` face, which spells each child with
        // canonical percent escapes (what an IRI is built from). Both are sorted by name.
        let list = |face: Option<&'static str>| {
            let mut request = Request::new(Verb::Source, iri(&listing)?);
            if let Some(face) = face {
                request = request.with_arg("as", ArgRef::Inline(face.as_bytes().to_vec()));
            }
            Ok::<_, Error>(request)
        };
        let read_names = |result: Result<Representation>| match result {
            Ok(repr) => Ok(String::from_utf8_lossy(&repr.bytes).into_owned()),
            Err(Error::NotFound(_)) if prefix.is_empty() => Ok(String::new()),
            Err(e) => Err(e),
        };
        let names = read_names(inv.issue(list(None)?).await)?;
        let uris = read_names(inv.issue(list(Some("text/uri-list"))?).await)?;
        let names: Vec<&str> = names.lines().filter(|n| !n.trim().is_empty()).collect();
        let uris: Vec<&str> = uris.lines().filter(|n| !n.trim().is_empty()).collect();
        if names.len() != uris.len() {
            return Err(Error::Endpoint(format!(
                "the listing of <{listing}> changed while it was read: {} names and {} URIs; \
                 ingest again",
                names.len(),
                uris.len()
            )));
        }
        for (name, uri) in names.into_iter().zip(uris) {
            let Some(encoded) = uri.trim().rsplit('/').next().filter(|e| !e.is_empty()) else {
                return Err(Error::Endpoint(format!(
                    "the listing of <{listing}> names `{name}` by `{uri}`, which has no last \
                     segment to build an IRI from"
                )));
            };
            let id = format!("{prefix}{name}");
            // The IRI's spelling of the same path: every segment as the file module spells it.
            let encoded_id = format!("{encoded_prefix}{encoded}");
            // A directory answers its listing as text/uri-list; a file refuses that face.
            let probe = Request::new(Verb::Source, iri(&format!("{base}{encoded_id}"))?)
                .with_arg("as", ArgRef::Inline(b"text/uri-list".to_vec()));
            let directory = inv.issue(probe).await.is_ok();
            if directory {
                // Past the walk's depth nothing is left out in silence: the ingest is refused.
                if depth + 1 > WALK_DEPTH {
                    return Err(Error::Endpoint(format!(
                        "the directory `{id}/` of the source `{source}` is {} directories \
                         below its base, more than the {} ingest walks: nothing was written; \
                         move its files nearer the base",
                        depth + 1,
                        WALK_DEPTH
                    )));
                }
                pending.push((format!("{id}/"), format!("{encoded_id}/"), depth + 1));
                continue;
            }
            let taken = include.as_ref().is_none_or(|set| set.is_match(&id));
            if taken && split_alias(&document_iri(source, &encoded_id)).is_some() {
                found.push((id, encoded_id));
                if found.len() > INGEST_DOCUMENTS {
                    return Err(Error::Endpoint(format!(
                        "source `{source}` holds more than {INGEST_DOCUMENTS} documents, the \
                         most one ingest takes: nothing was written; narrow knowledge:include"
                    )));
                }
            }
        }
    }
    found.sort();
    Ok(found.into_iter().map(|(_, encoded)| encoded).collect())
}

/// A document as the record holds it: its revision and its statements, and the record's own
/// statements about it as read, which are what a later write deletes.
#[derive(Default, Clone)]
struct Recorded {
    /// Every revision the record states for it: one, unless a run stopped midway.
    revisions: BTreeSet<String>,
    statements: BTreeSet<String>,
    lines: BTreeSet<String>,
}

impl Recorded {
    /// The one revision the record states, or `None` when the document is pending: a run
    /// stopped between naming its statements and settling them.
    ///
    /// A settled revision carries the digest of the statements it settled, so a record a stop
    /// left with a stray statement chunk, or short of one, reads as pending, never as settled.
    fn revision(&self) -> Option<&str> {
        match self.revisions.iter().collect::<Vec<_>>().as_slice() {
            [one] => {
                let (revision, digest) = one.split_once(' ')?;
                (!revision.is_empty() && digest == statements_digest(&self.statements))
                    .then_some(revision)
            }
            _ => None,
        }
    }
}

/// A document as it is now: its revision and its lift's statements.
struct Current {
    revision: String,
    statements: BTreeSet<String>,
}

/// The revision a pending document is recorded with: no revision matches it.
const PENDING: &str = "";

/// The digest a settled revision states of its document's statements.
fn statements_digest(statements: &BTreeSet<String>) -> String {
    let mut hasher = blake3::Hasher::new();
    for s in statements {
        hasher.update(s.as_bytes());
        hasher.update(b"\n");
    }
    hasher.finalize().to_hex().to_string()
}

/// The statements as N-Triples lines, without their final ` .`.
fn lines(triples: &[Triple]) -> BTreeSet<String> {
    triples.iter().map(|t| t.to_string()).collect()
}

/// The most raw bytes of N-Triples one `knowledge:statements` literal of the record holds: a
/// document's statements are split across as many as they need.
const RECORD_CHUNK_BYTES: usize = 64 * 1024;
/// The most bytes one update ingest sends the store: under ikigai-store's 1 MiB bound on
/// SPARQL text, with room for the update's own words.
pub const UPDATE_BYTES: usize = 512 * 1024;
/// The most bytes one read of the record answers, half the store's 16 MiB answer bound.
const RECORD_PAGE_BYTES: usize = 8 * 1024 * 1024;
/// The most bytes one statement of the record takes as N-Triples: a statement whose record
/// line would be longer is left out of the ingest and counted, so every record line fits one
/// update.
const RECORD_LINE_BYTES: usize = UPDATE_BYTES;
/// How many `(subject, hash, length)` entries one sizing read takes: each is a short line, so
/// 20,000 of them are well under one answer, and 5,000 documents are one read.
const RECORD_SIZING_LINES: usize = 20_000;
/// The most bytes of a document's name ingest records. A sizing line is its subject and about
/// 140 bytes more, so [`RECORD_SIZING_LINES`] of them stay under 13 MiB, inside the store's
/// 16 MiB answer; a longer name refuses the ingest, in words, before anything is written.
pub(crate) const RECORD_NAME_BYTES: usize = 512;

/// How much one read of the record takes: the sizing lines a read and the bytes a range. The
/// endpoint holds them (the defaults above); a unit test builds one with smaller, so the paths
/// a 5,000-document record takes run on a small one. No global state and no public name.
#[derive(Clone, Copy)]
pub(crate) struct ReadLimits {
    sizing_lines: usize,
    page_bytes: usize,
}

impl Default for ReadLimits {
    fn default() -> Self {
        ReadLimits {
            sizing_lines: RECORD_SIZING_LINES,
            page_bytes: RECORD_PAGE_BYTES,
        }
    }
}

#[cfg(test)]
impl ReadLimits {
    /// Smaller limits than the defaults: never larger, so no read can pass the store's bound.
    pub(crate) fn narrowed(lines: usize, bytes: usize) -> Self {
        ReadLimits {
            sizing_lines: lines.clamp(1, RECORD_SIZING_LINES),
            page_bytes: bytes.clamp(1, RECORD_PAGE_BYTES),
        }
    }
}

/// The record's statements about `alias` at `revision` stating `statements`.
fn record_lines(alias: &str, revision: &str, statements: &BTreeSet<String>) -> BTreeSet<String> {
    let subject = NamedNode::new_unchecked(alias);
    let literal = |text: &str| {
        Triple::new(
            subject.clone(),
            NamedNode::new_unchecked(STATEMENTS),
            Literal::new_simple_literal(text),
        )
        .to_string()
    };
    let mut out = BTreeSet::new();
    out.insert(
        Triple::new(
            subject.clone(),
            NamedNode::new_unchecked(REVISION),
            Literal::new_simple_literal(if revision == PENDING {
                PENDING.to_string()
            } else {
                format!("{revision} {}", statements_digest(statements))
            }),
        )
        .to_string(),
    );
    // Each chunk opens with a comment line naming its own digest, so the chunks of one
    // document differ in their first characters: the key a record page resumes after.
    let headed = |chunk: &str| format!("# {}\n{chunk}", blake3::hash(chunk.as_bytes()).to_hex());
    let mut chunk = String::new();
    for s in statements {
        if !chunk.is_empty() && chunk.len() + s.len() + 3 > RECORD_CHUNK_BYTES {
            out.insert(literal(&headed(&chunk)));
            chunk.clear();
        }
        chunk.push_str(s);
        chunk.push_str(" .\n");
    }
    if !chunk.is_empty() {
        out.insert(literal(&headed(&chunk)));
    }
    out
}

/// A SPARQL string literal holding `text`: the kernel's shared Turtle escaper,
/// `ikigai_core::turtle_literal`. Turtle's `STRING_LITERAL_QUOTE` and SPARQL's
/// `STRING_LITERAL2` take the same escapes for `\\`, `"`, LF and CR, and leave every other
/// character as it is, so the one escaper serves both; ikigai-rdf and ikigai-sparql export none.
fn sparql_string(text: &str) -> String {
    ikigai_core::turtle_literal(text)
}

/// `construct` on the record graph, an empty answer when the graph has no statements yet.
async fn construct_record(inv: &Invocation<'_>, graph: &str, query: &str) -> Result<Vec<Triple>> {
    match crate::graph::construct(inv, &[graph.to_string()], query).await {
        Ok(t) => Ok(t),
        Err(Error::NotFound(_)) => Ok(Vec::new()),
        Err(Error::Unresolved(_)) => Err(Error::NotFound(
            "no store answers urn:iki:store:graph-construct in this kernel; a host \
             ingests by binding ikigai-store beside this space"
                .to_string(),
        )),
        Err(e) => Err(e),
    }
}

/// A record statement's key: its subject and the SHA-256 of its whole literal, so two literals
/// that share their opening characters still have two keys.
type RecordKey = (String, String);

/// `FILTER` text for the keys at or after `from` and at or before `to`.
fn key_range(from: Option<&RecordKey>, to: Option<&RecordKey>, strict_from: bool) -> String {
    let mut parts = Vec::new();
    if let Some((s, h)) = from {
        let (s, h) = (sparql_string(s), sparql_string(h));
        let op = if strict_from { ">" } else { ">=" };
        parts.push(format!("(STR(?s) > {s} || (STR(?s) = {s} && ?h {op} {h}))"));
    }
    if let Some((s, h)) = to {
        let (s, h) = (sparql_string(s), sparql_string(h));
        parts.push(format!("(STR(?s) < {s} || (STR(?s) = {s} && ?h <= {h}))"));
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" FILTER({})", parts.join(" && "))
    }
}

/// Every statement of `graph` with `predicate`, read in as few queries as the bytes need.
///
/// First the keys and sizes are read (short lines, [`RECORD_SIZING_LINES`] a read, resuming
/// after the last key, never at an offset). Then the statements are grouped into ranges that
/// fit [`RECORD_PAGE_BYTES`] by the sizes they have, and each range is read once. So the
/// number of queries follows the bytes the record holds, not how many statements it has, and
/// every query that filters and sorts the predicate returns a full page.
async fn read_paged(
    inv: &Invocation<'_>,
    graph: &str,
    predicate: &str,
    limits: ReadLimits,
) -> Result<Vec<Triple>> {
    let ReadLimits {
        sizing_lines,
        page_bytes,
    } = limits;
    let mut sizes: Vec<(RecordKey, usize)> = Vec::new();
    let mut after: Option<RecordKey> = None;
    loop {
        let filter = key_range(after.as_ref(), None, true);
        let query = format!(
            "CONSTRUCT {{ ?s <{predicate}> ?x }} WHERE {{ ?s <{predicate}> ?o \
             BIND(SHA256(STR(?o)) AS ?h) BIND(CONCAT(?h, \" \", STR(STRLEN(STR(?o)))) AS ?x){filter} }} \
             ORDER BY STR(?s) ?h LIMIT {sizing_lines}"
        );
        let triples = construct_record(inv, graph, &query).await?;
        let read = triples.len();
        let mut batch: Vec<(RecordKey, usize)> = triples
            .iter()
            .filter_map(|t| {
                let NamedOrBlankNode::NamedNode(s) = &t.subject else {
                    return None;
                };
                let Term::Literal(l) = &t.object else {
                    return None;
                };
                let (hash, chars) = l.value().split_once(' ')?;
                Some((
                    (s.as_str().to_string(), hash.to_string()),
                    // A character is at most four bytes, two on the way to the answer's
                    // escapes at the most, and the page is half the answer's bound.
                    chars.parse::<usize>().ok()? * 2 + s.as_str().len() + 128,
                ))
            })
            .collect();
        batch.sort();
        after = batch.last().map(|(k, _)| k.clone());
        sizes.extend(batch);
        if read < sizing_lines || after.is_none() {
            break;
        }
    }
    // Ranges of whole statements, each under the page's bytes (a lone long one is its own).
    let mut ranges: Vec<(&RecordKey, &RecordKey)> = Vec::new();
    let mut start = 0;
    let mut bytes = 0;
    for (i, (_, size)) in sizes.iter().enumerate() {
        if i > start && bytes + size > page_bytes {
            ranges.push((&sizes[start].0, &sizes[i - 1].0));
            start = i;
            bytes = 0;
        }
        bytes += size;
    }
    if start < sizes.len() {
        ranges.push((&sizes[start].0, &sizes[sizes.len() - 1].0));
    }
    let whole = ranges.len() == 1;
    let mut out = Vec::new();
    for (from, to) in ranges {
        let filter = if whole {
            String::new()
        } else {
            key_range(Some(from), Some(to), false)
        };
        let query = format!(
            "CONSTRUCT {{ ?s <{predicate}> ?o }} WHERE {{ ?s <{predicate}> ?o \
             BIND(SHA256(STR(?o)) AS ?h){filter} }}"
        );
        out.extend(construct_record(inv, graph, &query).await?);
    }
    Ok(out)
}

/// The record as read: each document, the mode statements, the lift fingerprint statements.
type RecordRead = (
    BTreeMap<String, Recorded>,
    BTreeSet<String>,
    BTreeSet<String>,
);

/// Read the record graph in bounded pieces: each document's revisions and statements, by
/// its alias, and the mode statements it holds.
async fn read_record(inv: &Invocation<'_>, record: &str, limits: ReadLimits) -> Result<RecordRead> {
    let mut out: BTreeMap<String, Recorded> = BTreeMap::new();
    let modes = read_paged(inv, record, MODE, limits)
        .await?
        .iter()
        .map(|t| t.to_string())
        .collect();
    let fingerprints = read_paged(inv, record, LIFTED_UNDER, limits)
        .await?
        .iter()
        .map(|t| t.to_string())
        .collect();
    let revisions = read_paged(inv, record, REVISION, limits).await?;
    let chunks = read_paged(inv, record, STATEMENTS, limits).await?;
    for t in revisions.iter().chain(&chunks) {
        let (NamedOrBlankNode::NamedNode(s), Term::Literal(l)) = (&t.subject, &t.object) else {
            continue;
        };
        if !s.as_str().starts_with(DOCUMENT_PREFIX) {
            continue;
        }
        let entry = out.entry(s.as_str().to_string()).or_default();
        entry.lines.insert(t.to_string());
        if t.predicate.as_str() == REVISION {
            entry.revisions.insert(l.value().to_string());
        } else {
            entry.statements.extend(
                l.value()
                    .lines()
                    .map(|line| line.trim().trim_end_matches(" .").to_string())
                    .filter(|line| !line.is_empty() && !line.starts_with('#')),
            );
        }
    }
    Ok((out, modes, fingerprints))
}

/// `DELETE DATA` then `INSERT DATA` on `graph` through ikigai-store's narrow door, in as many
/// updates as keep each under [`UPDATE_BYTES`]; nothing sent when both are empty.
async fn update(
    inv: &Invocation<'_>,
    graph: &str,
    delete: &BTreeSet<String>,
    insert: &BTreeSet<String>,
) -> Result<()> {
    for (verb, set) in [("DELETE", delete), ("INSERT", insert)] {
        let mut batch = String::new();
        let mut pending = set.iter().peekable();
        while let Some(s) = pending.next() {
            batch.push_str(s);
            batch.push_str(" .\n");
            let full = pending
                .peek()
                .is_none_or(|next| batch.len() + next.len() + 3 > UPDATE_BYTES);
            if full {
                send(
                    inv,
                    graph,
                    &format!("{verb} DATA {{ GRAPH <{graph}> {{\n{batch}}} }}"),
                )
                .await?;
                batch.clear();
            }
        }
    }
    Ok(())
}

/// One update of `graph` through ikigai-store's narrow door.
async fn send(inv: &Invocation<'_>, graph: &str, update: &str) -> Result<()> {
    let request = Request::new(Verb::Sink, iri("urn:iki:store:graph-update")?)
        .with_arg("graph", ArgRef::Inline(graph.as_bytes().to_vec()))
        .with_arg("content", ArgRef::Inline(update.as_bytes().to_vec()));
    match inv.issue(request).await {
        Ok(_) => Ok(()),
        Err(Error::Unresolved(_)) => Err(Error::NotFound(
            "no store answers urn:iki:store:graph-update in this kernel; a host ingests by \
             binding ikigai-store beside this space"
                .to_string(),
        )),
        Err(e) => Err(e),
    }
}

/// A removal may have no document to lift. Check the same Source actions under the
/// caller's capability before reading the mapping or changing either graph.
async fn check_removal(inv: &Invocation<'_>, source: &str, config: &SourceConfig) -> Result<()> {
    if config.mapping.is_none() && config.lift.is_none() {
        return Ok(());
    }
    const ACTIONS: &str = "urn:kernel:actions";
    let request = Request::new(Verb::Source, iri(ACTIONS)?)
        .with_arg("verb", ArgRef::Inline(b"source".to_vec()))
        .with_arg("as", ArgRef::Inline(TURTLE.as_bytes().to_vec()));
    let actions = parse_rdf(&inv.issue(request).await?.bytes, TURTLE, ACTIONS, ACTIONS)?;
    // An exact offer with all inputs available suffices. Denied actions are absent,
    // templates are listed by pattern, and an offered lift can still restrict src.
    // In those cases validate the concrete call for the missing scopes. Only the
    // presence of src matters for authorization. No document is dereferenced.
    for (target, args) in [
        (&config.mapping, ""),
        (&config.lift, "src=urn:knowledge:document"),
    ] {
        let Some(target) = target else { continue };
        let offered = actions.iter().any(|t| {
            t.predicate.as_str() == "https://ikigai-rs.dev/ns#endpoint"
                && matches!(&t.object, Term::NamedNode(node) if node.as_str() == target)
                && !actions.iter().any(|input| {
                    input.subject == t.subject
                        && input.predicate.as_str() == "https://ikigai-rs.dev/ns#unavailableInput"
                })
        });
        if !offered {
            check_source(inv, source, target, args).await?;
        }
    }
    Ok(())
}

/// Validate the concrete action without issuing it. The kernel reports missing grants
/// without a SHACL constraint component. Ignore argument shape checks on this dry run.
async fn check_source(inv: &Invocation<'_>, source: &str, target: &str, args: &str) -> Result<()> {
    const VALIDATE: &str = "urn:kernel:validate";
    let request = Request::new(Verb::Source, iri(VALIDATE)?)
        .with_arg("endpoint", ArgRef::Inline(target.as_bytes().to_vec()))
        .with_arg("verb", ArgRef::Inline(b"source".to_vec()))
        .with_arg("args", ArgRef::Inline(args.as_bytes().to_vec()));
    let report = parse_rdf(&inv.issue(request).await?.bytes, TURTLE, VALIDATE, VALIDATE)?;
    let shape_errors: std::collections::HashSet<_> = report
        .iter()
        .filter(|t| t.predicate.as_str() == "http://www.w3.org/ns/shacl#sourceConstraintComponent")
        .map(|t| &t.subject)
        .collect();
    let mut lacking = Vec::new();
    for t in &report {
        if t.predicate.as_str() != "http://www.w3.org/ns/shacl#resultMessage"
            || shape_errors.contains(&t.subject)
        {
            continue;
        }
        if let Term::Literal(message) = &t.object {
            if let Some(scope) = message
                .value()
                .strip_prefix("the capability does not grant `")
                .and_then(|rest| rest.split_once('`').map(|(scope, _)| scope))
            {
                lacking.push(scope.to_string());
            } else {
                return Err(Error::Denied(message.value().to_string().into()));
            }
        }
    }
    if !lacking.is_empty() {
        return Err(Error::Denied(Denial::lacking(
            format!(
                "removing documents from the source `{source}` takes `{}`",
                lacking.join("`, `")
            ),
            lacking,
        )));
    }
    Ok(())
}

/// The endpoint at [`INGEST_TEMPLATE`].
#[derive(Default)]
pub(crate) struct IngestEndpoint {
    limits: ReadLimits,
}

#[cfg(test)]
impl IngestEndpoint {
    pub(crate) fn reading(limits: ReadLimits) -> Self {
        IngestEndpoint { limits }
    }
}

#[async_trait]
impl Endpoint for IngestEndpoint {
    async fn invoke(&self, inv: &Invocation<'_>) -> Result<Representation> {
        // Ingest writes, so only Sink runs it: every other verb is refused before anything.
        if inv.request.verb != Verb::Sink {
            return Err(Error::Unsupported {
                verb: Some(inv.request.verb),
                detail: format!(
                    "{} is ingest, which only Sink runs; read the source's graph from the \
                     store, urn:iki:store:graph-construct",
                    inv.request.target.as_str()
                ),
            });
        }
        // The HTTP door puts `content` on every Sink (empty when the body is) and `received` on
        // every write, `content-type`, `client` and `principal` when it has them: an empty
        // `content` is no content, and the door's own names are ignored. Content with bytes
        // in it, and any other argument, are refused, never ignored.
        for (name, arg) in &inv.request.args {
            match name.as_str() {
                "content" if matches!(arg, ArgRef::Inline(b) if b.is_empty()) => {}
                "content" => {
                    return Err(Error::InvalidArgument {
                        name: "content".to_string(),
                        detail: "ingest takes no content: it reads the source's documents \
                                 itself; send the Sink with no content"
                            .to_string(),
                    });
                }
                "received" | "client" | "principal" | "content-type" | "as" => {}
                other => {
                    return Err(Error::InvalidArgument {
                        name: other.to_string(),
                        detail: format!(
                            "ingest takes no argument, and was sent `{other}`: nothing was \
                             read or written; send the Sink with no arguments"
                        ),
                    });
                }
            }
        }
        let source = inv
            .bindings
            .get("s")
            .ok_or_else(|| Error::MissingArgument("s".to_string()))?;
        check_name("name", source).map_err(|e| match e {
            Error::InvalidArgument { detail, .. } => Error::InvalidArgument {
                name: "s".to_string(),
                detail,
            },
            e => e,
        })?;
        let graph = source_graph(source);
        let record = record_graph(source);
        // Every grant before anything is read: the source, and the store graphs written.
        let mut lacking = Vec::new();
        for scope in [
            source_scope(source),
            format!("{STORE_GRAPH_WRITE_PREFIX}{graph}"),
            format!("{STORE_GRAPH_WRITE_PREFIX}{record}"),
            format!("{STORE_GRAPH_READ_PREFIX}{record}"),
        ] {
            if !inv.capability.allows(&scope) {
                lacking.push(format!("`{scope}`"));
            }
        }
        if !lacking.is_empty() {
            return Err(Error::Denied(
                format!(
                    "ingesting the source `{source}` takes {}",
                    lacking.join(", ")
                )
                .into(),
            ));
        }
        let config = read_config(inv, source).await?;
        let Some(base) = config.base.clone() else {
            return Err(Error::Endpoint(format!(
                "source `{source}` holds no documents: knowledge/source/{source}.ttl must state \
                 `<> <{DOCUMENT_BASE}> <iri>` to be ingested"
            )));
        };
        let ids = documents(inv, source, &base, &config.include).await?;
        let (recorded, recorded_modes, recorded_fingerprints) =
            read_record(inv, &record, self.limits).await?;
        // Every listed, usable name will be current or kept, even if its lift fails.
        // Use the same set of removals for authorization and for the updates below.
        let mut gone: BTreeMap<_, _> = recorded.iter().collect();
        let mut aliases = Vec::with_capacity(ids.len());
        let mut left_out = 0;
        for id in &ids {
            let alias = document_iri(source, id);
            // A name past the record's bound refuses the ingest, before anything is written.
            if alias.len() > RECORD_NAME_BYTES {
                return Err(Error::Endpoint(format!(
                    "the document `{id}` of the source `{source}` is named by {} bytes, more \
                     than the {RECORD_NAME_BYTES} the record holds of one name: nothing was \
                     written; shorten its path or leave it out with knowledge:include",
                    alias.len()
                )));
            }
            // A name no sub-request can carry is left out, read by nothing, and counted.
            if carried(&alias).is_err() {
                left_out += 1;
                continue;
            }
            gone.remove(&alias);
            aliases.push(alias);
        }
        if !gone.is_empty() {
            check_removal(inv, source, &config).await?;
        }
        // Read the mapping for the fingerprint before reading any document text.
        let mapping_text = match &config.mapping {
            Some(mapping) => Some(read_mapping(inv, source, mapping).await?),
            None => None,
        };
        // What a document's lift depends on besides the document: the declared lift, the
        // declared mapping and its text. A document whose revision is the one the record
        // settled, under the same fingerprint, states what the record holds: it is not lifted.
        let fingerprint = Triple::new(
            NamedNode::new_unchecked(source_iri(source)),
            NamedNode::new_unchecked(LIFTED_UNDER),
            Literal::new_simple_literal(
                blake3::hash(
                    format!(
                        "{}\n{}\n{}",
                        config.lift.as_deref().unwrap_or(""),
                        config.mapping.as_deref().unwrap_or(""),
                        mapping_text.as_deref().unwrap_or("")
                    )
                    .as_bytes(),
                )
                .to_hex()
                .to_string(),
            ),
        )
        .to_string();
        // What each document states now, lifted under the caller's capability.
        let mut now: BTreeMap<String, Current> = BTreeMap::new();
        let mut unliftable = 0;
        let mut kept: BTreeMap<String, Recorded> = BTreeMap::new();
        let mut too_long = 0;
        for alias in aliases {
            let bytes = inv.source(&iri(&alias)?).await?.bytes;
            let revision = format!(
                "{}{}",
                crate::REVISION_ALGORITHM,
                blake3::hash(&bytes).to_hex()
            );
            // The record's own statements stand for a document it settled at this revision
            // under this lift and mapping: nothing is lifted, so a no-change ingest lifts
            // nothing.
            if recorded_fingerprints.contains(&fingerprint) {
                if let Some(before) = recorded.get(&alias) {
                    if before.revision() == Some(revision.as_str()) {
                        now.insert(
                            alias,
                            Current {
                                revision,
                                statements: before.statements.clone(),
                            },
                        );
                        continue;
                    }
                }
            }
            // A document that cannot be lifted is left out and counted, never the whole run:
            // what the record had of it stays, made pending so the next ingest lifts it again.
            let triples = match lift_checked(inv, &alias, source, &config).await? {
                Ok(triples) => triples,
                Err(_) => {
                    unliftable += 1;
                    if let Some(before) = recorded.get(&alias) {
                        kept.insert(alias, before.clone());
                    }
                    continue;
                }
            };
            if let Some(t) = triples.iter().find(|t| {
                matches!(t.subject, NamedOrBlankNode::BlankNode(_))
                    || matches!(t.object, Term::BlankNode(_))
            }) {
                return Err(Error::Endpoint(format!(
                    "the lift of `{alias}` has a blank node in `{t}`, which no later ingest \
                     could remove exactly: nothing was written; have the lift or the mapping \
                     name every resource with an IRI"
                )));
            }
            // A statement whose record line would not fit one update is left out and counted.
            let mut statements = lines(&triples);
            statements.retain(|s| {
                let fits = record_lines(&alias, PENDING, &BTreeSet::from([s.clone()]))
                    .iter()
                    .all(|line| line.len() + 3 <= RECORD_LINE_BYTES);
                if !fits {
                    too_long += 1;
                }
                fits
            });
            now.insert(
                alias,
                Current {
                    revision,
                    statements,
                },
            );
        }
        let (mut added, mut replaced, mut unchanged) = (0, 0, 0);
        let mut deleted: BTreeSet<String> = BTreeSet::new();
        let mut inserted: BTreeSet<String> = BTreeSet::new();
        // The record's three steps: name the pending documents' statements, old and new;
        // settle them; forget the documents that are gone.
        let mut pend_insert: BTreeSet<String> = BTreeSet::new();
        let mut pend_delete: BTreeSet<String> = BTreeSet::new();
        let mut settle_insert: BTreeSet<String> = BTreeSet::new();
        let mut settle_delete: BTreeSet<String> = BTreeSet::new();
        let mut forget: BTreeSet<String> = BTreeSet::new();
        // What some current document states: never deleted, whoever stated it before.
        // A kept document's statements count as stated: they stay until it lifts again.
        let stated: BTreeSet<&String> = now
            .values()
            .flat_map(|r| &r.statements)
            .chain(kept.values().flat_map(|r| &r.statements))
            .collect();
        for (alias, current) in &now {
            let before = recorded.get(alias);
            let settled = before.and_then(Recorded::revision);
            if settled == Some(current.revision.as_str())
                && before.is_some_and(|b| b.statements == current.statements)
            {
                unchanged += 1;
                continue;
            }
            if before.is_some() {
                replaced += 1;
            } else {
                added += 1;
            }
            let old = before.cloned().unwrap_or_default();
            for s in old.statements.difference(&current.statements) {
                if !stated.contains(s) {
                    deleted.insert(s.clone());
                }
            }
            if settled.is_some() {
                inserted.extend(current.statements.difference(&old.statements).cloned());
            } else {
                // Pending, or new: what a stopped run inserted is not known, so all of it.
                inserted.extend(current.statements.iter().cloned());
            }
            let named: BTreeSet<String> =
                old.statements.union(&current.statements).cloned().collect();
            let pending = record_lines(alias, PENDING, &named);
            let settled = record_lines(alias, &current.revision, &current.statements);
            settle_delete.extend(pending.difference(&settled).cloned());
            pend_delete.extend(old.lines.difference(&pending).cloned());
            pend_insert.extend(pending);
            settle_insert.extend(settled);
        }
        // A kept document is made pending, its statements still named, so the next ingest
        // lifts it again, whatever its revision and the fingerprint then.
        for (alias, before) in &kept {
            let pending = record_lines(alias, PENDING, &before.statements);
            pend_delete.extend(before.lines.difference(&pending).cloned());
            pend_insert.extend(pending);
        }
        let removed = gone.len();
        for (alias, before) in gone {
            for s in &before.statements {
                if !stated.contains(s) {
                    deleted.insert(s.clone());
                }
            }
            // Pending before its statements leave the graph, so a stop after that and a
            // document that comes back with the same revision is redone whole, never skipped.
            let pending = record_lines(alias, PENDING, &before.statements);
            pend_delete.extend(before.lines.difference(&pending).cloned());
            forget.extend(before.lines.union(&pending).cloned());
            pend_insert.extend(pending);
        }
        // The mode is recorded on the source's own IRI, and answered below.
        let mode = Triple::new(
            NamedNode::new_unchecked(source_iri(source)),
            NamedNode::new_unchecked(MODE),
            NamedNode::new_unchecked(config.mode),
        )
        .to_string();
        let stale_modes: BTreeSet<String> = recorded_modes
            .iter()
            .filter(|m| **m != mode)
            .cloned()
            .collect();
        if !recorded_modes.contains(&mode) {
            settle_insert.insert(mode);
        }
        // The fingerprints the record holds besides the current one: deleted first, below.
        let stale_fingerprints: BTreeSet<String> = recorded_fingerprints
            .iter()
            .filter(|f| **f != fingerprint)
            .cloned()
            .collect();
        // In an order from which the next ingest recovers wherever this one stops, so the
        // documents' graph never holds a statement the record does not name:
        // 1. the record names each changed document's old and new statements, pending, so
        //    its revision matches nothing and the next ingest redoes it whole; a removed
        //    document is made pending too, so one that comes back is redone whole;
        // 2. the documents' graph: what no current document states is deleted, what one
        //    states inserted;
        // 3. the record settles each changed document at its revision, then forgets each
        //    document that is gone.
        // Every step is written in updates under UPDATE_BYTES, inserts before deletes in the
        // record, so a stop between two updates leaves a document pending, never unnamed.
        // The old fingerprints go first, before any document is settled under the new one, and
        // the new one is written last: a stop between leaves NO fingerprint, so the next
        // ingest lifts every document again, never one settled under a mapping that is gone
        // beside a fingerprint that reads as current.
        update(inv, &record, &stale_fingerprints, &BTreeSet::new()).await?;
        update(inv, &record, &BTreeSet::new(), &pend_insert).await?;
        update(inv, &record, &pend_delete, &BTreeSet::new()).await?;
        update(inv, &graph, &deleted, &inserted).await?;
        update(inv, &record, &BTreeSet::new(), &settle_insert).await?;
        let settle_delete: BTreeSet<String> = settle_delete
            .difference(&settle_insert)
            .cloned()
            .chain(stale_modes)
            .collect();
        update(inv, &record, &settle_delete, &BTreeSet::new()).await?;
        update(inv, &record, &forget, &BTreeSet::new()).await?;
        if !recorded_fingerprints.contains(&fingerprint) {
            update(
                inv,
                &record,
                &BTreeSet::new(),
                &BTreeSet::from([fingerprint]),
            )
            .await?;
        }
        let documents = now.len();
        let noun = if documents == 1 {
            "document"
        } else {
            "documents"
        };
        let statement_noun = if too_long == 1 {
            "statement"
        } else {
            "statements"
        };
        let body = format!(
            "ingest {source}: {documents} {noun} into {graph}, mode {}\n\
             added {added}, replaced {replaced}, removed {removed}, unchanged {unchanged}\n\
             statements inserted {}, deleted {}\n\
             left out {}: {left_out} whose name holds a comma, {unliftable} that could not be \
             lifted\n\
             left out {too_long} {statement_noun} among the documents lifted in this run: each, as the record writes it, is longer than \
             the {RECORD_LINE_BYTES} bytes this crate puts in one update\n",
            config.mode_name(),
            inserted.len(),
            deleted.len(),
            left_out + unliftable
        );
        Ok(Representation::new(ReprType::new(TEXT), body.into_bytes()))
    }

    fn describe(&self) -> Description {
        Description::new(INGEST_ID)
            .title("Knowledge source ingest")
            .summary(
                "Sink: bring the store's named graph urn:knowledge:graph:source:{s} in step \
                 with the source's documents (under its knowledge:documentBase, as its \
                 knowledge:include globs take them), each lifted as \
                 urn:knowledge:lift:document:{d} answers it. A document whose revision or \
                 lift changed has exactly its own statements replaced; a document that is \
                 gone has them removed; a statement another document still states stays. \
                 Each document's revision and statements are recorded in \
                 urn:knowledge:record:source:{s}. Running it twice changes nothing. Never \
                 writes a file: the declaration's knowledge:mode is answered, and enforced by \
                 whatever writes. Answers what it did as counts, text/plain, in five lines: \
                 the documents, graph and mode; added, replaced, removed and unchanged \
                 documents; statements inserted and deleted; documents left out because their \
                 name holds a comma or because they could not be lifted (a lift that answers no RDF or RDF that does \
                 not parse, a structure or a mapped answer past 10000 statements, a lift's RDF past \
                 8 MiB or nested past the depth bound; what the record had \
                 of one stays, and it is lifted again next time); and statements left out of the documents lifted in this run because their record \
                 line is longer than one update (512 KiB). Refused, before anything is written: any \
                 verb but Sink (unsupported), a Sink with non-empty content or any argument but \
                 the HTTP door's own (received, client, principal, content-type, as), an \
                 invalid source name, a missing or unreadable declaration, a caller missing \
                 a grant below, a declaration with no knowledge:documentBase or one not ending in `/`, a directory whose two listings differ in length or name a child with no last segment, more than \
                 10000 documents, a directory more than 32 below the base, a document name longer \
                 than 512 bytes, a lift with a blank node, a glob that does not parse or is \
                 longer than 1024 bytes, the SPARQL engine refusing to run the mapping (a mapped answer past its byte or row \
                 bound included) which refuses the whole ingest, and a kernel with no store, lift or SPARQL engine bound. Takes \
                 urn:cap:knowledge:read:source:name:{s}, \
                 urn:cap:store:write:graph:<both graphs>, \
                 urn:cap:store:read:graph:<the record>, and what each lift takes.",
            )
            .verb(Verb::Sink)
            .verb(Verb::Meta)
            .requires(SOURCE_READ)
            .requires(FS_READ)
            .requires(STORE_GRAPH_READ)
            .requires(STORE_GRAPH_WRITE)
            .input(
                ArgSpec::new("s")
                    .summary("the source's name: the file knowledge/source/{s}.ttl")
                    .class(XSD_STRING)
                    .binding(),
            )
            .output(TEXT)
    }
}
