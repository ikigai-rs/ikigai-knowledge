//! A source declares its lift, its mapping, its include and its mode; a document is lifted
//! and mapped under the caller's capability, and ingest keeps the store's copy in step
//! (ledger #4800).
//!
//! The lift here is a STUB bound at `urn:test:lift`: it answers one block per non-blank
//! line of the document it is given (`src=`), with the line's character range, plus one
//! statement every document shares. Nothing about any document format is in the crate or
//! in this test. The mapping is a stub too, at `urn:test:mapping`, whose text is a SPARQL
//! CONSTRUCT that ikigai-sparql runs at `urn:sparql:construct`, as a host binds it.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use common::*;
use ikigai_core::{
    Capability, Description, Endpoint, EndpointSpace, Error, Fallback, Invocation, Iri, Kernel,
    ReprType, Representation, Request, Resolution, Scope, Space, UriTemplate, Verb,
};
use ikigai_knowledge::{
    document_iri, lift_iri, record_graph, source_graph, source_scope, CHUNK_PREFIX,
    STORE_GRAPH_WRITE_PREFIX,
};

const LIFT_SCOPE: &str = "urn:cap:test:lift";
const MAPPING_SCOPE: &str = "urn:cap:test:mapping";
const DECLARATION: &str = "@prefix knowledge: <https://ikigai-rs.dev/ns/knowledge#> .
<> knowledge:documentBase <urn:knowledge:file:path:notes/> ;
   knowledge:lift <urn:test:lift> ;
   knowledge:mapping <urn:test:mapping> ;
   knowledge:include \"**/*.txt\" ;
   knowledge:mode knowledge:Mirror .
";
/// The mapping: each block's line becomes its `dcterms:description`, its range kept, and
/// the shared statement kept as is. The stub's own `urn:test:line` never reaches the lift.
const MAPPING: &str = "PREFIX oa: <http://www.w3.org/ns/oa#>
CONSTRUCT {
  ?b <http://purl.org/dc/terms/description> ?line ; oa:start ?s ; oa:end ?e .
  <urn:test:corpus> <urn:test:has> ?shared .
} WHERE {
  { ?b <urn:test:line> ?line ; oa:start ?s ; oa:end ?e . }
  UNION { <urn:test:corpus> <urn:test:has> ?shared . }
}";

/// The stub lift: one block per non-blank line of `src=`, and one shared statement.
struct StubLift(Arc<AtomicUsize>, bool, &'static str);

#[async_trait]
impl Endpoint for StubLift {
    async fn invoke(&self, inv: &Invocation<'_>) -> ikigai_core::Result<Representation> {
        self.0.fetch_add(1, Ordering::SeqCst);
        let src = inv.inline_str("src")?.to_string();
        let text = String::from_utf8(
            inv.source(&Iri::parse(src.clone()).expect("an IRI"))
                .await?
                .bytes
                .to_vec(),
        )
        .expect("UTF-8");
        let mut out = String::from("<urn:test:corpus> <urn:test:has> \"shared\" .\n");
        let mut at = 0;
        for (n, line) in text.split_inclusive('\n').enumerate() {
            let body = line.trim_end_matches('\n');
            let length = body.chars().count();
            if !body.trim().is_empty() {
                out.push_str(&format!(
                    "<{src}#line-{n}> <urn:test:line> \"{}{body}\" ; \
                     <http://www.w3.org/ns/oa#start> {at} ; <http://www.w3.org/ns/oa#end> {} .\n",
                    self.2,
                    at + length
                ));
            }
            at += line.chars().count();
        }
        let repr = Representation::new(ReprType::new("text/turtle"), out.into_bytes());
        Ok(if self.1 { repr.cacheable() } else { repr })
    }

    fn describe(&self) -> Description {
        Description::new("stub-lift")
            .verb(Verb::Source)
            .requires(LIFT_SCOPE)
            .requires("urn:cap:fs:read:*")
            .output("text/turtle")
    }
}

/// The stub mapping: the query's text.
struct StubMapping(Arc<std::sync::Mutex<String>>, bool, Arc<AtomicUsize>);

#[async_trait]
impl Endpoint for StubMapping {
    async fn invoke(&self, _inv: &Invocation<'_>) -> ikigai_core::Result<Representation> {
        self.2.fetch_add(1, Ordering::SeqCst);
        let repr = Representation::new(
            ReprType::new("application/sparql-query"),
            self.0.lock().unwrap().clone().into_bytes(),
        );
        Ok(if self.1 { repr.cacheable() } else { repr })
    }

    fn describe(&self) -> Description {
        Description::new("stub-mapping")
            .verb(Verb::Source)
            .requires(MAPPING_SCOPE)
            .output("application/sparql-query")
    }
}

/// The store's space, its `graph-update` door failing on the `fail_at`-th call (1-based; 0
/// never fails), counting every call in `calls`.
struct Failing {
    inner: Arc<dyn Space>,
    calls: Arc<AtomicUsize>,
    fail_at: Arc<AtomicUsize>,
}

struct FailingEndpoint {
    inner: Arc<dyn Endpoint>,
    calls: Arc<AtomicUsize>,
    fail_at: Arc<AtomicUsize>,
}

#[async_trait]
impl Endpoint for FailingEndpoint {
    async fn invoke(&self, inv: &Invocation<'_>) -> ikigai_core::Result<Representation> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst) + 1;
        if n == self.fail_at.load(Ordering::SeqCst) {
            return Err(Error::Unavailable(format!(
                "update {n} stopped by the test"
            )));
        }
        self.inner.invoke(inv).await
    }

    fn describe(&self) -> Description {
        self.inner.describe()
    }
}

impl Space for Failing {
    fn resolve(&self, request: &Request, scope: &Scope) -> Resolution {
        let update = request.target.as_str() == "urn:iki:store:graph-update";
        let resolution = self.inner.resolve(request, scope);
        if !update {
            return resolution;
        }
        let (calls, fail_at) = (self.calls.clone(), self.fail_at.clone());
        resolution.map_endpoint(move |inner| {
            Arc::new(FailingEndpoint {
                inner,
                calls,
                fail_at,
            })
        })
    }
}

struct Host {
    scratch: Scratch,
    kernel: Kernel,
    lifts: Arc<AtomicUsize>,
    /// The text `urn:test:mapping` answers.
    mapping: Arc<std::sync::Mutex<String>>,
    mapping_reads: Arc<AtomicUsize>,
    /// How many store updates were sent, and the one (1-based, 0 never) that fails.
    calls: Arc<AtomicUsize>,
    fail_at: Arc<AtomicUsize>,
}

fn host_with(tag: &str, mapping: &str) -> Host {
    host_opts(tag, mapping, true)
}

/// A host whose lift and mapping are not cacheable, so every ingest that asks the lift runs it
/// (the count in `lifts` is then the number of lifts an ingest asked for).
fn host_uncached(tag: &str) -> Host {
    host_opts(tag, MAPPING, false)
}

fn host_opts(tag: &str, mapping: &str, cacheable: bool) -> Host {
    host_sparql(tag, mapping, cacheable, ikigai_sparql::space())
}

/// A host whose SPARQL engine is `sparql`, so a test can give it smaller answer bounds.
fn host_sparql(tag: &str, mapping: &str, cacheable: bool, sparql: EndpointSpace) -> Host {
    let scratch = Scratch::new(tag);
    scratch.declare("notes", DECLARATION);
    write(&scratch, "notes/a.txt", "Alpha one.\n\nAlpha two.\n");
    write(&scratch, "notes/b.txt", "Beta one.\n");
    write(&scratch, "notes/sub/c.txt", "Gamma.\n");
    write(&scratch, "notes/skip.md", "Not included.\n");
    let lifts = Arc::new(AtomicUsize::new(0));
    let mapping_reads = Arc::new(AtomicUsize::new(0));
    let mapping_text = Arc::new(std::sync::Mutex::new(mapping.to_string()));
    let stubs = EndpointSpace::new()
        .bind(
            UriTemplate::parse("urn:test:lift").unwrap(),
            StubLift(lifts.clone(), cacheable, ""),
        )
        .bind(
            UriTemplate::parse("urn:test:mapping").unwrap(),
            StubMapping(mapping_text.clone(), cacheable, mapping_reads.clone()),
        )
        .bind(
            UriTemplate::parse("urn:test:lift2").unwrap(),
            StubLift(lifts.clone(), cacheable, "second: "),
        )
        .bind(
            UriTemplate::parse("urn:test:mapping2").unwrap(),
            StubMapping(mapping_text.clone(), cacheable, mapping_reads.clone()),
        );
    let store = ikigai_store::DurableStore::in_memory().expect("a store");
    let calls = Arc::new(AtomicUsize::new(0));
    let fail_at = Arc::new(AtomicUsize::new(0));
    let spaces: Vec<Arc<dyn Space>> = vec![
        Arc::new(ikigai_knowledge::space()),
        Arc::new(mount(&scratch)),
        Arc::new(Failing {
            inner: Arc::new(ikigai_store::space(store)),
            calls: calls.clone(),
            fail_at: fail_at.clone(),
        }),
        Arc::new(sparql),
        Arc::new(stubs),
    ];
    let kernel = Kernel::new(Arc::new(Fallback::new(spaces)));
    Host {
        scratch,
        kernel,
        lifts,
        mapping: mapping_text,
        mapping_reads,
        calls,
        fail_at,
    }
}

fn host(tag: &str) -> Host {
    host_with(tag, MAPPING)
}

fn write(scratch: &Scratch, path: &str, text: &str) {
    let file = scratch.knowledge().join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, text).unwrap();
}

/// Everything ingest and the reads below take, less `without`.
fn caller(h: &Host, without: &[&str]) -> Capability {
    let graph = source_graph("notes");
    let record = record_graph("notes");
    let scopes = [
        source_scope("notes"),
        format!("urn:cap:fs:read:{}", h.scratch.knowledge().display()),
        LIFT_SCOPE.to_string(),
        MAPPING_SCOPE.to_string(),
        format!("{STORE_GRAPH_WRITE_PREFIX}{graph}"),
        format!("{STORE_GRAPH_WRITE_PREFIX}{record}"),
        ikigai_store::cap_read_graph(&graph),
        ikigai_store::cap_read_graph(&record),
        ikigai_knowledge::chunking_scope("prose"),
    ];
    Capability::scoped(
        scopes
            .into_iter()
            .filter(|s| !without.contains(&s.as_str())),
    )
}

fn ingest(h: &Host, cap: &Capability) -> Result<String, Error> {
    issue(
        &h.kernel,
        Request::new(
            Verb::Sink,
            Iri::parse(source_graph("notes")).expect("an IRI"),
        ),
        cap,
    )
    .map(|r| text(&r))
}

fn lift(h: &Host, id: &str, cap: &Capability) -> Result<String, Error> {
    let iri = lift_iri(&document_iri("notes", id));
    issue(
        &h.kernel,
        request(Verb::Source, &iri, &[("as", "application/n-triples")]),
        cap,
    )
    .map(|r| text(&r))
}

