//! The measurement behind ingest's graph layout (ledger #4800): the read cost of a query over
//! 5,000 small documents, held as one named graph per document or as one graph per source,
//! each read through ikigai-store's narrow door under exact graph tokens, as a caller reads it.
//!
//! Ignored by default (it is a measurement, not a check); run it in release:
//!
//! ```text
//! cargo test --release --test ingest_measure -- --ignored --nocapture
//! ```

use std::sync::Arc;
use std::time::{Duration, Instant};

use ikigai_core::{ArgRef, Capability, Iri, Kernel, Request, Verb};
use ikigai_store::cap_read_graph;

const DOCUMENTS: usize = 5_000;
const RUNS: usize = 9;
const TITLE: &str = "http://purl.org/dc/terms/title";

fn issue(kernel: &Kernel, request: Request, cap: &Capability) -> ikigai_core::Representation {
    futures::executor::block_on(kernel.issue(request, cap)).expect("the store answers")
}

fn request(verb: Verb, iri: &str, args: &[(&str, String)]) -> Request {
    let mut r = Request::new(verb, Iri::parse(iri).unwrap());
    for (name, value) in args {
        r = r.with_arg(*name, ArgRef::Inline(value.clone().into_bytes()));
    }
    r
}

/// Five small statements per document, in `graph(i)`.
fn quads(graph: impl Fn(usize) -> String) -> String {
    let mut out = String::new();
    for i in 0..DOCUMENTS {
        let g = graph(i);
        let d = format!("urn:test:doc:{i}");
        out.push_str(&format!("<{d}> <{TITLE}> \"doc {i}\" <{g}> .\n"));
        for n in 0..4 {
            out.push_str(&format!("<{d}#b{n}> <urn:test:in> <{d}> <{g}> .\n"));
        }
    }
    out
}

/// The median time of `RUNS` reads of `query` over `graphs` under `cap`, each a distinct
/// query text so no answer comes from the kernel's cache.
fn median(kernel: &Kernel, graphs: &str, cap: &Capability, query: &str) -> Duration {
    let mut times = Vec::new();
    for run in 0..RUNS {
        let q = format!("# run {run}\n{query}");
        let r = request(
            Verb::Source,
            "urn:iki:store:graph-construct",
            &[
                ("graph", graphs.to_string()),
                ("query", q),
                ("as", "application/n-triples".to_string()),
            ],
        );
        let start = Instant::now();
        let answer = issue(kernel, r, cap);
        times.push(start.elapsed());
        assert!(!answer.bytes.is_empty());
    }
    times.sort();
    times[RUNS / 2]
}

#[test]
#[ignore = "a measurement: run with --release -- --ignored --nocapture"]
fn read_cost_of_one_graph_per_document_and_one_per_source() {
    let store = ikigai_store::DurableStore::in_memory().expect("a store");
    let kernel = Kernel::new(Arc::new(ikigai_store::space(store)));
    let per_document = |i: usize| format!("urn:test:graph:doc:{i}");
    let per_source = "urn:knowledge:graph:source:measure".to_string();
    for content in [quads(per_document), quads(|_| per_source.clone())] {
        issue(
            &kernel,
            request(
                Verb::Sink,
                "urn:iki:store:load",
                &[
                    ("format", "application/n-quads".to_string()),
                    ("content", content),
                ],
            ),
            &Capability::root(),
        );
    }
    let documents: Vec<String> = (0..DOCUMENTS).map(per_document).collect();
    // Exact tokens: a caller granted the whole source holds one per graph.
    let many = Capability::scoped(documents.iter().map(|g| cap_read_graph(g)));
    let one = Capability::scoped([cap_read_graph(&per_source)]);
    let selective = format!(
        "CONSTRUCT {{ ?d <{TITLE}> ?t }} WHERE {{ ?d <{TITLE}> ?t FILTER(?t = \"doc 2500\") }}"
    );
    let whole = format!("CONSTRUCT {{ ?d <{TITLE}> ?t }} WHERE {{ ?d <{TITLE}> ?t }}");
    let listed = documents.join(" ");
    for (name, query) in [
        ("one document's title", &selective),
        ("every title", &whole),
    ] {
        let a = median(&kernel, &listed, &many, query);
        let b = median(&kernel, &per_source, &one, query);
        println!(
            "{name}: {DOCUMENTS} graphs, {DOCUMENTS} tokens, graph= of {} bytes: {a:?}; \
             one graph, one token: {b:?}",
            listed.len()
        );
    }
}
