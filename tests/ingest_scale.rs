//! Ingest at the item's own size, and an ingest stopped at any update (ledger #4800, review
//! 1 part 2): each update stays under the store's bound, the record is read in bounded
//! pieces, and a run that stops midway leaves nothing the next run cannot repair.
//!
//! The documents here are already RDF and the source declares no lift, so each document is
//! its own lift: nothing about any format is in the crate or in this test.

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use async_trait::async_trait;
use common::*;
use ikigai_core::{
    Capability, Description, Endpoint, Error, Fallback, Invocation, Iri, Kernel, Representation,
    Request, Resolution, Scope, Space, Verb,
};
use ikigai_knowledge::{record_graph, source_graph, source_scope, STORE_GRAPH_WRITE_PREFIX};

const DECLARATION: &str =
    "<> <https://ikigai-rs.dev/ns/knowledge#documentBase> <urn:knowledge:file:path:docs/> .\n";

/// The store's space, with its `graph-update` door failing on the `fail_at`-th call (1-based;
/// 0 never fails), counting every call in `calls`.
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
    calls: Arc<AtomicUsize>,
    fail_at: Arc<AtomicUsize>,
}

fn host(tag: &str) -> Host {
    let scratch = Scratch::new(tag);
    scratch.declare("docs", DECLARATION);
    std::fs::create_dir_all(scratch.knowledge().join("docs")).unwrap();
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
    ];
    let kernel = Kernel::new(Arc::new(Fallback::new(spaces)));
    Host {
        scratch,
        kernel,
        calls,
        fail_at,
    }
}

/// Five statements, all its own: the document's id in each.
/// A document whose id starts with `big` pads each statement to 100 KiB, so one step of the
/// write order spans several updates and a stop can land inside it.
fn document(id: &str, version: usize) -> String {
    let pad = if id.starts_with("wide") {
        "w".repeat(60 * 1000)
    } else if id.starts_with("big") {
        "x".repeat(100 * 1024)
    } else {
        String::new()
    };
    let count = if id.starts_with("wide") { 12 } else { 5 };
    (0..count)
        .map(|n| {
            format!(
                "<urn:test:doc:{id}> <urn:test:p{n}> \"{id} statement {n} v{version}{pad}\" .\n"
            )
        })
        .collect()
}

fn put(h: &Host, id: &str, version: usize) {
    std::fs::write(
        h.scratch.knowledge().join(format!("docs/{id}")),
        document(id, version),
    )
    .unwrap();
    h.kernel
        .cut(format!("{}docs/{id}", ikigai_knowledge::FILE_PREFIX).as_str());
    h.kernel
        .cut(format!("{}docs", ikigai_knowledge::FILE_PREFIX).as_str());
}

fn remove(h: &Host, id: &str) {
    std::fs::remove_file(h.scratch.knowledge().join(format!("docs/{id}"))).unwrap();
    h.kernel
        .cut(format!("{}docs/{id}", ikigai_knowledge::FILE_PREFIX).as_str());
    h.kernel
        .cut(format!("{}docs", ikigai_knowledge::FILE_PREFIX).as_str());
}

fn caller(h: &Host) -> Capability {
    let graph = source_graph("docs");
    let record = record_graph("docs");
    Capability::scoped([
        source_scope("docs"),
        format!("urn:cap:fs:read:{}", h.scratch.knowledge().display()),
        format!("{STORE_GRAPH_WRITE_PREFIX}{graph}"),
        format!("{STORE_GRAPH_WRITE_PREFIX}{record}"),
        ikigai_store::cap_read_graph(&record),
    ])
}

fn ingest(h: &Host) -> Result<String, Error> {
    issue(
        &h.kernel,
        Request::new(Verb::Sink, Iri::parse(source_graph("docs")).unwrap()),
        &caller(h),
    )
    .map(|r| text(&r))
}

/// A graph in the store, sorted N-Triples lines.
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