/// The source's graph in the store, sorted N-Triples lines.
fn stored(h: &Host, graph: &str) -> Vec<String> {
    let repr = issue(
        &h.kernel,
        request(
            Verb::Source,
            "urn:iki:store:graph-construct",
            &[
                ("graph", graph),
                ("query", "CONSTRUCT { ?s ?p ?o } WHERE { ?s ?p ?o }"),
                ("as", "application/n-triples"),
            ],
        ),
        &Capability::root(),
    )
    .expect("the store's graph");
    let mut lines: Vec<String> = text(&repr).lines().map(str::to_string).collect();
    lines.sort();
    lines
}

fn edit(h: &Host, path: &str, text: &str) {
    write(&h.scratch, path, text);
    h.kernel
        .cut(format!("{}{path}", ikigai_knowledge::FILE_PREFIX).as_str());
}

fn described(lines: &[String], words: &str) -> bool {
    lines
        .iter()
        .any(|l| l.contains("<http://purl.org/dc/terms/description>") && l.contains(words))
}

// ------------------------------------------------------------------------------ the lift

#[test]
fn a_document_is_lifted_by_the_declared_lift_and_mapped() {
    let h = host("lift-mapped");
    let lifted = lift(&h, "a.txt", &caller(&h, &[])).unwrap();
    let alias = document_iri("notes", "a.txt");
    assert!(
        lifted.contains(&format!(
            "<{alias}#line-0> <http://purl.org/dc/terms/description> \"Alpha one.\""
        )),
        "{lifted}"
    );
    assert!(lifted.contains(&format!(
        "<{alias}#line-2> <http://www.w3.org/ns/oa#start> \"12\""
    )));
    // The mapping is what the lift answers: the stub's own predicate is gone.
    assert!(!lifted.contains("urn:test:line"), "{lifted}");
    // Turtle is the default face.
    let turtle = issue(
        &h.kernel,
        request(Verb::Source, &lift_iri(&alias), &[]),
        &caller(&h, &[]),
    )
    .unwrap();
    assert_eq!(turtle.repr_type.media_type, "text/turtle");
}

#[test]
fn a_caller_without_the_lifts_scope_is_refused_before_the_document_is_read() {
    let h = host("lift-no-lift-scope");
    let err = lift(&h, "a.txt", &caller(&h, &[LIFT_SCOPE])).unwrap_err();
    assert!(matches!(err, Error::Denied(_)), "{err:?}");
    assert_eq!(h.lifts.load(Ordering::SeqCst), 0, "the lift never ran");
    // The same caller with the scope is served: the refusal was the scope.
    assert!(lift(&h, "a.txt", &caller(&h, &[])).is_ok());
}

#[test]
fn a_caller_without_the_mappings_scope_is_refused_before_the_document_is_read() {
    let h = host("lift-no-mapping-scope");
    let err = lift(&h, "a.txt", &caller(&h, &[MAPPING_SCOPE])).unwrap_err();
    assert!(matches!(err, Error::Denied(_)), "{err:?}");
    assert_eq!(h.lifts.load(Ordering::SeqCst), 0, "the lift never ran");
    let err = ingest(&h, &caller(&h, &[MAPPING_SCOPE])).unwrap_err();
    assert!(matches!(err, Error::Denied(_)), "{err:?}");
    assert_eq!(h.lifts.load(Ordering::SeqCst), 0, "ingest lifted nothing");
}

#[test]
fn a_caller_without_the_source_is_refused_typed() {
    let h = host("lift-no-source");
    let cap = caller(&h, &[&source_scope("notes")]);
    assert!(matches!(lift(&h, "a.txt", &cap), Err(Error::Denied(_))));
    assert!(matches!(ingest(&h, &cap), Err(Error::Denied(_))));
    assert_eq!(h.lifts.load(Ordering::SeqCst), 0);
}

#[test]
fn a_mappings_output_past_the_cap_is_refused_in_words() {
    // Every block times 10,000 values: past the cap of 10,000 statements per document.
    let values: String = (0..10_000).map(|n| format!("{n} ")).collect();
    let mapping = format!(
        "CONSTRUCT {{ ?b <urn:test:n> ?n }} WHERE {{ ?b <urn:test:line> ?l . VALUES ?n {{ {values}}} }}"
    );
    let h = host_with("lift-cap", &mapping);
    let err = lift(&h, "a.txt", &caller(&h, &[])).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("statements of")
            && message.contains("more than the 10000")
            && message.contains("refused, not cut"),
        "{message}"
    );
}

/// Review 10, Run 3 item 3: the structure has a cap of its own, said in its own words, so a
/// mapping that answers one statement over a structure past the cap is not told to narrow.
#[test]
fn a_structure_past_its_cap_is_refused_in_its_own_words_whatever_the_mapping_makes() {
    let h = host_with(
        "lift-structure-cap",
        "CONSTRUCT { <urn:x:a> <urn:x:p> \"one\" } WHERE { }",
    );
    // 10,001 lines: the stub lift answers three statements a line, one shared.
    let long: String = (0..10_001).map(|n| format!("line {n}\n")).collect();
    write(&h.scratch, "notes/long.txt", &long);
    let message = lift(&h, "long.txt", &caller(&h, &[]))
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("the structure of")
            && message.contains("before any mapping")
            && message.contains("refused, not cut")
            && !message.contains("narrow the mapping"),
        "{message}"
    );
    // The same mapping over a short document answers its one statement.
    let short = lift(&h, "b.txt", &caller(&h, &[])).unwrap();
    assert_eq!(short, "<urn:x:a> <urn:x:p> \"one\" .\n");
}

/// Review 10, Run 3 item 3: an engine that refuses a mapping's answer for its BYTES is never
/// reported as a statement count.
#[test]
fn a_mappings_answer_refused_for_its_bytes_is_not_called_a_statement_count() {
    let bound = ikigai_sparql::budget::AnswerBound::new(100_000, 2_048).unwrap();
    let sparql = ikigai_sparql::space_with_bounds(std::time::Duration::from_secs(30), bound);
    // A handful of statements, each with a long literal: past 2 KiB, far under 10,000.
    let mapping = "CONSTRUCT { ?b <urn:test:n> ?long } WHERE { ?b <urn:test:line> ?l . \
                   BIND(CONCAT(?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, \
                   ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, \
                   ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, \
                   ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, \
                   ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, \
                   ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, \
                   ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, \
                   ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, \
                   ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, \
                   ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l, ?l) \
                   AS ?long) }";
    let h = host_sparql("lift-byte-cap", mapping, true, sparql);
    let err = lift(&h, "a.txt", &caller(&h, &[])).unwrap_err();
    let message = err.to_string();
    assert!(message.contains("bytes"), "{message}");
    assert!(!message.contains("statements"), "{message}");
}

// --------------------------------------------------------------------------- passages

#[test]
fn a_lifted_documents_passages_are_its_blocks() {
    let h = host("lift-chunk");
    write(
        &h.scratch,
        "chunking/prose.ttl",
        "<> <https://ikigai-rs.dev/ns/knowledge#maxCharacters> 1000 .\n",
    );
    let alias = document_iri("notes", "a.txt");
    let list = issue(
        &h.kernel,
        request(
            Verb::Source,
            &format!("{CHUNK_PREFIX}{alias}:chunking:prose"),
            &[],
        ),
        &caller(&h, &[]),
    )
    .map(|r| text(&r))
    .unwrap();
    // Under the paragraph rule at 1000 characters this would be ONE passage, 0-22; the
    // lift's blocks are its two lines.
    assert_eq!(
        list,
        format!(
            "{}\n{}\n",
            ikigai_knowledge::passage_iri(&alias, 0, 10),
            ikigai_knowledge::passage_iri(&alias, 12, 22)
        )
    );
    let second = issue(
        &h.kernel,
        request(
            Verb::Source,
            &ikigai_knowledge::passage_iri(&alias, 12, 22),
            &[],
        ),
        &caller(&h, &[]),
    )
    .unwrap();
    assert_eq!(text(&second), "Alpha two.");
}

// ----------------------------------------------------------------------------- ingest

#[test]
fn ingest_lifts_each_included_document_and_a_second_ingest_does_nothing() {
    let h = host("ingest-twice");
    let cap = caller(&h, &[]);
    let first = ingest(&h, &cap).unwrap();
    assert_eq!(
        first,
        "ingest notes: 3 documents into urn:knowledge:graph:source:notes, mode Mirror\n\
         added 3, replaced 0, removed 0, unchanged 0\n\
         statements inserted 13, deleted 0\n\
         left out 0: 0 whose name holds a comma, 0 that could not be lifted\n\
         left out 0 statements among the documents lifted in this run: each, as the record writes it, is longer than the 524288 bytes this crate puts in one update\n",
        "{first}"
    );
    let graph = stored(&h, &source_graph("notes"));
    assert!(described(&graph, "Alpha two."), "{graph:?}");
    assert!(described(&graph, "Gamma."), "sub/c.txt is under the base");
    assert!(
        !graph.iter().any(|l| l.contains("skip.md")),
        "include takes *.txt only"
    );
    let lifts = h.lifts.load(Ordering::SeqCst);
    let second = ingest(&h, &cap).unwrap();
    assert_eq!(
        second,
        "ingest notes: 3 documents into urn:knowledge:graph:source:notes, mode Mirror\n\
         added 0, replaced 0, removed 0, unchanged 3\n\
         statements inserted 0, deleted 0\n\
         left out 0: 0 whose name holds a comma, 0 that could not be lifted\n\
         left out 0 statements among the documents lifted in this run: each, as the record writes it, is longer than the 524288 bytes this crate puts in one update\n"
    );
    assert_eq!(stored(&h, &source_graph("notes")), graph, "nothing changed");
    // Nothing changed, so every lift was served from the cache.
    assert_eq!(h.lifts.load(Ordering::SeqCst), lifts);
    // Ingest never writes a file.
    assert_eq!(
        std::fs::read_to_string(h.scratch.knowledge().join("notes/a.txt")).unwrap(),
        "Alpha one.\n\nAlpha two.\n"
    );
}

#[test]
fn a_changed_document_has_exactly_its_own_triples_replaced() {
    let h = host("ingest-changed");
    let cap = caller(&h, &[]);
    ingest(&h, &cap).unwrap();
    let before = stored(&h, &source_graph("notes"));
    edit(&h, "notes/b.txt", "Beta rewritten.\n");
    let answer = ingest(&h, &cap).unwrap();
    assert!(
        answer.contains("added 0, replaced 1, removed 0, unchanged 2")
            // b's one block keeps its start: its line and its end are what changed.
            && answer.contains("statements inserted 2, deleted 2"),
        "{answer}"
    );
    let after = stored(&h, &source_graph("notes"));
    assert!(!described(&after, "Beta one."), "{after:?}");
    assert!(described(&after, "Beta rewritten."));
    // Every statement not about b is exactly as it was.
    let b = document_iri("notes", "b.txt");
    let others = |lines: &[String]| -> Vec<String> {
        lines.iter().filter(|l| !l.contains(&b)).cloned().collect()
    };
    assert_eq!(others(&after), others(&before));
}

