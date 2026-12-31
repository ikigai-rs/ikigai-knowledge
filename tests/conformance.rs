//! The module recipe as one test: `ikigai-conformance` walks every endpoint
//! [`ikigai_knowledge::space`] binds and reports every violation at once, with no check
//! skipped.
//!
//! - The kernel is the one a host builds: the module's space, then the file mount
//!   (`ikigai-fs`, cacheable) at `urn:knowledge:file:path:{path}` beside it, over a config
//!   home this test owns. The mount is the host's, so the walk owns only the module's
//!   endpoint and inherits the mount's.
//! - `cacheable`: the answer is marked cacheable and hangs from the file's thread, so a cut
//!   of that thread recomputes it (RECOMPUTE) and nothing else does.
//! - `enforced_under`: a caller holding the file read and a grant for ANOTHER source is
//!   refused by the module's own rule, with a typed `Denied`. The trail's caller also holds a
//!   `urn:cap:llm:use:` grant, as it declares, so the kernel's floor is not what refuses it.
//! - `space()` is self-named `urn:iki:space:knowledge`: it takes no parameters and reads
//!   nothing while it is built.

mod common;

use std::sync::Arc;

use common::*;
use ikigai_conformance::{Expected, Fixture, Suite};
use ikigai_core::Verb;

const OWN: [&str; 18] = [
    ikigai_knowledge::SOURCE_ID,
    ikigai_knowledge::GRAPH_ID,
    ikigai_knowledge::ENTITY_ID,
    ikigai_knowledge::NEIGHBORHOOD_ID,
    ikigai_knowledge::TRAIL_ID,
    ikigai_knowledge::CHUNKING_ID,
    ikigai_knowledge::CHUNK_ID,
    ikigai_knowledge::PASSAGE_ID,
    ikigai_knowledge::DOCUMENT_ID,
    ikigai_knowledge::REVISION_ID,
    ikigai_knowledge::PASSAGE_AT_ID,
    ikigai_knowledge::PROMPT_ID,
    ikigai_knowledge::ONTOLOGY_ID,
    ikigai_knowledge::DRAFT_ID,
    ikigai_knowledge::VERDICT_ID,
    ikigai_knowledge::STRUCTURE_ID,
    ikigai_knowledge::LIFT_ID,
    ikigai_knowledge::INGEST_ID,
];

/// The store's endpoints, bound beside the module.
const STORE: [&str; 16] = [
    "store-select",
    "store-graph-select",
    "store-ask",
    "store-graph-ask",
    "store-construct",
    "store-graph-construct",
    "store-describe",
    "store-graph-describe",
    "store-info",
    "store-graphs",
    "store-graph-info",
    "store-dump",
    "store-update",
    "store-graph-update",
    "store-load",
    "store-graph-written",
];

/// `cap` and one provider's `urn:cap:llm:use:` grant, which ikigai-llm takes at urn:llm:ask.
fn with_model(cap: ikigai_core::Capability) -> ikigai_core::Capability {
    let mut scopes: Vec<String> = cap
        .scopes()
        .expect("a scoped capability")
        .iter()
        .cloned()
        .collect();
    scopes.push("urn:cap:llm:use:anthropic".to_string());
    ikigai_core::Capability::scoped(scopes)
}

