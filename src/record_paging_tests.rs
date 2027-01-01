//! The record read's paths that only a record of thousands of documents takes, run on a small
//! record by building the ingest endpoint with smaller read limits (ledger #4800, review 5,
//! run 1; review 6, run A). A unit test inside the crate, so no public name lowers a bound.
//!
//! The documents are already RDF and the source declares no lift: nothing about any format is
//! in the crate or in this test.

#[path = "../tests/common/mod.rs"]
mod common;

use std::sync::Arc;

use crate::{document_iri, record_graph, source_graph, source_scope, STORE_GRAPH_WRITE_PREFIX};
use common::*;
use ikigai_core::{Capability, Error, Fallback, Iri, Kernel, Request, Space, Verb};

const DECLARATION: &str =
    "<> <https://ikigai-rs.dev/ns/knowledge#documentBase> <urn:knowledge:file:path:docs/> .\n";
const STATEMENTS: &str = "https://ikigai-rs.dev/ns/knowledge#statements";
const REVISION: &str = "https://ikigai-rs.dev/ns/knowledge#revision";

struct Host {
    scratch: Scratch,
    kernel: Kernel,
}

fn host(tag: &str) -> Host {
    let scratch = Scratch::new(tag);
    scratch.declare("docs", DECLARATION);
    std::fs::create_dir_all(scratch.knowledge().join("docs")).unwrap();
    let store = ikigai_store::DurableStore::in_memory().expect("a store");
    let spaces: Vec<Arc<dyn Space>> = vec![
        // Seven sizing lines a read, and ranges of about one 60 KB statement each.
        Arc::new(crate::space_reading(7, 150_000)),
        Arc::new(mount(&scratch)),
        Arc::new(ikigai_store::space(store)),
    ];
    Host {
        scratch,
        kernel: Kernel::new(Arc::new(Fallback::new(spaces))),
    }
}

fn put(h: &Host, id: &str, text: &str) {
    std::fs::write(h.scratch.knowledge().join(format!("docs/{id}")), text).unwrap();
    h.kernel
        .cut(format!("{}docs/{id}", crate::FILE_PREFIX).as_str());
    h.kernel.cut(format!("{}docs", crate::FILE_PREFIX).as_str());
}

fn ingest(h: &Host) -> Result<String, Error> {
    let graph = source_graph("docs");
    let record = record_graph("docs");
    let cap = Capability::scoped([
        source_scope("docs"),
        format!("urn:cap:fs:read:{}", h.scratch.knowledge().display()),
        format!("{STORE_GRAPH_WRITE_PREFIX}{graph}"),
        format!("{STORE_GRAPH_WRITE_PREFIX}{record}"),
        ikigai_store::cap_read_graph(&record),
    ]);
    issue(
        &h.kernel,
        Request::new(Verb::Sink, Iri::parse(graph).unwrap()),
        &cap,
    )
    .map(|r| text(&r))
}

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

fn write_store(h: &Host, graph: &str, lines: &[String]) {
    let update = format!(
        "INSERT DATA {{ GRAPH <{graph}> {{\n{}\n}} }}",
        lines.join("\n")
    );
    issue(
        &h.kernel,
        request(
            Verb::Sink,
            "urn:iki:store:graph-update",
            &[("graph", graph), ("content", &update)],
        ),
        &Capability::root(),
    )
    .expect("the store takes the update");
}

/// `count` statements of about 60 KB, each its own record chunk.
fn wide(id: &str, count: usize, version: usize) -> String {
    let pad = "w".repeat(60_000);
    (0..count)
        .map(|n| {
            format!("<urn:test:doc:{id}> <urn:test:p{n:02}> \"{id} {n} v{version} {pad}\" .\n")
        })
        .collect()
}

fn sorted(text: &str) -> Vec<String> {
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    lines.sort();
    lines
}