#[test]
fn a_removed_document_has_its_triples_removed_and_a_shared_statement_stays() {
    let h = host("ingest-removed");
    let cap = caller(&h, &[]);
    ingest(&h, &cap).unwrap();
    std::fs::remove_file(h.scratch.knowledge().join("notes/sub/c.txt")).unwrap();
    h.kernel
        .cut(format!("{}notes/sub/c.txt", ikigai_knowledge::FILE_PREFIX).as_str());
    let answer = ingest(&h, &cap).unwrap();
    assert!(
        answer.contains("2 documents")
            && answer.contains("added 0, replaced 0, removed 1, unchanged 2")
            && answer.contains("statements inserted 0, deleted 3"),
        "{answer}"
    );
    let after = stored(&h, &source_graph("notes"));
    assert!(!described(&after, "Gamma."), "{after:?}");
    // a and b still state the shared statement, so removing c leaves it.
    assert!(after
        .iter()
        .any(|l| l == "<urn:test:corpus> <urn:test:has> \"shared\" ."));
    // The record holds the mode, and no longer names c.
    let record = stored(&h, &record_graph("notes"));
    assert!(record.contains(
        &"<urn:knowledge:source:name:notes> <https://ikigai-rs.dev/ns/knowledge#mode> \
          <https://ikigai-rs.dev/ns/knowledge#Mirror> ."
            .to_string()
    ));
    let record = stored(&h, &record_graph("notes"));
    assert!(!record
        .iter()
        .any(|l| l.contains(&document_iri("notes", "sub/c.txt"))));
}

#[test]
fn ingest_without_a_store_grant_is_refused_before_anything_is_read() {
    let h = host("ingest-no-store-grant");
    let graph = format!("{STORE_GRAPH_WRITE_PREFIX}{}", source_graph("notes"));
    let err = ingest(&h, &caller(&h, &[&graph])).unwrap_err();
    match err {
        Error::Denied(why) => assert!(why.to_string().contains(&graph), "{why}"),
        other => panic!("{other:?}"),
    }
    assert_eq!(h.lifts.load(Ordering::SeqCst), 0);
}

// --------------------------------------------------------- a declaration with no lift

#[test]
fn a_declaration_with_no_lift_is_unchanged_and_lifts_only_rdf() {
    let scratch = Scratch::new("lift-none");
    scratch.declare(
        "docs",
        "<> <https://ikigai-rs.dev/ns/knowledge#documentBase> <urn:knowledge:file:path:docs/> .\n",
    );
    write(&scratch, "docs/a.md", "# Alpha\n\nOne.\n\nTwo.\n");
    write(&scratch, "docs/g.ttl", "<urn:x:a> <urn:x:p> \"o\" .\n");
    write(
        &scratch,
        "chunking/prose.ttl",
        "<> <https://ikigai-rs.dev/ns/knowledge#maxCharacters> 7 .\n",
    );
    let kernel = kernel(&scratch);
    let cap = Capability::scoped([
        source_scope("docs"),
        ikigai_knowledge::chunking_scope("prose"),
        format!("urn:cap:fs:read:{}", scratch.knowledge().display()),
    ]);
    let a = document_iri("docs", "a.md");
    let err = issue(&kernel, request(Verb::Source, &lift_iri(&a), &[]), &cap).unwrap_err();
    match err {
        Error::NotFound(why) => {
            assert!(why.contains("the source `docs` declares no lift"), "{why}")
        }
        other => panic!("{other:?}"),
    }
    // A document that is already RDF is its own lift.
    let g = document_iri("docs", "g.ttl");
    let lifted = issue(
        &kernel,
        request(
            Verb::Source,
            &lift_iri(&g),
            &[("as", "application/n-triples")],
        ),
        &cap,
    )
    .unwrap();
    assert_eq!(text(&lifted), "<urn:x:a> <urn:x:p> \"o\" .\n");
    // Its passages are the paragraph rule's, exactly as before.
    let list = issue(
        &kernel,
        request(
            Verb::Source,
            &format!("{CHUNK_PREFIX}{a}:chunking:prose"),
            &[],
        ),
        &cap,
    )
    .unwrap();
    let expected: String = ikigai_knowledge::chunk("# Alpha\n\nOne.\n\nTwo.\n", 7)
        .into_iter()
        .map(|(s, e)| format!("{}\n", ikigai_knowledge::passage_iri(&a, s, e)))
        .collect();
    assert_eq!(text(&list), expected);
}

// ------------------------------------------------------- upgrade from older versions

/// A declaration as each released version's README wrote it carries none of the new terms
/// and reads exactly as before: the same text face, and no lift.
#[test]
fn a_declaration_from_each_released_version_reads_as_before() {
    let fixtures = [
        ("0.1.0", include_str!("fixtures/upgrade/0.1.0.ttl")),
        ("0.1.1", include_str!("fixtures/upgrade/0.1.1.ttl")),
        ("0.1.2", include_str!("fixtures/upgrade/0.1.2.ttl")),
        (
            "0.1.2 documents",
            include_str!("fixtures/upgrade/documents.ttl"),
        ),
    ];
    let expected = [
        "source v: 2 statements\n<urn:knowledge:source:name:v>\n  \
         <http://purl.org/dc/terms/title> \"The work ledger\"\n  \
         <http://purl.org/dc/terms/source> <urn:iki:ledger:item>\n",
        "source v: 2 statements\n<urn:knowledge:source:name:v>\n  \
         <http://purl.org/dc/terms/title> \"The work ledger\"\n  \
         <http://purl.org/dc/terms/hasPart> <urn:iki:ledger:graph:default>\n",
        "source v: 2 statements\n<urn:knowledge:source:name:v>\n  \
         <http://purl.org/dc/terms/title> \"The work ledger\"\n  \
         <http://purl.org/dc/terms/hasPart> <urn:iki:ledger:graph:default>\n",
        "source v: 2 statements\n<urn:knowledge:source:name:v>\n  \
         <http://purl.org/dc/terms/title> \"Our docs\"\n  \
         <https://ikigai-rs.dev/ns/knowledge#documentBase> <urn:knowledge:file:path:docs/>\n",
    ];
    for ((version, turtle), expected) in fixtures.iter().zip(expected) {
        let scratch = Scratch::new("upgrade");
        scratch.declare("v", turtle);
        write(&scratch, "docs/a.md", "# Alpha\n");
        let kernel = kernel(&scratch);
        let cap = reader(&scratch, "v");
        let face = issue(&kernel, source("v", None), &cap).unwrap();
        assert_eq!(text(&face), expected, "{version}");
        // No lift: a document of it is not RDF, so it has none, and the sentence says so.
        let err = issue(
            &kernel,
            request(Verb::Source, &lift_iri(&document_iri("v", "a.md")), &[]),
            &cap,
        )
        .unwrap_err();
        let message = err.to_string();
        assert!(
            message.contains("declares no lift") || message.contains("holds no documents"),
            "{version}: {message}"
        );
    }
}

// ----------------------------------------------------- only Sink runs ingest (review 1)

#[test]
fn every_verb_but_sink_on_the_source_graph_is_refused_and_writes_nothing() {
    let h = host("ingest-verbs");
    let cap = caller(&h, &[]);
    for verb in [Verb::Source, Verb::Exists, Verb::Delete] {
        let err = issue(
            &h.kernel,
            Request::new(verb, Iri::parse(source_graph("notes")).expect("an IRI")),
            &cap,
        )
        .unwrap_err();
        assert!(
            matches!(err, Error::Unsupported { verb: Some(v), .. } if v == verb),
            "{verb:?}: {err:?}"
        );
        assert!(
            stored(&h, &source_graph("notes")).is_empty(),
            "{verb:?} wrote"
        );
        assert!(
            stored(&h, &record_graph("notes")).is_empty(),
            "{verb:?} wrote"
        );
    }
    assert_eq!(h.lifts.load(Ordering::SeqCst), 0, "nothing was lifted");
}

#[test]
fn a_sink_with_content_is_refused_and_writes_nothing() {
    let h = host("ingest-content");
    let request = Request::new(
        Verb::Sink,
        Iri::parse(source_graph("notes")).expect("an IRI"),
    )
    .with_arg(
        "content",
        ikigai_core::ArgRef::Inline(b"<urn:x:a> <urn:x:p> <urn:x:o> .".to_vec()),
    );
    let err = issue(&h.kernel, request, &caller(&h, &[])).unwrap_err();
    assert!(
        matches!(&err, Error::InvalidArgument { name, .. } if name == "content"),
        "{err:?}"
    );
    assert!(stored(&h, &source_graph("notes")).is_empty());
}

// ------------------------------------- a name with a comma reads nothing else (review 1)

/// A document base that serves names as spelled: its listing names `a.txt` and
/// `a.txt,urn:test:secret.txt`.
struct CommaBase;

#[async_trait]
impl Endpoint for CommaBase {
    async fn invoke(&self, inv: &Invocation<'_>) -> ikigai_core::Result<Representation> {
        let target = inv.request.target.as_str();
        if target == "urn:test:base" {
            return Ok(Representation::new(
                ReprType::new("text/uri-list"),
                b"a.txt\na.txt,urn:test:secret.txt\n".to_vec(),
            ));
        }
        if inv.request.args.contains_key("as") {
            return Err(Error::Endpoint("a file has no listing".to_string()));
        }
        Ok(Representation::new(
            ReprType::new("text/plain"),
            format!("{target}\n").into_bytes(),
        ))
    }

    fn describe(&self) -> Description {
        Description::new("comma-base").verb(Verb::Source)
    }
}

/// The second resource a comma would name: it counts its reads.
struct Secret(Arc<AtomicUsize>);

#[async_trait]
impl Endpoint for Secret {
    async fn invoke(&self, _inv: &Invocation<'_>) -> ikigai_core::Result<Representation> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Representation::new(
            ReprType::new("text/turtle"),
            b"<urn:test:secret> <urn:test:is> \"secret\" .\n".to_vec(),
        ))
    }

    fn describe(&self) -> Description {
        Description::new("secret").verb(Verb::Source)
    }
}