#[test]
fn conforms() {
    let scratch = Scratch::new("conformance");
    scratch.declare("example", LEDGER);
    scratch.declare("ledger", LEDGER_SOURCE);
    scratch.declare_corpus("example", WORK);
    // A chunking rule and one document, for the passage endpoints.
    let knowledge = scratch.knowledge();
    std::fs::create_dir_all(knowledge.join("chunking")).expect("chunking dir");
    std::fs::create_dir_all(knowledge.join("docs")).expect("docs dir");
    std::fs::write(
        knowledge.join("chunking/example.ttl"),
        "<> <https://ikigai-rs.dev/ns/knowledge#maxCharacters> 40 .\n",
    )
    .expect("write the rule");
    std::fs::write(
        knowledge.join("docs/example.md"),
        "# Example\n\nOne paragraph.\n",
    )
    .expect("write the document");
    let document = format!("{}docs/example.md", ikigai_knowledge::FILE_PREFIX);
    // A source whose documents are the files under docs/, for the document alias.
    scratch.declare(
        "docs",
        "<> <https://ikigai-rs.dev/ns/knowledge#documentBase> <urn:knowledge:file:path:docs/> ;\n\
           <https://ikigai-rs.dev/ns/knowledge#include> \"*.ttl\" .\n",
    );
    // A document that is already RDF: with no lift declared, its own lift, and what ingest
    // takes (`*.ttl`).
    std::fs::write(
        knowledge.join("docs/graph.ttl"),
        "<urn:example:a> <http://purl.org/dc/terms/title> \"A\" .\n",
    )
    .expect("write the RDF document");
    let rdf = ikigai_knowledge::document_iri("docs", "graph.ttl");
    let lifted = |id: &str| Fixture::new(id, Verb::Source).binding("d", &rdf);
    let ingest = || Fixture::new(ikigai_knowledge::INGEST_ID, Verb::Sink).binding("s", "docs");
    let aliased = || {
        Fixture::new(ikigai_knowledge::DOCUMENT_ID, Verb::Source)
            .binding("s", "docs")
            .binding("d", "example.md")
    };
    let revision = ikigai_knowledge::revision_of("# Example\n\nOne paragraph.\n");
    let chunking = |cap: Option<ikigai_core::Capability>| {
        let f = Fixture::new(ikigai_knowledge::CHUNKING_ID, Verb::Source).binding("n", "example");
        match cap {
            Some(cap) => f.capability(cap),
            None => f,
        }
    };
    let chunks = || {
        Fixture::new(ikigai_knowledge::CHUNK_ID, Verb::Source)
            .binding("d", &document)
            .binding("n", "example")
    };
    let another_rule = ikigai_core::Capability::scoped([
        ikigai_knowledge::chunking_scope("another"),
        format!("urn:cap:fs:read:{}", scratch.knowledge().display()),
    ]);
    // A prompt, an ontology and a person, for the draft and the verdict.
    for dir in ["prompt", "ontology"] {
        std::fs::create_dir_all(knowledge.join(dir)).expect("a dir");
    }
    std::fs::write(
        knowledge.join("prompt/example.txt"),
        "Extract the decisions.\n",
    )
    .expect("write the prompt");
    std::fs::write(
        knowledge.join("ontology/example.ttl"),
        "@prefix sh: <http://www.w3.org/ns/shacl#> .\n\
         <#Item> a sh:NodeShape ; sh:targetClass <https://ikigai-rs.dev/ns/ledger#Item> ;\n\
           sh:property [ sh:path <http://purl.org/dc/terms/title> ; sh:minCount 1 ] .\n",
    )
    .expect("write the ontology");
    let passage = ikigai_knowledge::passage_iri(&document, 0, 9);
    let draft = ikigai_knowledge::draft_iri(&passage, "example");
    let drafting = |prompt: &str| {
        ikigai_core::Capability::scoped([
            ikigai_knowledge::prompt_scope(prompt),
            ikigai_knowledge::ontology_scope("example"),
            format!("urn:cap:fs:read:{}", scratch.knowledge().display()),
            "urn:cap:llm:use:anthropic".to_string(),
        ])
    };
    let prompt = |cap: Option<ikigai_core::Capability>| {
        let f = Fixture::new(ikigai_knowledge::PROMPT_ID, Verb::Source).binding("n", "example");
        match cap {
            Some(cap) => f.capability(cap),
            None => f,
        }
    };
    let ontology =
        || Fixture::new(ikigai_knowledge::ONTOLOGY_ID, Verb::Source).binding("n", "example");
    let drafted = || {
        Fixture::new(ikigai_knowledge::DRAFT_ID, Verb::Source)
            .binding("p", &passage)
            .binding("m", "example")
            .arg("prompt", "example")
            .arg("ontology", "example")
    };
    let judged = || Fixture::new(ikigai_knowledge::VERDICT_ID, Verb::Source).binding("x", &draft);
    // The host's verdict store, which declares Alice a person.
    let space = Arc::new(ikigai_knowledge::space_with_verdicts(Arc::new(
        ikigai_knowledge::MemoryVerdictStore::new().with_person("urn:example:person:alice"),
    )));
    // The model the trail drafts with: a stub at urn:llm:ask, which a host fills with
    // ikigai-llm. Its draft cites the example item's title, so the check keeps it.
    let (llm, _) = llm_stub(&format!(
        "CLAIM: The item is about wiring the ledger.\nCITE: {ITEM}\nQUOTE: Wire the ledger\n"
    ));
    let kernel = {
        let spaces: Vec<Arc<dyn ikigai_core::Space>> = vec![
            space.clone(),
            Arc::new(mount(&scratch)),
            Arc::new(ikigai_store::space(seeded_store())),
            Arc::new(llm),
            Arc::new(ikigai_shacl::space()),
        ];
        ikigai_core::Kernel::new(Arc::new(ikigai_core::Fallback::new(spaces)))
    };
    let trail = || {
        Fixture::new(ikigai_knowledge::TRAIL_ID, Verb::Source)
            .binding("c", "example")
            .arg("topic", "ledger")
    };
    let entity = |id: &str| {
        Fixture::new(id, Verb::Source)
            .binding("e", ITEM)
            .arg("corpus", "example")
    };
    let hood = |id: &str| entity(id).binding("n", "2");
    // A person's verdict on the draft, written before the walk so the verdict resolves.
    let person = || {
        ikigai_core::Capability::scoped([
            ikigai_knowledge::prompt_scope("example"),
            ikigai_knowledge::ontology_scope("example"),
            format!("urn:cap:fs:read:{}", scratch.knowledge().display()),
            "urn:cap:llm:use:anthropic".to_string(),
            ikigai_knowledge::VERDICT_READ.to_string(),
            ikigai_knowledge::VERDICT_WRITE.to_string(),
        ])
        .with_principal("urn:example:person:alice")
        .expect("a principal")
    };
    let read = issue(
        &kernel,
        request(
            Verb::Source,
            &draft,
            &[("prompt", "example"), ("ontology", "example")],
        ),
        &person(),
    )
    .expect("the draft");
    let digest = text(&read)
        .lines()
        .find_map(|l| l.strip_prefix("digest "))
        .expect("a digest")
        .to_string();
    let accept = || {
        Fixture::new(ikigai_knowledge::VERDICT_ID, Verb::Sink)
            .binding("x", &draft)
            .arg("decision", "accept")
            .arg("digest", &digest)
            .capability(person())
    };
    issue(
        &kernel,
        request(
            Verb::Sink,
            &ikigai_knowledge::verdict_iri(&draft),
            &[("decision", "accept"), ("digest", &digest)],
        ),
        &person(),
    )
    .expect("Alice's verdict");
    let mut suite = Suite::new();
    for id in STORE {
        suite = suite.inherit(
            id,
            "ikigai-store, bound beside the module by the host; the module reads the ledger's \
             graphs through its narrow doors, and the store's own conformance test covers it",
        );
    }
    let report = suite
        .body_space(space)
        .own_all(OWN)
        .inherit(
            "file",
            "ikigai-fs, the file mount a host binds at urn:knowledge:file:path:{path} over the \
             config home's knowledge directory; its own conformance test covers it",
        )
        .inherit(
            "llm-stub",
            "the model, ikigai-llm's urn:llm:ask, bound beside the module by the host; a stub \
             here, and ikigai-llm's own conformance test covers the real one",
        )
        .inherit(
            "shacl-validate",
            "ikigai-shacl's urn:shacl:validate, bound beside the module by the host; a draft is \
             checked there, and ikigai-shacl's own conformance test covers it",
        )
        .self_named_space("knowledge", ikigai_knowledge::space)
        // The work ledger's own vocabulary, which the entity and neighborhood faces carry
        // as is: the ledger's lift is the identity.
        .namespace("https://ikigai-rs.dev/ns/ledger#")
        // The module's own terms, held to the graph it ships rather than waived: the draft
        // and the verdict faces carry them.
        .vocabulary(ikigai_knowledge::VOCABULARY)
        .cacheable(ikigai_knowledge::SOURCE_ID)
        .cacheable(ikigai_knowledge::GRAPH_ID)
        .cacheable(ikigai_knowledge::ENTITY_ID)
        .cacheable(ikigai_knowledge::NEIGHBORHOOD_ID)
        // A model drafts the trail, so it is live by decision: never served from a cache.
        .live(ikigai_knowledge::TRAIL_ID)
        .live(ikigai_knowledge::DRAFT_ID)
        .cacheable(ikigai_knowledge::PROMPT_ID)
        .cacheable(ikigai_knowledge::ONTOLOGY_ID)
        .cacheable(ikigai_knowledge::CHUNKING_ID)
        .cacheable(ikigai_knowledge::CHUNK_ID)
        .cacheable(ikigai_knowledge::PASSAGE_ID)
        .cacheable(ikigai_knowledge::DOCUMENT_ID)
        .cacheable(ikigai_knowledge::STRUCTURE_ID)
        .cacheable(ikigai_knowledge::LIFT_ID)
        .fixture(lifted(ikigai_knowledge::STRUCTURE_ID))
        .fixture(lifted(ikigai_knowledge::LIFT_ID))
        .enforced_under(lifted(ikigai_knowledge::LIFT_ID).capability(reader(&scratch, "another")))
        .enforced_under(
            lifted(ikigai_knowledge::STRUCTURE_ID).capability(reader(&scratch, "another")),
        )
        .fixture(ingest())
        // The store grants the Sink declares are held, for ANOTHER source's graphs, so the
        // kernel's floor admits the probe and the module's own source rule refuses it.
        .enforced_under(ingest().capability(ikigai_core::Capability::scoped([
            ikigai_knowledge::source_scope("another"),
            format!("urn:cap:fs:read:{}", scratch.knowledge().display()),
            ikigai_store::cap_read_graph(&ikigai_knowledge::record_graph("another")),
            format!(
                "{}{}",
                ikigai_knowledge::STORE_GRAPH_WRITE_PREFIX,
                ikigai_knowledge::source_graph("another")
            ),
        ])))
        .fixture(aliased())
        .enforced_under(aliased().capability(reader(&scratch, "another")))
        .cacheable(ikigai_knowledge::REVISION_ID)
        .cacheable(ikigai_knowledge::PASSAGE_AT_ID)
        .fixture(chunking(None))
        .fixture(chunks())
        .fixture(
            Fixture::new(ikigai_knowledge::PASSAGE_ID, Verb::Source)
                .binding("d", &document)
                .binding("start", "0")
                .binding("end", "9"),
        )
        .fixture(Fixture::new(ikigai_knowledge::REVISION_ID, Verb::Source).binding("d", &document))
        .fixture(
            Fixture::new(ikigai_knowledge::PASSAGE_AT_ID, Verb::Source)
                .binding("r", &revision)
                .binding("d", &document)
                .binding("start", "0")
                .binding("end", "9"),
        )
        .enforced_under(chunking(Some(another_rule.clone())))
        .enforced_under(chunks().capability(another_rule.clone()))
        .fixture(Fixture::new(ikigai_knowledge::SOURCE_ID, Verb::Source).binding("name", "example"))
        .fixture(Fixture::new(ikigai_knowledge::GRAPH_ID, Verb::Source).binding("c", "example"))
        .fixture(entity(ikigai_knowledge::ENTITY_ID))
        .fixture(hood(ikigai_knowledge::NEIGHBORHOOD_ID))
        .fixture(trail())
        .enforced_under(
            Fixture::new(ikigai_knowledge::GRAPH_ID, Verb::Source)
                .binding("c", "example")
                .capability(corpus_reader(&scratch, "another")),
        )
        .enforced_under(
            entity(ikigai_knowledge::ENTITY_ID).capability(corpus_reader(&scratch, "another")),
        )
        .enforced_under(
            hood(ikigai_knowledge::NEIGHBORHOOD_ID).capability(corpus_reader(&scratch, "another")),
        )
        // The trail also declares urn:cap:llm:use:*, so its probe holds a model grant: the
        // kernel's floor admits it, and the module's own corpus rule is what refuses it.
        .enforced_under(trail().capability(with_model(corpus_reader(&scratch, "another"))))
        .enforced_under(
            Fixture::new(ikigai_knowledge::SOURCE_ID, Verb::Source)
                .binding("name", "example")
                .capability(reader(&scratch, "another")),
        )
        .fixture(prompt(None))
        .enforced_under(prompt(Some(drafting("another"))))
        .fixture(ontology())
        .fixture(drafted())
        .enforced_under(drafted().capability(drafting("another")))
        .fixture(judged().capability(person()))
        .fixture(accept())
        .run_blocking(&kernel);
    eprintln!("{report}");
    report.assert_clean_with(&Expected::new().walked(OWN));
    // Exactly six actions are unprobed, each by one check. BODIES for the trail and the
    // draft: each is live by decision (a model drafts it), so two independent calls cannot be
    // compared byte for byte; and for the verdict, read live from the host's store, which has
    // no golden thread. OUTPUTS for the document: a declared pass-through whose face is the target's,
    // which the walk cannot resolve from a binding; `tests/document.rs` holds the served
    // type to the target's. OUTPUTS for the revision's Sink, which archives a revision: it
    // takes no `content` (it writes the document's own text), so the walk never fires it;
    // `tests/revision.rs` fires it and reads what it serves. OUTPUTS for ingest's Sink, which
    // writes the store and takes no `content` either; `tests/lift.rs` fires it and reads the
    // counts it answers and the graph it wrote. Every other endpoint is observed
    // by every check.
    let unprobed: Vec<(String, ikigai_conformance::Check)> = report
        .unprobed
        .iter()
        .map(|u| (u.endpoint.clone(), u.check))
        .collect();
    assert_eq!(
        unprobed,
        [
            (
                ikigai_knowledge::TRAIL_ID.to_string(),
                ikigai_conformance::Check::Bodies
            ),
            (
                ikigai_knowledge::DOCUMENT_ID.to_string(),
                ikigai_conformance::Check::Outputs
            ),
            (
                ikigai_knowledge::INGEST_ID.to_string(),
                ikigai_conformance::Check::Outputs
            ),
            (
                ikigai_knowledge::REVISION_ID.to_string(),
                ikigai_conformance::Check::Outputs
            ),
            (
                ikigai_knowledge::DRAFT_ID.to_string(),
                ikigai_conformance::Check::Bodies
            ),
            (
                ikigai_knowledge::VERDICT_ID.to_string(),
                ikigai_conformance::Check::Bodies
            ),
        ],
        "{report}"
    );
    assert_eq!(
        report
            .checks
            .skipped()
            .map(|c| c.to_string())
            .collect::<Vec<_>>(),
        Vec::<String>::new(),
        "every check runs: {report}"
    );
}