#[test]
fn a_revision_outside_the_record_graph_does_not_count_as_a_recorded_document() {
    let h = host("paging-listed");
    let alias = document_iri("docs", "one.ttl");
    write_store(
        &h,
        &source_graph("docs"),
        &[format!(r#"<{alias}> <{REVISION}> "elsewhere" ."#)],
    );
    put(&h, "one.ttl", "<urn:test:s> <urn:test:p> <urn:test:o> .");
    let first = ingest(&h).unwrap();
    assert!(first.contains("added 1, replaced 0"), "{first}");
    let again = ingest(&h).unwrap();
    assert!(again.contains("unchanged 1"), "{again}");
}

/// Review 5, run 1. A record key is a chunk's subject and the SHA-256 of its whole literal.
/// Twenty chunks under one subject (more than the 16 hex digits, so at least two share a first
/// hash character) are read in ranges of about one chunk each: a key cut short of the whole
/// hash ends a range before the literals it names, and the cut-off chunk is never read, so the
/// old statements are never deleted and a no-change ingest reads the document as changed.
/// With seven sizing lines a read, it also resumes the sizing read twice: without that read's
/// `ORDER BY`, a LIMIT takes seven lines in the store's own order, and resuming after the
/// greatest skips the ones it did not take.
#[test]
fn chunks_of_one_document_that_share_a_first_hash_character_are_read_across_a_range_edge() {
    let h = host("paging-key");
    put(&h, "wide.ttl", &wide("wide.ttl", 20, 0));
    ingest(&h).expect("the first ingest");
    let alias = document_iri("docs", "wide.ttl");
    let chunks: Vec<String> = stored(&h, &record_graph("docs"))
        .into_iter()
        .filter(|l| l.starts_with(&format!("<{alias}> <{STATEMENTS}>")))
        .collect();
    assert_eq!(chunks.len(), 20, "one chunk a statement");
    // Twenty SHA-256 hashes over sixteen hex digits: at least two share their first.
    let again = ingest(&h).expect("a no-change ingest");
    assert!(
        again.contains("unchanged 1") && again.contains("inserted 0, deleted 0"),
        "{again}"
    );
    put(&h, "wide.ttl", &wide("wide.ttl", 20, 1));
    let changed = ingest(&h).expect("a changed document");
    assert!(
        changed.contains("replaced 1") && changed.contains("inserted 20, deleted 20"),
        "{changed}"
    );
    assert_eq!(
        stored(&h, &source_graph("docs")),
        sorted(&wide("wide.ttl", 20, 1))
    );
}

/// Review 5, run 1. With seven sizing lines a read, the sizing read resumes after its last
/// key over 12 revisions and 12 chunks, so the path a record past 20,000 lines takes is run.
/// (Dropping the read's `ORDER BY` is caught by the twenty-chunk test above, whose sizing
/// reads then skip lines; over these short lines the store happens to answer in key order.)
#[test]
fn the_sizing_read_resumes_in_key_order_past_its_line_bound() {
    let h = host("paging-resume");
    for n in 0..12 {
        put(
            &h,
            &format!("d{n:02}.ttl"),
            &format!("<urn:test:doc:d{n:02}> <urn:test:p> \"d{n:02}\" .\n"),
        );
    }
    let first = ingest(&h).expect("the first ingest");
    assert!(first.contains("added 12"), "{first}");
    for round in 0..2 {
        let again = ingest(&h).expect("a no-change ingest");
        assert!(
            again.contains("added 0, replaced 0, removed 0, unchanged 12")
                && again.contains("inserted 0, deleted 0"),
            "round {round}: {again}"
        );
    }
}

/// Review 5, run 1. An old-shape record (a revision with no digest, chunks with no header
/// line) whose two chunks under one subject share their opening characters, read in two
/// ranges: one clean run leaves the graph what the file states, the stale statement gone.
#[test]
fn an_old_shape_record_with_look_alike_chunks_across_a_range_edge_is_redone_by_one_run() {
    let h = host("paging-old");
    let alias = document_iri("docs", "old.ttl");
    let pad = "o".repeat(60_000);
    let stale = format!("<urn:test:doc:old> <urn:test:p> \"stale {pad} A\"");
    let kept = format!("<urn:test:doc:old> <urn:test:p> \"stale {pad} B\"");
    let chunk = |s: &str| {
        format!(
            "<{alias}> <{STATEMENTS}> \"{}\" .",
            format!("{s} .\n")
                .replace('\\', "\\\\")
                .replace('"', "\\\"")
                .replace('\n', "\\n")
        )
    };
    write_store(
        &h,
        &record_graph("docs"),
        &[
            format!("<{alias}> <{REVISION}> \"blake3:0000\" ."),
            chunk(&stale),
            chunk(&kept),
        ],
    );
    write_store(
        &h,
        &source_graph("docs"),
        &[format!("{stale} ."), format!("{kept} .")],
    );
    let now = format!("{kept} .\n<urn:test:doc:old> <urn:test:q> \"new\" .\n");
    put(&h, "old.ttl", &now);
    let run = ingest(&h).expect("one clean run");
    assert!(run.contains("replaced 1"), "{run}");
    assert_eq!(stored(&h, &source_graph("docs")), sorted(&now));
    let again = ingest(&h).expect("a no-change ingest");
    assert!(
        again.contains("unchanged 1") && again.contains("inserted 0, deleted 0"),
        "{again}"
    );
}