#[test]
fn a_document_name_with_a_comma_is_left_out_and_reads_no_second_resource() {
    let scratch = Scratch::new("ingest-comma");
    scratch.declare(
        "notes",
        "@prefix knowledge: <https://ikigai-rs.dev/ns/knowledge#> .
<> knowledge:documentBase <urn:test:base/> ;
   knowledge:lift <urn:test:lift> ;
   knowledge:mapping <urn:test:mapping> .
",
    );
    let secret = Arc::new(AtomicUsize::new(0));
    let stubs = EndpointSpace::new()
        .bind(
            UriTemplate::parse("urn:test:lift").unwrap(),
            StubLift(Arc::new(AtomicUsize::new(0)), true, ""),
        )
        .bind(
            UriTemplate::parse("urn:test:mapping").unwrap(),
            StubMapping(
                Arc::new(std::sync::Mutex::new(MAPPING.to_string())),
                true,
                Arc::default(),
            ),
        )
        .bind(UriTemplate::parse("urn:test:base").unwrap(), CommaBase)
        .bind(
            UriTemplate::parse("urn:test:base/{name}").unwrap(),
            CommaBase,
        )
        .bind(
            UriTemplate::parse("urn:test:secret.txt").unwrap(),
            Secret(secret.clone()),
        );
    let store = ikigai_store::DurableStore::in_memory().expect("a store");
    let spaces: Vec<Arc<dyn Space>> = vec![
        Arc::new(ikigai_knowledge::space()),
        Arc::new(mount(&scratch)),
        Arc::new(ikigai_store::space(store)),
        Arc::new(ikigai_sparql::space()),
        Arc::new(stubs),
    ];
    let kernel = Kernel::new(Arc::new(Fallback::new(spaces)));
    let answer = issue(
        &kernel,
        Request::new(
            Verb::Sink,
            Iri::parse(source_graph("notes")).expect("an IRI"),
        ),
        &Capability::root(),
    )
    .map(|r| text(&r))
    .expect("ingest");
    assert!(answer.contains("1 document into"), "{answer}");
    assert!(answer.contains("left out 1"), "{answer}");
    assert_eq!(
        secret.load(Ordering::SeqCst),
        0,
        "the second resource was read"
    );
    // And the lift of such a name is refused, typed, before anything is read.
    let err = issue(
        &kernel,
        request(
            Verb::Source,
            &lift_iri(&document_iri("notes", "a.txt,urn:test:secret.txt")),
            &[],
        ),
        &Capability::root(),
    )
    .unwrap_err();
    assert!(matches!(err, Error::InvalidArgument { .. }), "{err:?}");
    assert_eq!(secret.load(Ordering::SeqCst), 0);
    // Review 5, run 2: the chunk list lifts the document too, and is refused the same way.
    // Without the comma guard in the lift itself, the mapping's CONSTRUCT would name the
    // structure's graph and `urn:test:secret.txt`, and read the second resource.
    write(
        &scratch,
        "chunking/prose.ttl",
        "<> <https://ikigai-rs.dev/ns/knowledge#maxCharacters> 1000 .\n",
    );
    let err = issue(
        &kernel,
        request(
            Verb::Source,
            &format!(
                "{CHUNK_PREFIX}{}:chunking:prose",
                document_iri("notes", "a.txt,urn:test:secret.txt")
            ),
            &[],
        ),
        &Capability::root(),
    )
    .unwrap_err();
    assert!(matches!(err, Error::InvalidArgument { .. }), "{err:?}");
    assert_eq!(
        secret.load(Ordering::SeqCst),
        0,
        "the chunk list read the second resource"
    );
}

/// Review 5, run 2: ingest declares no argument, so a Sink sent one is refused in words and
/// nothing is lifted or written.
#[test]
fn a_sink_with_an_undeclared_argument_is_refused_and_writes_nothing() {
    let h = host("ingest-undeclared");
    let request = Request::new(
        Verb::Sink,
        Iri::parse(source_graph("notes")).expect("an IRI"),
    )
    .with_arg("in", ikigai_core::ArgRef::Inline(b"x".to_vec()));
    let err = issue(&h.kernel, request, &caller(&h, &[])).unwrap_err();
    assert!(
        matches!(&err, Error::InvalidArgument { name, detail }
            if name == "in" && detail.contains("ingest takes no argument")),
        "{err:?}"
    );
    assert_eq!(h.lifts.load(Ordering::SeqCst), 0, "nothing was lifted");
    assert!(stored(&h, &source_graph("notes")).is_empty());
    assert!(stored(&h, &record_graph("notes")).is_empty());
}

/// Review 6, run A: a request built as the HTTP door builds it (empty inline `content`,
/// `received`, `client`, `principal`, `content-type`) runs ingest; a body with bytes is refused.
#[test]
fn a_sink_as_the_http_door_builds_it_runs_ingest() {
    let h = host("ingest-door");
    let door = |content: &[u8]| {
        Request::new(
            Verb::Sink,
            Iri::parse(source_graph("notes")).expect("an IRI"),
        )
        .with_arg("content", ikigai_core::ArgRef::Inline(content.to_vec()))
        .with_arg(
            "received",
            ikigai_core::ArgRef::Inline(b"2026-12-07T00:00:00Z".to_vec()),
        )
        .with_arg(
            "client",
            ikigai_core::ArgRef::Inline(b"urn:test:client".to_vec()),
        )
        .with_arg(
            "principal",
            ikigai_core::ArgRef::Inline(b"urn:test:person".to_vec()),
        )
        .with_arg(
            "content-type",
            ikigai_core::ArgRef::Inline(b"text/plain".to_vec()),
        )
        .with_arg("as", ikigai_core::ArgRef::Inline(b"text/plain".to_vec()))
    };
    issue(&h.kernel, door(b""), &caller(&h, &[])).expect("the door's own names are tolerated");
    let err = issue(&h.kernel, door(b"x"), &caller(&h, &[])).unwrap_err();
    assert!(
        matches!(&err, Error::InvalidArgument { name, .. } if name == "content"),
        "{err:?}"
    );
}

/// Review 6, run 3, item 1: only changed documents are lifted. The lift is not cacheable, so
/// every call it gets is counted.
#[test]
fn an_ingest_lifts_only_the_documents_whose_revision_changed() {
    let h = host_uncached("ingest-skip");
    let cap = caller(&h, &[]);
    ingest(&h, &cap).expect("the first ingest");
    let first = h.lifts.load(Ordering::SeqCst);
    assert_eq!(first, 3, "each of the three documents was lifted");
    let again = ingest(&h, &cap).expect("a no-change ingest");
    assert!(again.contains("unchanged 3"), "{again}");
    assert_eq!(
        h.lifts.load(Ordering::SeqCst),
        first,
        "a no-change ingest lifts nothing"
    );
    write(&h.scratch, "notes/b.txt", "Beta changed.\n");
    h.kernel.cut("urn:knowledge:file:path:notes/b.txt");
    h.kernel.cut("urn:knowledge:file:path:notes");
    let changed = ingest(&h, &cap).expect("a changed document");
    assert!(
        changed.contains("replaced 1") && changed.contains("unchanged 2"),
        "{changed}"
    );
    assert_eq!(
        h.lifts.load(Ordering::SeqCst),
        first + 1,
        "only the changed document was lifted"
    );
}

/// Review 6, run 3, item 6: a changed mapping, and a changed declaration, lift every document
/// again, though no document changed.
#[test]
fn a_changed_mapping_and_a_changed_declaration_lift_every_document_again() {
    let h = host_uncached("ingest-refingerprint");
    let cap = caller(&h, &[]);
    ingest(&h, &cap).expect("the first ingest");
    let first = h.lifts.load(Ordering::SeqCst);
    // The mapping's text changes: its statements are the same, the lift is not skipped.
    h.mapping
        .lock()
        .unwrap()
        .push_str("\n# a changed mapping\n");
    h.kernel.cut("urn:test:mapping");
    let again = ingest(&h, &cap).expect("after the mapping changed");
    assert!(again.contains("unchanged 3"), "{again}");
    assert_eq!(
        h.lifts.load(Ordering::SeqCst),
        first + 3,
        "every document was lifted again"
    );
    // Settled under the new mapping: nothing is lifted again.
    ingest(&h, &cap).expect("a no-change ingest");
    assert_eq!(h.lifts.load(Ordering::SeqCst), first + 3, "three");
    // The declaration names another mapping.
    h.scratch.declare(
        "notes",
        &DECLARATION.replace("urn:test:mapping>", "urn:test:mapping2>"),
    );
    h.kernel.cut("urn:knowledge:file:path:source/notes.ttl");
    let third = ingest(&h, &cap).expect("after the declaration changed");
    assert!(third.contains("unchanged 3"), "{third}");
    assert_eq!(
        h.lifts.load(Ordering::SeqCst),
        first + 6,
        "every document was lifted again"
    );
}

/// Review 6, run 3, item 2: ordinary file names (a space, a parenthesis, an ampersand, a percent
/// sign, an accented letter) are documents: each is ingested, `include` matches the name as it is
/// written, and a name `include` does not take is not a failure.
#[test]
fn documents_with_ordinary_file_names_are_ingested() {
    let h = host("ingest-names");
    let names = [
        "my notes.txt",
        "r\u{e9}sum\u{e9}.txt",
        "a(b).txt",
        "a&b.txt",
        "100%.txt",
    ];
    for (n, name) in names.iter().enumerate() {
        write(
            &h.scratch,
            &format!("notes/{name}"),
            &format!("Name {n}.\n"),
        );
    }
    write(&h.scratch, "notes/my notes.md", "Not included.\n");
    write(&h.scratch, "notes/sub dir/d e.txt", "Nested.\n");
    let cap = caller(&h, &[]);
    let first = ingest(&h, &cap).expect("names like these do not fail the ingest");
    // The three of the fixture, the five above, and the nested one.
    assert!(first.contains("added 9"), "{first}");
    let again = ingest(&h, &cap).expect("a second ingest");
    assert!(
        again.contains("unchanged 9") && again.contains("inserted 0, deleted 0"),
        "{again}"
    );
    // The document is read back by its IRI, the name as the file module spells it.
    let alias = document_iri("notes", "my%20notes.txt");
    let got = issue(
        &h.kernel,
        request(
            Verb::Source,
            &lift_iri(&alias),
            &[("as", "application/n-triples")],
        ),
        &caller(&h, &[]),
    )
    .expect("the lift of a document whose name holds a space");
    assert!(text(&got).contains("Name 0"), "{}", text(&got));
}

// ------------------------------------------- deep RDF is refused, never parsed (reviews 1, 2)

/// `n` levels of `<<( <urn:x:s> <urn:x:p> … )>>`, the object of one statement.
fn nested(n: usize) -> String {
    format!(
        "{}<urn:x:o>{}",
        "<<( <urn:x:s> <urn:x:p> ".repeat(n),
        " )>>".repeat(n)
    )
}

/// Each document a 20,000-deep triple term that a scan reading the text wrong would miss.
/// The three escapes aborted the process (a stack overflow) at 6cfadd3, where the private scan
/// did not read a `\` outside a string as a prefixed name's escape; the `after-` ones put the
/// depth AFTER each construct the scan must skip, each holding the byte that would hide the
/// rest of the line (`'`, `"`, `#`) if it were read as code.
fn deep_documents() -> Vec<(&'static str, String)> {
    let n = 20_000;
    let deep = nested(n);
    let prefix = "@prefix ex: <urn:x:> .\n";
    vec![
        ("plain.ttl", format!("<urn:x:a> <urn:x:p> {deep} .\n")),
        (
            "escaped-hash.ttl",
            format!("{prefix}ex:a\\#b <urn:x:p> {deep} .\n"),
        ),
        (
            "escaped-quote.ttl",
            format!("{prefix}ex:a\\'b <urn:x:p> {deep} .\n"),
        ),
        (
            "escaped-paren.ttl",
            format!(
                "{prefix}<urn:x:a> <urn:x:p> {}<urn:x:o>{} .\n",
                "<<( ex:x\\)\\) <urn:x:p> ".repeat(n),
                " )>>".repeat(n)
            ),
        ),
        (
            "after-comment.ttl",
            format!("# don't \"\n<urn:x:a> <urn:x:p> {deep} .\n"),
        ),
        (
            "after-string.ttl",
            format!("<urn:x:a> <urn:x:q> \"a # ' b\" ; <urn:x:p> {deep} .\n"),
        ),
        (
            "after-single.ttl",
            format!("<urn:x:a> <urn:x:q> 'a \" # b' ; <urn:x:p> {deep} .\n"),
        ),
        (
            "after-long.ttl",
            format!("<urn:x:a> <urn:x:q> '''it's \"q\" # ''' ; <urn:x:p> {deep} .\n"),
        ),
        (
            "after-long-double.ttl",
            format!("<urn:x:a> <urn:x:q> \"\"\"it's \"q\" # \"\"\" ; <urn:x:p> {deep} .\n"),
        ),
        ("after-iri.ttl", format!("<urn:x:a#'> <urn:x:p> {deep} .\n")),
        (
            "after-escape-in-string.ttl",
            format!("<urn:x:a> <urn:x:q> \"a \\\" ' # b\" ; <urn:x:p> {deep} .\n"),
        ),
    ]
}

