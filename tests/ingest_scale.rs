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
fn document(id: &str, version: usize) -> String {
    (0..5)
        .map(|n| {
            format!("<urn:test:doc:{id}> <urn:test:p{n}> \"{id} statement {n} v{version}\" .\n")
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

/// Twelve statements of about 60 KB each, all its own, so every phase of a run that changes
/// it takes several updates of the store.
fn big(id: &str, version: usize) -> String {
    (0..12)
        .map(|n| {
            let fill = "x".repeat(60_000);
            format!("<urn:test:doc:{id}> <urn:test:p{n}> \"{id} {n} v{version} {fill}\" .\n")
        })
        .collect()
}

fn put_text(h: &Host, id: &str, text: &str) {
    std::fs::write(h.scratch.knowledge().join(format!("docs/{id}")), text).unwrap();
    h.kernel
        .cut(format!("{}docs/{id}", ikigai_knowledge::FILE_PREFIX).as_str());
    h.kernel
        .cut(format!("{}docs", ikigai_knowledge::FILE_PREFIX).as_str());
}

/// What every document on disk states, sorted: the graph a clean ingest must leave.
fn on_disk(h: &Host) -> Vec<String> {
    let mut lines = Vec::new();
    for entry in std::fs::read_dir(h.scratch.knowledge().join("docs")).unwrap() {
        let text = std::fs::read_to_string(entry.unwrap().path()).unwrap();
        lines.extend(text.lines().map(str::to_string));
    }
    lines.sort();
    lines
}

/// After a stop at ANY update of a run whose phases each take several updates, followed by
/// ANY change to the files (none, a revert, another edit, a removed document back, a new one
/// gone, all of them), one clean run leaves the graph equal to what the files state, and the
/// run after it changes nothing (review 2, B: at 6cfadd3 a removed document put back, and a
/// revert after a stop in the settle phase, were each left short for good).
#[test]
fn an_ingest_of_big_documents_stopped_at_any_update_then_any_change_is_repaired_by_one_run() {
    let setup = |tag: &str| {
        let h = host(tag);
        for id in ["a.ttl", "b.ttl", "c.ttl"] {
            put_text(&h, id, &big(id, 0));
        }
        ingest(&h).unwrap();
        put_text(&h, "a.ttl", &big("a.ttl", 1));
        remove(&h, "b.ttl");
        put_text(&h, "d.ttl", &big("d.ttl", 0));
        h
    };
    let total = {
        let h = setup("ingest-big-count");
        let before = h.calls.load(Ordering::SeqCst);
        ingest(&h).unwrap();
        h.calls.load(Ordering::SeqCst) - before
    };
    assert!(total >= 12, "every phase takes several updates: {total}");
    type Change = fn(&Host);
    let changes: [(&str, Change); 6] = [
        ("the same files", |_| {}),
        ("a reverted", |h| put_text(h, "a.ttl", &big("a.ttl", 0))),
        ("a edited again", |h| put_text(h, "a.ttl", &big("a.ttl", 2))),
        ("b back", |h| put_text(h, "b.ttl", &big("b.ttl", 0))),
        ("d gone", |h| remove(h, "d.ttl")),
        ("all of them", |h| {
            put_text(h, "a.ttl", &big("a.ttl", 0));
            put_text(h, "b.ttl", &big("b.ttl", 0));
            remove(h, "d.ttl");
        }),
    ];
    for stop in 1..=total {
        for (what, change) in &changes {
            let h = setup("ingest-big-stop");
            h.fail_at
                .store(h.calls.load(Ordering::SeqCst) + stop, Ordering::SeqCst);
            let err = ingest(&h).unwrap_err();
            assert!(err.to_string().contains("stopped by the test"), "{stop}: {err}");
            h.fail_at.store(0, Ordering::SeqCst);
            change(&h);
            ingest(&h).unwrap();
            let graph = stored(&h, &source_graph("docs"));
            assert!(
                graph == on_disk(&h),
                "stop {stop}, {what}: the graph holds {} statements, the files {}",
                graph.len(),
                on_disk(&h).len()
            );
            let again = ingest(&h).unwrap();
            assert!(
                again.contains("added 0, replaced 0, removed 0")
                    && again.contains("inserted 0, deleted 0"),
                "stop {stop}, {what}: {again}"
            );
        }
    }
}