/// What the documents now on disk state: the graph a clean ingest must leave.
fn expected(ids: &[(String, usize)]) -> Vec<String> {
    let mut lines: Vec<String> = ids
        .iter()
        .flat_map(|(id, v)| {
            document(id, *v)
                .lines()
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .collect();
    lines.sort();
    lines
}

#[test]
fn ingest_takes_five_thousand_documents_of_five_statements_and_a_removal() {
    let h = host("ingest-5000");
    for n in 0..5_000 {
        std::fs::write(
            h.scratch.knowledge().join(format!("docs/d{n:04}.ttl")),
            document(&format!("d{n:04}.ttl"), 0),
        )
        .unwrap();
    }
    let first = ingest(&h).expect("5,000 documents are ingested");
    assert!(
        first.contains("5000 documents") && first.contains("added 5000"),
        "{first}"
    );
    assert!(
        first.contains("statements inserted 25000, deleted 0"),
        "{first}"
    );
    let updates = h.calls.load(Ordering::SeqCst);
    assert!(updates > 2, "written in batches: {updates} updates");
    assert_eq!(stored(&h, &source_graph("docs")).len(), 25_000);
    remove(&h, "d0042.ttl");
    let second = ingest(&h).expect("a second ingest");
    assert!(
        second.contains("added 0, replaced 0, removed 1, unchanged 4999")
            && second.contains("statements inserted 0, deleted 5"),
        "{second}"
    );
    let graph = stored(&h, &source_graph("docs"));
    assert_eq!(graph.len(), 24_995);
    assert!(!graph.iter().any(|l| l.contains("d0042.ttl")));
    let third = ingest(&h).expect("a third ingest");
    assert!(
        third.contains("unchanged 4999") && third.contains("inserted 0, deleted 0"),
        "{third}"
    );
}

#[test]
fn an_ingest_stopped_at_any_update_is_repaired_by_the_next() {
    // How many updates the changing run sends when nothing stops it.
    let total = {
        let h = host("ingest-stop-count");
        for id in ["a.ttl", "b.ttl", "c.ttl"] {
            put(&h, id, 0);
        }
        ingest(&h).unwrap();
        put(&h, "a.ttl", 1);
        remove(&h, "b.ttl");
        put(&h, "d.ttl", 0);
        let before = h.calls.load(Ordering::SeqCst);
        ingest(&h).unwrap();
        h.calls.load(Ordering::SeqCst) - before
    };
    assert!(total >= 4, "{total} updates");
    for stop in 1..=total {
        let h = host("ingest-stop");
        for id in ["a.ttl", "b.ttl", "c.ttl"] {
            put(&h, id, 0);
        }
        ingest(&h).unwrap();
        put(&h, "a.ttl", 1);
        remove(&h, "b.ttl");
        put(&h, "d.ttl", 0);
        h.fail_at
            .store(h.calls.load(Ordering::SeqCst) + stop, Ordering::SeqCst);
        let err = ingest(&h).unwrap_err();
        assert!(
            err.to_string().contains("stopped by the test"),
            "{stop}: {err}"
        );
        // Whatever landed, the documents' graph names nothing the record does not.
        let record = stored(&h, &record_graph("docs")).join("\n");
        for line in stored(&h, &source_graph("docs")) {
            let body = line.trim_end_matches(" .");
            let escaped = body.replace('\\', "\\\\").replace('"', "\\\"");
            assert!(
                record.contains(&escaped),
                "{stop}: {line} is not in the record"
            );
        }
        h.fail_at.store(0, Ordering::SeqCst);
        let clean = ingest(&h).unwrap();
        assert!(clean.contains("3 documents"), "{stop}: {clean}");
        let now = [
            ("a.ttl".to_string(), 1),
            ("c.ttl".to_string(), 0),
            ("d.ttl".to_string(), 0),
        ];
        assert_eq!(
            stored(&h, &source_graph("docs")),
            expected(&now),
            "stop {stop}"
        );
        let again = ingest(&h).unwrap();
        assert!(
            again.contains("added 0, replaced 0, removed 0, unchanged 3")
                && again.contains("inserted 0, deleted 0"),
            "{stop}: {again}"
        );
    }
}

/// The files' state after a stop: which documents exist, at which version.
type Files = Vec<(String, usize)>;
/// One change to the files.
type Change = fn(&Host, &mut Files);

/// Each change made to the files after a stopped run, before the one clean run.
fn changes() -> Vec<(&'static str, Change)> {
    fn set(h: &Host, files: &mut Files, id: &str, v: usize) {
        put(h, id, v);
        files.retain(|(f, _)| f != id);
        files.push((id.to_string(), v));
    }
    fn drop(h: &Host, files: &mut Files, id: &str) {
        remove(h, id);
        files.retain(|(f, _)| f != id);
    }
    vec![
        ("nothing", |_, _| {}),
        ("the removed document comes back", |h, f| {
            set(h, f, "b.ttl", 0)
        }),
        ("the edited document goes back", |h, f| {
            set(h, f, "big.ttl", 0)
        }),
        ("the edited document is edited again", |h, f| {
            set(h, f, "big.ttl", 2)
        }),
        ("the added document goes", |h, f| drop(h, f, "d.ttl")),
        ("an untouched document goes", |h, f| drop(h, f, "c.ttl")),
        ("an untouched document is edited", |h, f| {
            set(h, f, "c.ttl", 1)
        }),
        ("every change undone", |h, f| {
            set(h, f, "b.ttl", 0);
            set(h, f, "big.ttl", 0);
            drop(h, f, "d.ttl");
        }),
    ]
}

/// A host with three documents ingested, then `big.ttl` edited, `b.ttl` removed and `d.ttl`
/// added: the changing run's files.
fn changing(tag: &str) -> (Host, Files) {
    let h = host(tag);
    for id in ["big.ttl", "b.ttl", "c.ttl"] {
        put(&h, id, 0);
    }
    ingest(&h).unwrap();
    put(&h, "big.ttl", 1);
    remove(&h, "b.ttl");
    put(&h, "d.ttl", 0);
    let files = vec![
        ("big.ttl".to_string(), 1),
        ("c.ttl".to_string(), 0),
        ("d.ttl".to_string(), 0),
    ];
    (h, files)
}

/// Review 2, part B: after a stop at any update, followed by any change to the files, one
/// clean run leaves the graph equal to what the files state, and a run after it does nothing.
#[test]
fn after_a_stop_at_any_update_and_any_change_one_clean_run_makes_the_graph_the_files() {
    let total = {
        let (h, _) = changing("ingest-change-count");
        let before = h.calls.load(Ordering::SeqCst);
        ingest(&h).unwrap();
        h.calls.load(Ordering::SeqCst) - before
    };
    assert!(
        total >= 8,
        "the big document spans several updates: {total}"
    );
    let mut short = Vec::new();
    for stop in 1..=total {
        for (what, change) in changes() {
            let (h, mut files) = changing("ingest-change");
            h.fail_at
                .store(h.calls.load(Ordering::SeqCst) + stop, Ordering::SeqCst);
            let err = ingest(&h).unwrap_err();
            assert!(err.to_string().contains("stopped by the test"), "{err}");
            h.fail_at.store(0, Ordering::SeqCst);
            change(&h, &mut files);
            ingest(&h).unwrap();
            if stored(&h, &source_graph("docs")) != expected(&files) {
                short.push(format!("stop at update {stop} of {total}, then {what}"));
                continue;
            }
            let again = ingest(&h).unwrap();
            assert!(
                again.contains("added 0, replaced 0, removed 0")
                    && again.contains("inserted 0, deleted 0"),
                "stop {stop}, {what}: {again}"
            );
        }
    }
    assert!(
        short.is_empty(),
        "the graph is not what the files state after:\n{}",
        short.join("\n")
    );
}

/// Review 2, part B: the record is read in pages bounded by bytes, resumed by key. Forty-five
/// statements of 400 KiB are 18 MiB of record, more than one store answer holds; a statement
/// longer than one update holds is left out and counted, never sent.
#[test]
fn a_record_of_long_statements_is_read_in_pages_and_one_too_long_is_left_out() {
    let h = host("ingest-long");
    let long = "y".repeat(400 * 1024);
    for n in 0..45 {
        std::fs::write(
            h.scratch.knowledge().join(format!("docs/l{n:02}.ttl")),
            format!("<urn:test:doc:l{n:02}> <urn:test:p> \"{long}\" .\n"),
        )
        .unwrap();
    }
    std::fs::write(
        h.scratch.knowledge().join("docs/over.ttl"),
        format!(
            "<urn:test:doc:over> <urn:test:p> \"{}\" .\n<urn:test:doc:over> <urn:test:q> \"short\" .\n",
            "z".repeat(600 * 1024)
        ),
    )
    .unwrap();
    let first = ingest(&h).expect("long statements are ingested");
    assert!(
        first.contains("added 46") && first.contains("statements inserted 46, deleted 0"),
        "{first}"
    );
    assert!(
        first.contains("left out 1 statement among the documents lifted in this run: each, as the record writes it, is longer than the 524288 bytes this crate puts in one update"),
        "{first}"
    );
    let again = ingest(&h).expect("the record is read back");
    assert!(
        again.contains("unchanged 46") && again.contains("inserted 0, deleted 0"),
        "{again}"
    );
    // Nothing was lifted, so the fifth line counts nothing, and says what it counts.
    assert!(
        again.contains(
            "left out 0 statements among the documents lifted in this run: each, as the record"
        ),
        "{again}"
    );
}

/// Review 3, run 1: a settled revision states a digest of its statements, and a record that a
/// stop left short of some of them reads as pending. One document of 12 statements of 60 KB
/// is changed, the run is stopped at each of its updates in turn, the file goes back to what
/// it was, and one clean run must make the graph the file: if a settled revision's digest
/// were never checked, the stop that leaves the new revision settled over missing chunks would
/// read as settled, and the clean run would insert only some of the 12.
#[test]
fn a_stopped_run_over_a_wide_document_then_a_reverted_file_is_repaired_by_one_clean_run() {
    let changing = || {
        let h = host("ingest-wide");
        put(&h, "wide.ttl", 0);
        ingest(&h).unwrap();
        put(&h, "wide.ttl", 1);
        h
    };
    let total = {
        let h = changing();
        let before = h.calls.load(Ordering::SeqCst);
        ingest(&h).unwrap();
        h.calls.load(Ordering::SeqCst) - before
    };
    assert!(total >= 4, "the document spans several updates: {total}");
    for stop in 1..=total {
        let h = changing();
        h.fail_at
            .store(h.calls.load(Ordering::SeqCst) + stop, Ordering::SeqCst);
        ingest(&h).unwrap_err();
        h.fail_at.store(0, Ordering::SeqCst);
        put(&h, "wide.ttl", 0);
        ingest(&h).unwrap();
        assert_eq!(
            stored(&h, &source_graph("docs")),
            expected(&[("wide.ttl".to_string(), 0)]),
            "stop at update {stop} of {total}, then the file reverted"
        );
    }
}

/// How the record read grows with the documents: the time of a no-change ingest at 2,500 and
/// at 5,000 documents, printed. Run with
/// `cargo test --test ingest_scale -- --ignored --nocapture record_read_time`.
#[test]
#[ignore]
fn record_read_time_follows_the_documents() {
    for count in [2_500, 5_000] {
        let h = host("ingest-time");
        for n in 0..count {
            std::fs::write(
                h.scratch.knowledge().join(format!("docs/d{n:04}.ttl")),
                document(&format!("d{n:04}.ttl"), 0),
            )
            .unwrap();
        }
        ingest(&h).unwrap();
        let started = std::time::Instant::now();
        let again = ingest(&h).unwrap();
        println!(
            "{count} documents: a no-change ingest took {:?}",
            started.elapsed()
        );
        assert!(again.contains(&format!("unchanged {count}")), "{again}");
    }
}

/// Review 5, run 1: a statement of mostly quotes doubles twice on its way into the record (`"`
/// is `\"` in the file and `\\\"` in the record's literal), so the cut falls by its record
/// line. 120,000 quotes, a 240,032-byte line in the file, is kept; 140,000, 280,032 bytes, is
/// left out and counted.
#[test]
fn a_statement_of_quotes_is_kept_or_left_out_by_its_record_line() {
    let h = host("ingest-quotes");
    let line = |p: &str, quotes: usize| {
        format!(
            "<urn:test:doc:q> <urn:test:{p}> \"{}\" .\n",
            "\\\"".repeat(quotes)
        )
    };
    let (kept, over) = (line("p", 120_000), line("q", 140_000));
    assert_eq!((kept.len(), over.len()), (240_032 + 3, 280_032 + 3));
    std::fs::write(
        h.scratch.knowledge().join("docs/q.ttl"),
        format!("{kept}{over}"),
    )
    .unwrap();
    let first = ingest(&h).expect("ingest");
    assert!(
        first.contains("statements inserted 1, deleted 0")
            && first.contains("left out 1 statement among the documents lifted in this run:"),
        "{first}"
    );
    assert_eq!(
        stored(&h, &source_graph("docs")),
        vec![kept.trim_end().to_string()]
    );
}

/// Review 5, run 2: a document's statements are split across record literals of at most
/// 64 KiB, never written as one: twelve statements of 60 KB are twelve literals, each under
/// one update's bound.
#[test]
fn a_documents_statements_are_chunked_in_the_record() {
    let h = host("ingest-chunked");
    put(&h, "wide.ttl", 0);
    ingest(&h).unwrap();
    let chunks: Vec<String> = stored(&h, &record_graph("docs"))
        .into_iter()
        .filter(|l| l.contains("<https://ikigai-rs.dev/ns/knowledge#statements>"))
        .collect();
    assert_eq!(chunks.len(), 12, "one literal a statement");
    assert!(
        chunks.iter().all(|l| l.len() < 70 * 1024),
        "a literal past 64 KiB"
    );
}

/// Review 5, run 1: the record's sizing read has a byte bound only while every name is short,
/// so a document named by more than 512 bytes refuses the ingest, in words, before anything
/// is written.
#[test]
fn a_document_name_past_the_records_bound_refuses_the_ingest_in_words() {
    let h = host("ingest-long-name");
    let dir = h
        .scratch
        .knowledge()
        .join(format!("docs/{}/{}", "a".repeat(200), "b".repeat(200)));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join(format!("{}.ttl", "c".repeat(100))),
        "<urn:test:doc:long> <urn:test:p> \"long\" .\n",
    )
    .unwrap();
    let err = ingest(&h).unwrap_err();
    assert!(
        matches!(&err, Error::Endpoint(why) if why.contains("more than the 512 the record holds of one name: nothing was written")),
        "{err:?}"
    );
    assert!(stored(&h, &source_graph("docs")).is_empty());
    assert!(stored(&h, &record_graph("docs")).is_empty());
}