/// The deep cases run in a child process on a 2 MiB thread, so an overflow fails the
/// parent's assertion instead of aborting the suite.
#[test]
fn deeply_nested_rdf_is_refused_before_any_parse_on_a_small_stack() {
    if std::env::var_os("IKIGAI_KNOWLEDGE_DEEP_CHILD").is_some() {
        let child = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(deep_case)
            .unwrap();
        child.join().unwrap();
        return;
    }
    let out = std::process::Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "deeply_nested_rdf_is_refused_before_any_parse_on_a_small_stack",
            "--nocapture",
            "--test-threads=1",
        ])
        .env("IKIGAI_KNOWLEDGE_DEEP_CHILD", "1")
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let mut names: Vec<&str> = deep_documents().iter().map(|(n, _)| *n).collect();
    names.push("the declaration");
    for name in names {
        assert!(
            out.status.success() && stdout.contains(&format!("deep refused: {name}\n")),
            "the child failed at {name} ({:?}): {stdout}\n{}",
            out.status,
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

fn deep_case() {
    let scratch = Scratch::new("lift-deep");
    scratch.declare(
        "docs",
        "<> <https://ikigai-rs.dev/ns/knowledge#documentBase> <urn:knowledge:file:path:docs/> .\n",
    );
    // A declaration nested as deep: the source's own Turtle goes through the same scan.
    scratch.declare(
        "deepdecl",
        &format!(
            "<> <https://ikigai-rs.dev/ns/knowledge#documentBase> <urn:knowledge:file:path:docs/> .\n\
             <urn:x:a> <urn:x:p> {} .\n",
            nested(20_000)
        ),
    );
    let documents = deep_documents();
    for (name, text) in &documents {
        write(&scratch, &format!("docs/{name}"), text);
    }
    let kernel = kernel(&scratch);
    let cap = Capability::scoped([
        source_scope("docs"),
        source_scope("deepdecl"),
        format!("urn:cap:fs:read:{}", scratch.knowledge().display()),
    ]);
    for (name, _) in &documents {
        let d = document_iri("docs", name);
        let err = issue(&kernel, request(Verb::Source, &lift_iri(&d), &[]), &cap).unwrap_err();
        let message = err.to_string();
        assert!(
            message.contains("nests its RDF triple terms more than 64 deep"),
            "{name}: {message}"
        );
        println!("deep refused: {name}");
    }
    let d = document_iri("deepdecl", "plain.ttl");
    let err = issue(&kernel, request(Verb::Source, &lift_iri(&d), &[]), &cap).unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("knowledge/source/deepdecl.ttl nests its RDF triple terms"),
        "the declaration: {message}"
    );
    println!("deep refused: the declaration");
    // The declaration's own name reaches `Declaration::parse` with no `read_turtle` before it.
    let err = issue(
        &kernel,
        request(
            Verb::Source,
            &format!("{}deepdecl", ikigai_knowledge::SOURCE_PREFIX),
            &[],
        ),
        &cap,
    )
    .unwrap_err();
    let message = err.to_string();
    assert!(
        message.contains("knowledge/source/deepdecl.ttl nests its RDF triple terms"),
        "the declaration's own name: {message}"
    );
    println!("deep refused: the declaration's own name");
}

#[test]
fn the_depth_scan_skips_strings_iris_and_comments_and_refuses_one_past_the_bound() {
    let scratch = Scratch::new("lift-shallow");
    scratch.declare(
        "docs",
        "<> <https://ikigai-rs.dev/ns/knowledge#documentBase> <urn:knowledge:file:path:docs/> .\n",
    );
    // `<<` in a comment, an IRI and strings counts for nothing.
    let opens = "<<( ".repeat(100);
    let shallow =
        format!("# {opens}\n<urn:a> <urn:p> \"{opens}\" , '''{opens}''' , [ <urn:q> ( 1 2 ) ] .\n");
    write(&scratch, "docs/s.ttl", &shallow);
    let kernel = kernel(&scratch);
    let cap = Capability::scoped([
        source_scope("docs"),
        format!("urn:cap:fs:read:{}", scratch.knowledge().display()),
    ]);
    let d = document_iri("docs", "s.ttl");
    issue(&kernel, request(Verb::Source, &lift_iri(&d), &[]), &cap)
        .expect("a shallow document parses");
    // The bound counts each `<<` once: 64 triple terms are read, 65 refused. Blank-node
    // lists and collections are not counted (oxttl parses them with an explicit stack).
    let bound = ikigai_knowledge::RDF_DEPTH;
    assert_eq!(bound, 64);
    let lists = format!(
        "<urn:x:a> <urn:x:p> {}<urn:x:o>{} .\n",
        "( [ <urn:x:q> ".repeat(100),
        " ] )".repeat(100)
    );
    for (name, text, refused) in [
        (
            "at.ttl",
            format!("<urn:x:a> <urn:x:p> {} .\n", nested(bound)),
            false,
        ),
        (
            "over.ttl",
            format!("<urn:x:a> <urn:x:p> {} .\n", nested(bound + 1)),
            true,
        ),
        ("lists.ttl", lists, false),
    ] {
        write(&scratch, &format!("docs/{name}"), &text);
        let d = document_iri("docs", name);
        let answer = issue(&kernel, request(Verb::Source, &lift_iri(&d), &[]), &cap);
        match (answer, refused) {
            (Err(e), true) => assert!(e.to_string().contains("nests its RDF triple terms"), "{e}"),
            (Ok(_), false) => {}
            (answer, _) => panic!("{name}: {answer:?}"),
        }
    }
}

#[test]
fn rdf_just_over_the_byte_bound_is_refused_in_words() {
    let scratch = Scratch::new("lift-bytes");
    scratch.declare(
        "docs",
        "<> <https://ikigai-rs.dev/ns/knowledge#documentBase> <urn:knowledge:file:path:docs/> .\n",
    );
    let bound = ikigai_knowledge::RDF_BYTES;
    // One statement whose literal fills the file to exactly the bound, and one byte more.
    let head = "<urn:x:a> <urn:x:p> \"";
    let tail = "\" .\n";
    let fill = |size: usize| format!("{head}{}{tail}", "x".repeat(size - head.len() - tail.len()));
    write(&scratch, "docs/at.ttl", &fill(bound));
    write(&scratch, "docs/over.ttl", &fill(bound + 1));
    let kernel = kernel(&scratch);
    let cap = Capability::scoped([
        source_scope("docs"),
        format!("urn:cap:fs:read:{}", scratch.knowledge().display()),
    ]);
    let lifted = |name: &str| {
        let d = document_iri("docs", name);
        issue(&kernel, request(Verb::Source, &lift_iri(&d), &[]), &cap)
    };
    let at = lifted("at.ttl");
    assert!(at.is_ok(), "{:?}", at.map(|_| ()));
    let err = lifted("over.ttl").unwrap_err().to_string();
    assert!(
        err.contains(&format!(
            "{} bytes of RDF, more than the {bound}",
            bound + 1
        )),
        "{err}"
    );
}

// ------------------------------------------------------------- review 7, run B

fn record_has(h: &Host, predicate: &str) -> usize {
    stored(h, &record_graph("notes"))
        .iter()
        .filter(|l| l.contains(predicate))
        .count()
}

/// Run B, item 1 (pin): after a changed mapping the record holds ONE fingerprint, not the old
/// beside the new.
#[test]
fn a_changed_mapping_leaves_one_fingerprint_in_the_record() {
    let h = host_uncached("ingest-one-fingerprint");
    let cap = caller(&h, &[]);
    ingest(&h, &cap).unwrap();
    assert_eq!(record_has(&h, "#liftedUnder"), 1);
    h.mapping.lock().unwrap().push_str("\n# changed\n");
    h.kernel.cut("urn:test:mapping");
    ingest(&h, &cap).unwrap();
    assert_eq!(
        record_has(&h, "#liftedUnder"),
        1,
        "the old fingerprint stayed"
    );
}

/// Run B, item 1 (pin): the lift's IRI is in the fingerprint, so a declaration that names
/// another lift lifts every document again.
#[test]
fn a_declaration_naming_another_lift_lifts_every_document_again() {
    let h = host_uncached("ingest-other-lift");
    let cap = caller(&h, &[]);
    ingest(&h, &cap).unwrap();
    let first = h.lifts.load(Ordering::SeqCst);
    h.scratch.declare(
        "notes",
        &DECLARATION.replace("urn:test:lift>", "urn:test:lift2>"),
    );
    h.kernel.cut("urn:knowledge:file:path:source/notes.ttl");
    ingest(&h, &cap).unwrap();
    assert_eq!(h.lifts.load(Ordering::SeqCst), first + 3);
}

/// Run B, item 1: three documents, the mapping changes, the ingest is stopped at each of its
/// updates in turn, the mapping is kept or put back, and one clean run leaves the graph what
/// a clean ingest under that mapping states, and a run after it changes nothing.
#[test]
fn a_stop_at_any_update_over_a_changed_mapping_is_repaired_whether_it_is_kept_or_reverted() {
    const OTHER: &str = "PREFIX oa: <http://www.w3.org/ns/oa#>
CONSTRUCT { ?b <urn:test:other> ?line . } WHERE { ?b <urn:test:line> ?line . }";
    let change = |h: &Host| {
        *h.mapping.lock().unwrap() = OTHER.to_string();
        h.kernel.cut("urn:test:mapping");
    };
    let revert = |h: &Host| {
        *h.mapping.lock().unwrap() = MAPPING.to_string();
        h.kernel.cut("urn:test:mapping");
    };
    let clean = |keep: bool| {
        let h = host_uncached("ingest-mapping-clean");
        let cap = caller(&h, &[]);
        ingest(&h, &cap).unwrap();
        change(&h);
        if !keep {
            revert(&h);
        }
        ingest(&h, &cap).unwrap();
        stored(&h, &source_graph("notes"))
    };
    let (kept, reverted) = (clean(true), clean(false));
    assert_ne!(kept, reverted);
    let total = {
        let h = host_uncached("ingest-mapping-count");
        let cap = caller(&h, &[]);
        ingest(&h, &cap).unwrap();
        change(&h);
        let before = h.calls.load(Ordering::SeqCst);
        ingest(&h, &cap).unwrap();
        h.calls.load(Ordering::SeqCst) - before
    };
    assert!(total >= 6, "{total}");
    let mut short = Vec::new();
    for stop in 1..=total {
        for keep in [true, false] {
            let h = host_uncached("ingest-mapping-stop");
            let cap = caller(&h, &[]);
            ingest(&h, &cap).unwrap();
            change(&h);
            h.fail_at
                .store(h.calls.load(Ordering::SeqCst) + stop, Ordering::SeqCst);
            let err = ingest(&h, &cap).unwrap_err();
            assert!(err.to_string().contains("stopped by the test"), "{err}");
            h.fail_at.store(0, Ordering::SeqCst);
            if !keep {
                revert(&h);
            }
            ingest(&h, &cap).unwrap();
            let want = if keep { &kept } else { &reverted };
            if &stored(&h, &source_graph("notes")) != want {
                short.push(format!("stop {stop} of {total}, kept {keep}"));
            }
            let again = ingest(&h, &cap).unwrap();
            assert!(
                again.contains("replaced 0") && again.contains("inserted 0, deleted 0"),
                "stop {stop}, kept {keep}: {again}"
            );
        }
    }
    assert!(
        short.is_empty(),
        "stale statements after:\n{}",
        short.join("\n")
    );
}

/// Run D, item 2: a caller without the lift's grant is denied by the first ingest and by an
/// ingest that lifts; a no-change ingest lifts nothing, so it does not ask the lift at all
/// and does not need the lift's grant.
#[test]
fn a_no_change_ingest_does_not_call_the_lift() {
    let h = host_uncached("ingest-grant-always");
    let full = caller(&h, &[]);
    let without = caller(&h, &[LIFT_SCOPE]);
    assert!(
        matches!(ingest(&h, &without), Err(Error::Denied(_))),
        "first"
    );
    ingest(&h, &full).unwrap();
    let before = h.lifts.load(Ordering::SeqCst);
    assert_eq!(before, 3, "the initial ingest lifted each document");
    ingest(&h, &without).expect("a no-change ingest asks nothing of the lift");
    assert_eq!(h.lifts.load(Ordering::SeqCst), before, "no lift call");
    write(&h.scratch, "notes/b.txt", "Beta changed.\n");
    h.kernel.cut("urn:knowledge:file:path:notes/b.txt");
    h.kernel.cut("urn:knowledge:file:path:notes");
    assert!(
        matches!(ingest(&h, &without), Err(Error::Denied(_))),
        "one changed"
    );
}

/// Run D, item 1: the ways the README gives to lift every document again leave the graph what a
/// clean ingest under the new lift states: a changed mapping text, and another declared lift
/// that answers differently from the first.
/// (Removing the record graph is NOT one: it reads every document as added, deletes nothing.)
#[test]
fn the_ways_the_readme_gives_to_lift_again_leave_the_graph_right() {
    const OTHER: &str = "PREFIX oa: <http://www.w3.org/ns/oa#>
CONSTRUCT { ?b <urn:test:other> ?line . } WHERE { ?b <urn:test:line> ?line . }";
    let graph = source_graph("notes");
    let clean = {
        let h = host_with("ingest-ways-clean", OTHER);
        ingest(&h, &caller(&h, &[])).unwrap();
        stored(&h, &graph)
    };
    // A changed mapping text.
    let h = host_uncached("ingest-ways-mapping");
    let cap = caller(&h, &[]);
    ingest(&h, &cap).unwrap();
    assert_ne!(stored(&h, &graph), clean);
    *h.mapping.lock().unwrap() = OTHER.to_string();
    h.kernel.cut("urn:test:mapping");
    ingest(&h, &cap).unwrap();
    assert_eq!(stored(&h, &graph), clean, "after a changed mapping text");
    // Another declared lift, which answers differently (its lines carry a prefix), compared
    // with what a fresh ingest under that lift states.
    let lift2 = DECLARATION.replace("urn:test:lift>", "urn:test:lift2>");
    let want = {
        let h2 = host_uncached("ingest-ways-lift-clean");
        h2.scratch.declare("notes", &lift2);
        ingest(&h2, &caller(&h2, &[])).unwrap();
        stored(&h2, &graph)
    };
    let h = host_uncached("ingest-ways-lift");
    let cap = caller(&h, &[]);
    ingest(&h, &cap).unwrap();
    assert_ne!(stored(&h, &graph), want, "the two lifts answer alike");
    h.scratch.declare("notes", &lift2);
    h.kernel.cut("urn:knowledge:file:path:source/notes.ttl");
    ingest(&h, &cap).unwrap();
    assert_eq!(stored(&h, &graph), want, "after another declared lift");
}

/// Run D, item 3: three documents of three 100,000-character lines; the mapping changes; the
/// ingest is stopped at each of its last updates; the mapping is put back; one ingest leaves
/// the graph what a clean ingest under the original mapping states. With the fingerprint
/// written with the settled documents, the stop at the last record update fails this.
#[test]
fn a_stop_at_a_last_update_over_large_documents_is_repaired_when_the_mapping_is_put_back() {
    const OTHER: &str = "PREFIX oa: <http://www.w3.org/ns/oa#>
CONSTRUCT { ?b <urn:test:other> ?line . } WHERE { ?b <urn:test:line> ?line . }";
    let big = |c: char| {
        let line: String = std::iter::repeat_n(c, 100_000).collect();
        format!("{line}\n{line}x\n{line}y\n")
    };
    let prepare = |tag: &str| {
        let h = host_uncached(tag);
        write(&h.scratch, "notes/a.txt", &big('a'));
        write(&h.scratch, "notes/b.txt", &big('b'));
        write(&h.scratch, "notes/sub/c.txt", &big('c'));
        h
    };
    let want = {
        let h = prepare("ingest-big-clean");
        ingest(&h, &caller(&h, &[])).unwrap();
        stored(&h, &source_graph("notes"))
    };
    let count = {
        let h = prepare("ingest-big-count");
        let cap = caller(&h, &[]);
        ingest(&h, &cap).unwrap();
        *h.mapping.lock().unwrap() = OTHER.to_string();
        h.kernel.cut("urn:test:mapping");
        let before = h.calls.load(Ordering::SeqCst);
        ingest(&h, &cap).unwrap();
        h.calls.load(Ordering::SeqCst) - before
    };
    assert!(count >= 6, "{count}");
    for stop in (count - 2)..=count {
        let h = prepare("ingest-big-stop");
        let cap = caller(&h, &[]);
        ingest(&h, &cap).unwrap();
        *h.mapping.lock().unwrap() = OTHER.to_string();
        h.kernel.cut("urn:test:mapping");
        h.fail_at
            .store(h.calls.load(Ordering::SeqCst) + stop, Ordering::SeqCst);
        let err = ingest(&h, &cap).unwrap_err();
        assert!(err.to_string().contains("stopped by the test"), "{err}");
        h.fail_at.store(0, Ordering::SeqCst);
        *h.mapping.lock().unwrap() = MAPPING.to_string();
        h.kernel.cut("urn:test:mapping");
        ingest(&h, &cap).unwrap();
        assert_eq!(
            stored(&h, &source_graph("notes")),
            want,
            "stop {stop} of {count}"
        );
    }
}

/// Two faces of one listing, from two states: the names and the URIs differ in how many.
struct SkewedBase;

#[async_trait]
impl Endpoint for SkewedBase {
    async fn invoke(&self, inv: &Invocation<'_>) -> ikigai_core::Result<Representation> {
        let target = inv.request.target.as_str();
        if target == "urn:test:base" {
            let body: &[u8] = if inv.request.args.contains_key("as") {
                b"a.txt\n"
            } else {
                b"a.txt\nb.txt\n"
            };
            return Ok(Representation::new(
                ReprType::new("text/uri-list"),
                body.to_vec(),
            ));
        }
        if inv.request.args.contains_key("as") {
            return Err(Error::Endpoint("a file has no listing".to_string()));
        }
        Ok(Representation::new(
            ReprType::new("text/turtle"),
            b"<urn:test:s> <urn:test:p> \"o\" .\n".to_vec(),
        ))
    }

    fn describe(&self) -> Description {
        Description::new("skewed-base").verb(Verb::Source)
    }
}

/// Run B, item 3 (pin): listings of different lengths refuse the ingest in words.
#[test]
fn listings_of_different_lengths_refuse_the_ingest() {
    let scratch = Scratch::new("ingest-skewed");
    scratch.declare(
        "notes",
        "<> <https://ikigai-rs.dev/ns/knowledge#documentBase> <urn:test:base/> .\n",
    );
    let stubs = EndpointSpace::new()
        .bind(UriTemplate::parse("urn:test:base").unwrap(), SkewedBase)
        .bind(
            UriTemplate::parse("urn:test:base/{name}").unwrap(),
            SkewedBase,
        );
    let store = ikigai_store::DurableStore::in_memory().expect("a store");
    let spaces: Vec<Arc<dyn Space>> = vec![
        Arc::new(ikigai_knowledge::space()),
        Arc::new(mount(&scratch)),
        Arc::new(ikigai_store::space(store)),
        Arc::new(stubs),
    ];
    let kernel = Kernel::new(Arc::new(Fallback::new(spaces)));
    let err = issue(
        &kernel,
        Request::new(Verb::Sink, Iri::parse(source_graph("notes")).unwrap()),
        &Capability::root(),
    )
    .unwrap_err();
    assert!(
        err.to_string().contains("changed while it was read")
            && err.to_string().contains("ingest again"),
        "{err}"
    );
}

/// Both faces of a listing name one child, the URI face by a name with no last segment.
struct NoSegment;

#[async_trait]
impl Endpoint for NoSegment {
    async fn invoke(&self, inv: &Invocation<'_>) -> ikigai_core::Result<Representation> {
        let body: &[u8] = if inv.request.args.contains_key("as") {
            b"urn:test:base/\n"
        } else {
            b"a.txt\n"
        };
        Ok(Representation::new(
            ReprType::new("text/uri-list"),
            body.to_vec(),
        ))
    }

    fn describe(&self) -> Description {
        Description::new("no-segment").verb(Verb::Source)
    }
}

/// Run D, item 4: a URI with no last segment refuses the ingest in words.
#[test]
fn a_listed_uri_with_no_last_segment_refuses_the_ingest() {
    let scratch = Scratch::new("ingest-no-segment");
    scratch.declare(
        "notes",
        "<> <https://ikigai-rs.dev/ns/knowledge#documentBase> <urn:test:base/> .\n",
    );
    let stubs = EndpointSpace::new().bind(UriTemplate::parse("urn:test:base").unwrap(), NoSegment);
    let store = ikigai_store::DurableStore::in_memory().expect("a store");
    let spaces: Vec<Arc<dyn Space>> = vec![
        Arc::new(ikigai_knowledge::space()),
        Arc::new(mount(&scratch)),
        Arc::new(ikigai_store::space(store)),
        Arc::new(stubs),
    ];
    let kernel = Kernel::new(Arc::new(Fallback::new(spaces)));
    let err = issue(
        &kernel,
        Request::new(Verb::Sink, Iri::parse(source_graph("notes")).unwrap()),
        &Capability::root(),
    )
    .unwrap_err();
    assert!(err.to_string().contains("no last segment"), "{err}");
}

/// Run E, item 3: the self-description names both listing refusals, a `documentBase` that does
/// not end in `/`, and what the fifth line counts.
#[test]
fn the_ingest_self_description_names_its_listing_refusals_and_what_it_counts() {
    let target = Iri::parse("urn:knowledge:graph:source:notes").expect("an IRI");
    let request = Request::new(Verb::Sink, target);
    let Resolution::Hit(hit) = ikigai_knowledge::space().resolve(&request, &Scope::default())
    else {
        panic!("the ingest endpoint is bound");
    };
    let catalog = format!("{:?}", hit.endpoint.describe());
    for words in [
        "not ending in `/`",
        "two listings differ in length",
        "no last segment",
        "left out of the documents lifted in this run",
        "a glob that does not parse or is longer than 1024 bytes",
        "a structure or a mapped answer past 10000 statements, a lift's RDF past 8 MiB",
        "the SPARQL engine refusing to run the mapping (a mapped answer past its byte or row",
        "which refuses the whole ingest",
    ] {
        assert!(catalog.contains(words), "the catalog lacks {words}");
    }
    // What ingest leaves out is not also listed as refused.
    assert!(
        !catalog.contains("a structure or a lift past 10000 statements or with a blank"),
        "the catalog still refuses what it leaves out"
    );
}

#[test]
fn removals_require_the_declared_lift_and_mapping_without_lifting() {
    let h = host_uncached("ingest-grant-removals");
    let full = caller(&h, &[]);
    ingest(&h, &full).unwrap();
    let lifts = h.lifts.load(Ordering::SeqCst);
    let updates = h.calls.load(Ordering::SeqCst);
    let reads = h.mapping_reads.load(Ordering::SeqCst);
    std::fs::remove_file(h.scratch.knowledge().join("notes/sub/c.txt")).unwrap();
    h.kernel
        .cut(format!("{}notes/sub/c.txt", ikigai_knowledge::FILE_PREFIX).as_str());
    h.kernel.cut("urn:knowledge:file:path:notes");
    for missing in [LIFT_SCOPE, MAPPING_SCOPE] {
        let err = ingest(&h, &caller(&h, &[missing])).unwrap_err();
        let Error::Denied(why) = err else {
            panic!("{err:?}")
        };
        assert_eq!(
            why.message(),
            format!("removing documents from the source `notes` takes `{missing}`")
        );
        assert_eq!(why.scopes(), &[missing]);
        assert_eq!(h.calls.load(Ordering::SeqCst), updates);
        assert_eq!(h.mapping_reads.load(Ordering::SeqCst), reads);
    }
    let answer = ingest(&h, &full).expect("one removed: nothing to lift");
    assert!(
        answer.contains("removed 1, unchanged 2") && answer.contains("deleted 3"),
        "{answer}"
    );
    for gone in ["notes/a.txt", "notes/b.txt"] {
        std::fs::remove_file(h.scratch.knowledge().join(gone)).unwrap();
        h.kernel
            .cut(format!("{}{gone}", ikigai_knowledge::FILE_PREFIX).as_str());
    }
    h.kernel.cut("urn:knowledge:file:path:notes");
    assert!(matches!(
        ingest(&h, &caller(&h, &[LIFT_SCOPE])),
        Err(Error::Denied(_))
    ));
    let answer = ingest(&h, &full).expect("every document removed");
    assert_eq!(h.lifts.load(Ordering::SeqCst), lifts);
    assert!(
        answer.contains("removed 2") && answer.contains("deleted 10"),
        "{answer}"
    );
    assert!(stored(&h, &source_graph("notes")).is_empty());
}

/// The mapping in the README is a file. Its action is listed by template, so
/// the concrete name must still work for a caller with the file grant.
#[test]
fn removals_accept_a_mapping_served_by_a_template() {
    let h = host_uncached("ingest-removal-file-mapping");
    write(&h.scratch, "mapping/notes.rq", MAPPING);
    h.scratch.declare(
        "notes",
        &DECLARATION.replace(
            "urn:test:mapping",
            "urn:knowledge:file:path:mapping/notes.rq",
        ),
    );
    let cap = caller(&h, &[MAPPING_SCOPE]);
    ingest(&h, &cap).unwrap();
    std::fs::remove_file(h.scratch.knowledge().join("notes/b.txt")).unwrap();
    h.kernel.cut("urn:knowledge:file:path:notes/b.txt");
    h.kernel.cut("urn:knowledge:file:path:notes");
    let answer = ingest(&h, &cap).unwrap();
    assert!(answer.contains("removed 1, unchanged 2"), "{answer}");
    assert_eq!(h.lifts.load(Ordering::SeqCst), 3);
}

// ------------------------------------------------------------- review 10, Run 3

/// Run 3 item 4: a file 32 directories below the base is ingested; one 33 deep is never left
/// out in silence: the ingest is refused, in words, with nothing written.
#[test]
fn a_directory_past_the_walks_depth_refuses_the_ingest_in_words() {
    let h = host("lift-walk-depth");
    let cap = caller(&h, &[]);
    let at_32 = "d/".repeat(32);
    write(&h.scratch, &format!("notes/{at_32}deep.txt"), "Deep.\n");
    let first = ingest(&h, &cap).unwrap();
    assert!(first.contains("ingest notes: 4 documents"), "{first}");
    let graph = stored(&h, &source_graph("notes"));
    assert!(described(&graph, "Deep."), "{graph:?}");
    let at_33 = "d/".repeat(33);
    write(&h.scratch, &format!("notes/{at_33}deeper.txt"), "Deeper.\n");
    edit(&h, "notes/b.txt", "Beta changed.\n");
    let message = ingest(&h, &cap).unwrap_err().to_string();
    assert!(
        message.contains("is 33 directories below its base, more than the 32 ingest walks")
            && message.contains("nothing was written"),
        "{message}"
    );
    assert_eq!(
        stored(&h, &source_graph("notes")),
        graph,
        "nothing was written"
    );
}

/// Run 3 item 5: a glob that a backtracking matcher takes exponential time over (16 `a*` and
/// a `b`, against 32 `a`) is answered at once.
#[test]
fn a_glob_with_many_stars_matches_in_linear_time() {
    let glob = format!("{}b", "a*".repeat(16));
    let path = "a".repeat(32);
    let started = std::time::Instant::now();
    assert!(!ikigai_knowledge::glob_matches(&glob, &path));
    assert!(ikigai_knowledge::glob_matches(&glob, &format!("{path}b")));
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(1), "{took:?}");
}

/// Run 3 item 5: a glob the parser refuses is refused with the declaration, naming the term.
#[test]
fn a_declaration_with_a_glob_that_does_not_parse_is_refused_in_words() {
    let h = host("lift-bad-glob");
    h.scratch
        .declare("notes", &DECLARATION.replace("\"**/*.txt\"", "\"[a.txt\""));
    let message = ingest(&h, &caller(&h, &[])).unwrap_err().to_string();
    assert!(
        message.contains(
            "<https://ikigai-rs.dev/ns/knowledge#include> as \"[a.txt\", which is not a glob"
        ),
        "{message}"
    );
}

/// Run 3 item 6: a declaration with no `knowledge:mode` is `Read`, in the answer and the record.
#[test]
fn a_declaration_with_no_mode_is_read() {
    let h = host("lift-no-mode");
    h.scratch.declare(
        "notes",
        &DECLARATION.replace(" ;\n   knowledge:mode knowledge:Mirror .", " ."),
    );
    let answer = ingest(&h, &caller(&h, &[])).unwrap();
    assert!(
        answer.lines().next().unwrap().ends_with(", mode Read"),
        "{answer}"
    );
    let record = stored(&h, &record_graph("notes"));
    assert!(
        record.iter().any(|l| l.ends_with(
            "<https://ikigai-rs.dev/ns/knowledge#mode> <https://ikigai-rs.dev/ns/knowledge#Read> ."
        )),
        "{record:?}"
    );
}

/// Run 3 item 6: a lift with a blank node refuses the ingest, in words, with nothing written.
#[test]
fn a_lift_with_a_blank_node_refuses_the_ingest_and_writes_nothing() {
    let h = host_with(
        "lift-blank",
        "CONSTRUCT { ?b <urn:test:says> [ <urn:test:line> ?l ] } WHERE { ?b <urn:test:line> ?l }",
    );
    let message = ingest(&h, &caller(&h, &[])).unwrap_err().to_string();
    assert!(
        message.contains("has a blank node") && message.contains("nothing was written"),
        "{message}"
    );
    assert!(stored(&h, &source_graph("notes")).is_empty());
    assert!(stored(&h, &record_graph("notes")).is_empty());
}

/// Run 3 item 6: a block whose range ends past the document's last character is no passage.
#[test]
fn a_block_past_the_documents_length_is_no_passage() {
    let h = host_with(
        "lift-block-range",
        "PREFIX oa: <http://www.w3.org/ns/oa#>
         CONSTRUCT { ?b oa:start ?s ; oa:end ?e . <urn:x:far> oa:start 12 ; oa:end 23 . }
         WHERE { ?b <urn:test:line> ?l ; oa:start ?s ; oa:end ?e . }",
    );
    write(
        &h.scratch,
        "chunking/prose.ttl",
        "<> <https://ikigai-rs.dev/ns/knowledge#maxCharacters> 1000 .\n",
    );
    // a.txt is 23 characters with its last newline: 0-10 and 12-22 are its lines, and a
    // block 12-23 is in range; one 12-24 is not.
    edit(&h, "notes/a.txt", "Alpha one.\n\nAlpha two.");
    let alias = document_iri("notes", "a.txt");
    let list = |h: &Host| {
        issue(
            &h.kernel,
            request(
                Verb::Source,
                &format!("{CHUNK_PREFIX}{alias}:chunking:prose"),
                &[],
            ),
            &caller(h, &[]),
        )
        .map(|r| text(&r))
        .unwrap()
    };
    // 22 characters: the block 12-23 ends one past the last.
    let passages = list(&h);
    assert_eq!(
        passages,
        format!(
            "{}\n{}\n",
            ikigai_knowledge::passage_iri(&alias, 0, 10),
            ikigai_knowledge::passage_iri(&alias, 12, 22)
        ),
        "{passages}"
    );
    // One character more and the block is in range: the check is the length, no other.
    edit(&h, "notes/a.txt", "Alpha one.\n\nAlpha two.!");
    assert!(list(&h).contains(&ikigai_knowledge::passage_iri(&alias, 12, 23)));
}

/// Run 3 item 8: a document whose lift is not valid RDF is left out and counted; a good edit
/// in the same run lands; what the record had of a document that turns bad stays, and it is
/// lifted again when it is mended.
#[test]
fn a_document_that_cannot_be_lifted_is_left_out_and_counted_and_the_rest_lands() {
    let h = host_uncached("lift-unliftable");
    let cap = caller(&h, &[]);
    ingest(&h, &cap).unwrap();
    // The stub lift writes a line into a Turtle string as it is: a `"` makes it invalid.
    write(&h.scratch, "notes/bad.txt", "He said \"hi.\n");
    edit(&h, "notes/b.txt", "Beta changed.\n");
    let answer = ingest(&h, &cap).unwrap();
    assert!(
        answer.contains("left out 1: 0 whose name holds a comma, 1 that could not be lifted\n"),
        "{answer}"
    );
    assert!(
        answer.contains("added 0, replaced 1, removed 0, unchanged 2"),
        "{answer}"
    );
    let graph = stored(&h, &source_graph("notes"));
    assert!(described(&graph, "Beta changed."), "{graph:?}");
    assert!(!described(&graph, "Beta one."), "{graph:?}");
    // A document that lifted before and turns bad keeps its statements.
    edit(&h, "notes/a.txt", "Alpha \"one.\n");
    let answer = ingest(&h, &cap).unwrap();
    assert!(answer.contains("2 that could not be lifted"), "{answer}");
    assert!(answer.contains("removed 0"), "{answer}");
    let graph = stored(&h, &source_graph("notes"));
    assert!(described(&graph, "Alpha one."), "{graph:?}");
    // Mended, it is lifted again (it was left pending), and its old statements go.
    edit(&h, "notes/a.txt", "Alpha mended.\n");
    std::fs::remove_file(h.scratch.knowledge().join("notes/bad.txt")).unwrap();
    let answer = ingest(&h, &cap).unwrap();
    assert!(
        answer.contains("left out 0: 0 whose name holds a comma, 0 that"),
        "{answer}"
    );
    assert!(answer.contains("replaced 1, removed 0"), "{answer}");
    let graph = stored(&h, &source_graph("notes"));
    assert!(described(&graph, "Alpha mended."), "{graph:?}");
    assert!(!described(&graph, "Alpha one."), "{graph:?}");
    // And a second ingest changes nothing.
    let again = ingest(&h, &cap).unwrap();
    assert!(
        again.contains("added 0, replaced 0, removed 0, unchanged 3"),
        "{again}"
    );
}

/// Run 3 item 8, the note's own case: with no lift declared, `bad.ttl` (not valid Turtle) is
/// left out and counted, and `good.ttl` beside it lands.
#[test]
fn a_bad_turtle_document_of_a_source_with_no_lift_is_left_out_and_counted() {
    let h = host("lift-bad-ttl");
    h.scratch.declare(
        "notes",
        "@prefix knowledge: <https://ikigai-rs.dev/ns/knowledge#> .
<> knowledge:documentBase <urn:knowledge:file:path:notes/> ; knowledge:include \"**/*.ttl\" .
",
    );
    write(
        &h.scratch,
        "notes/good.ttl",
        "<urn:x:a> <urn:x:p> \"good\" .\n",
    );
    write(&h.scratch, "notes/bad.ttl", "<urn:x:a> <urn:x:p> \"bad .\n");
    let answer = ingest(&h, &caller(&h, &[])).unwrap();
    assert!(
        answer.contains("ingest notes: 1 document")
            && answer
                .contains("left out 1: 0 whose name holds a comma, 1 that could not be lifted"),
        "{answer}"
    );
    assert_eq!(
        stored(&h, &source_graph("notes")),
        vec!["<urn:x:a> <urn:x:p> \"good\" .".to_string()]
    );
}

// ------------------------------------------------------------- review 11

/// Review 11 item 1: an engine that refuses a mapped answer past its byte bound has no typed
/// value that tells it from any other refusal, so the whole ingest is refused, nothing is
/// written, and the refusal is an `Endpoint` one, not an `InvalidArgument` on an argument the
/// caller never gave.
#[test]
fn an_engine_refusal_of_a_mapped_answer_refuses_the_ingest_with_a_kind_true_for_its_caller() {
    let bound = ikigai_sparql::budget::AnswerBound::new(100_000, 2_048).unwrap();
    let sparql = ikigai_sparql::space_with_bounds(std::time::Duration::from_secs(30), bound);
    let long = format!("CONCAT({})", vec!["?l"; 200].join(", "));
    let mapping = format!(
        "CONSTRUCT {{ ?b <urn:test:n> ?long }} WHERE {{ ?b <urn:test:line> ?l . \
         BIND({long} AS ?long) }}"
    );
    let h = host_sparql("lift-engine-refusal", &mapping, false, sparql);
    let err = ingest(&h, &caller(&h, &[])).unwrap_err();
    assert!(matches!(err, Error::Endpoint(_)), "{err:?}");
    let message = err.to_string();
    assert!(
        message.contains("refused to run the mapping")
            && message.contains("refuses the whole ingest, with nothing written"),
        "{message}"
    );
    assert!(stored(&h, &source_graph("notes")).is_empty());
}

/// Review 11 item 3: a glob too big to compile matches nothing in `glob_matches`, and refuses a
/// declaration in words, each at once and without a panic.
#[test]
fn a_glob_past_the_bound_matches_nothing_and_refuses_a_declaration() {
    let started = std::time::Instant::now();
    for unit in ["?", "a"] {
        let glob = format!("{}*", unit.repeat(1_500_000));
        assert!(!ikigai_knowledge::glob_matches(&glob, "a"));
    }
    assert!(!ikigai_knowledge::glob_matches(
        &format!("{}*", "a".repeat(1024)),
        "a"
    ));
    assert!(ikigai_knowledge::glob_matches(
        &"a".repeat(1024),
        &"a".repeat(1024)
    ));
    // What the README says of `?` and of a literal `[`.
    assert!(!ikigai_knowledge::glob_matches("?.txt", "é.txt"));
    assert!(ikigai_knowledge::glob_matches("\\[a].txt", "[a].txt"));
    let h = host("lift-huge-glob");
    let glob = format!("{}*", "a".repeat(1_500_000));
    h.scratch
        .declare("notes", &DECLARATION.replace("**/*.txt", &glob));
    let message = ingest(&h, &caller(&h, &[])).unwrap_err().to_string();
    assert!(
        message.contains("which is not a glob") && message.contains("more than the 1024"),
        "{}",
        &message[..message.len().min(400)]
    );
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_secs(1), "{took:?}");
}

/// Review 11 item 4: a document that turns bad keeps its statements and is recorded pending, so
/// that when its file returns to the revision it was settled at, it is lifted again, not skipped.
#[test]
fn a_kept_document_is_recorded_pending_and_lifted_again_when_it_returns() {
    let h = host_uncached("lift-kept-pending");
    let cap = caller(&h, &[]);
    ingest(&h, &cap).unwrap();
    edit(&h, "notes/a.txt", "Alpha \"one.\n");
    let answer = ingest(&h, &cap).unwrap();
    assert!(answer.contains("1 that could not be lifted"), "{answer}");
    let alias = document_iri("notes", "a.txt");
    let record = stored(&h, &record_graph("notes"));
    let revision = format!("<{alias}> <https://ikigai-rs.dev/ns/knowledge#revision> ");
    assert!(
        record.iter().any(|l| l == &format!("{revision}\"\" .")),
        "no pending revision line: {record:?}"
    );
    // Back to the text it was settled at: lifted again (and only it).
    edit(&h, "notes/a.txt", "Alpha one.\n\nAlpha two.\n");
    let before = h.lifts.load(Ordering::SeqCst);
    let answer = ingest(&h, &cap).unwrap();
    assert_eq!(h.lifts.load(Ordering::SeqCst), before + 1, "{answer}");
    assert!(answer.contains("replaced 1"), "{answer}");
}

/// Review 11 item 4: a kept document's statements count as stated, so removing the other
/// documents in the same run does not delete a statement the kept one shares with them.
#[test]
fn a_kept_documents_statements_survive_another_documents_removal_in_the_same_run() {
    let h = host_uncached("lift-kept-stated");
    let cap = caller(&h, &[]);
    ingest(&h, &cap).unwrap();
    edit(&h, "notes/a.txt", "Alpha \"one.\n");
    for gone in ["notes/b.txt", "notes/sub/c.txt"] {
        std::fs::remove_file(h.scratch.knowledge().join(gone)).unwrap();
        h.kernel
            .cut(format!("{}{gone}", ikigai_knowledge::FILE_PREFIX).as_str());
    }
    h.kernel.cut("urn:knowledge:file:path:notes");
    h.kernel.cut("urn:knowledge:file:path:notes/sub");
    let answer = ingest(&h, &cap).unwrap();
    assert!(
        answer.contains("removed 2") && answer.contains("1 that could not be lifted"),
        "{answer}"
    );
    let graph = stored(&h, &source_graph("notes"));
    assert!(
        graph
            .iter()
            .any(|l| l == "<urn:test:corpus> <urn:test:has> \"shared\" ."),
        "{graph:?}"
    );
    assert!(described(&graph, "Alpha one."), "{graph:?}");
}

// ------------------------------------------------------------- review 12

/// Review 12 item 2: a mapping that does not parse is an `Endpoint` refusal in the engine's own
/// syntax sentence, passed on unchanged, and the ingest writes nothing.
#[test]
fn a_mapping_that_does_not_parse_refuses_the_ingest_with_the_engines_syntax_sentence() {
    let sparql = ikigai_sparql::space();
    let h = host_sparql("lift-bad-mapping", "CONSTRUCT { ?s ?p", false, sparql);
    let err = ingest(&h, &caller(&h, &[])).unwrap_err();
    assert!(matches!(err, Error::Endpoint(_)), "{err:?}");
    let message = err.to_string();
    assert!(message.contains("SPARQL syntax error"), "{message}");
    assert!(!message.contains("refused to run the mapping"), "{message}");
    assert!(stored(&h, &source_graph("notes")).is_empty());
}

/// Review 12 item 3: a glob past the bound is quoted by its first 64 characters, cut on a
/// character boundary, and the sentence still states the length.
#[test]
fn a_glob_past_the_bound_is_quoted_cut_in_the_refusal() {
    let h = host("lift-cut-glob");
    let glob = format!("{}*", "a".repeat(1_500_000));
    h.scratch
        .declare("notes", &DECLARATION.replace("**/*.txt", &glob));
    let message = ingest(&h, &caller(&h, &[])).unwrap_err().to_string();
    assert!(message.len() < 600, "{} bytes", message.len());
    assert!(message.contains("1500001 bytes"), "{message}");
    assert!(
        message.contains(&format!("{}…", "a".repeat(64))),
        "{message}"
    );
    // Multi-byte: 513 `é` is 1026 bytes; cut by characters, never inside one.
    let h = host("lift-cut-glob-multibyte");
    let glob = "é".repeat(513);
    h.scratch
        .declare("notes", &DECLARATION.replace("**/*.txt", &glob));
    let message = ingest(&h, &caller(&h, &[])).unwrap_err().to_string();
    assert!(
        message.contains(&format!("{}…", "é".repeat(64))),
        "{message}"
    );
    assert!(message.contains("1026 bytes"), "{message}");
    assert!(message.len() < 600, "{} bytes", message.len());
}
