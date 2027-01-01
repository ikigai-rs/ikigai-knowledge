//! Documents as sources: a chunking rule, a document's passages under it and one passage, each
//! read through the kernel and cached under the threads of what it read, so a changed file
//! re-derives only its own passages.

mod common;

use common::*;
use ikigai_core::{Capability, Error, Iri, Kernel, Request, Verb};

const RULE: &str = "@prefix knowledge: <https://ikigai-rs.dev/ns/knowledge#> .
<> knowledge:maxCharacters 40 .
";

const A: &str = "# Alpha\n\nThe first file says one thing.\n\nAnd then a second paragraph.\n";
const B: &str = "# Beta\n\nThe second file says another.\n";

fn write(scratch: &Scratch, path: &str, text: &str) {
    let file = scratch.knowledge().join(path);
    std::fs::create_dir_all(file.parent().expect("a parent")).expect("the directory");
    std::fs::write(file, text).expect("write the file");
}

fn doc(path: &str) -> String {
    format!("{}{path}", ikigai_knowledge::FILE_PREFIX)
}

fn get(iri: &str) -> Request {
    Request::new(
        Verb::Source,
        Iri::parse(iri.to_string()).expect("a valid IRI"),
    )
}

fn chunks(path: &str, rule: &str) -> Request {
    get(&format!(
        "{}{}:chunking:{rule}",
        ikigai_knowledge::CHUNK_PREFIX,
        doc(path)
    ))
}

fn home() -> Scratch {
    let scratch = Scratch::new("passage");
    write(&scratch, "chunking/prose.ttl", RULE);
    write(&scratch, "docs/a.md", A);
    write(&scratch, "docs/b.md", B);
    scratch
}

/// The caller a host would hold: the rule's grant and the file read.
fn caller(scratch: &Scratch) -> Capability {
    Capability::scoped([
        ikigai_knowledge::chunking_scope("prose"),
        format!("urn:cap:fs:read:{}", scratch.knowledge().display()),
    ])
}

fn lines(kernel: &Kernel, request: Request, cap: &Capability) -> Vec<String> {
    text(&issue(kernel, request, cap).expect("an answer"))
        .lines()
        .map(str::to_string)
        .collect()
}

#[test]
fn the_rule_is_a_resource_read_by_name() {
    let scratch = home();
    let kernel = kernel(&scratch);
    let rule = get("urn:knowledge:chunking:name:prose");
    assert_eq!(
        text(&issue(&kernel, rule, &caller(&scratch)).expect("the rule")),
        "chunking prose: paragraphs packed into passages of at most 40 characters\n"
    );
}

#[test]
fn a_document_is_cut_into_passages_by_the_rule_and_each_passage_is_its_text() {
    let scratch = home();
    let kernel = kernel(&scratch);
    let cap = caller(&scratch);
    let names = lines(&kernel, chunks("docs/a.md", "prose"), &cap);
    let a = doc("docs/a.md");
    assert_eq!(
        names,
        [
            ikigai_knowledge::passage_iri(&a, 0, 39),
            ikigai_knowledge::passage_iri(&a, 41, 69),
        ]
    );
    // Each name is a passage the kernel serves: the document's characters in that range.
    let first = issue(&kernel, get(&names[0]), &cap).expect("the first passage");
    assert_eq!(first.repr_type.media_type, "text/plain");
    assert_eq!(text(&first), "# Alpha\n\nThe first file says one thing.");
    let second = issue(&kernel, get(&names[1]), &cap).expect("the second passage");
    assert_eq!(text(&second), "And then a second paragraph.");
}

#[test]
fn a_changed_file_re_derives_only_its_own_passages() {
    let scratch = home();
    let kernel = kernel(&scratch);
    let cap = caller(&scratch);
    let a = doc("docs/a.md");
    let b = doc("docs/b.md");
    let before_a = lines(&kernel, chunks("docs/a.md", "prose"), &cap);
    let before_b = lines(&kernel, chunks("docs/b.md", "prose"), &cap);
    let passage_b = get(&before_b[0]);
    issue(&kernel, passage_b.clone(), &cap).expect("b's passage");
    let passage_a = get(&before_a[0]);
    issue(&kernel, passage_a.clone(), &cap).expect("a's passage");
    for request in [
        chunks("docs/a.md", "prose"),
        chunks("docs/b.md", "prose"),
        passage_a.clone(),
        passage_b.clone(),
    ] {
        assert!(kernel.is_cached(&request, &cap), "{}", request.target);
    }

    // One file changes, and its thread is cut, as a host's watcher over the mount cuts it.
    write(&scratch, "docs/a.md", "# Alpha\n\nRewritten.\n");
    kernel.cut(a.as_str());

    // Only a's answers are gone; b's stay cached.
    assert!(!kernel.is_cached(&chunks("docs/a.md", "prose"), &cap));
    assert!(!kernel.is_cached(&passage_a, &cap));
    assert!(kernel.is_cached(&chunks("docs/b.md", "prose"), &cap));
    assert!(kernel.is_cached(&passage_b, &cap));

    // a re-derives from its new text; b answers as before, from the cache.
    assert_eq!(
        lines(&kernel, chunks("docs/a.md", "prose"), &cap),
        [ikigai_knowledge::passage_iri(&a, 0, 19)]
    );
    assert_eq!(lines(&kernel, chunks("docs/b.md", "prose"), &cap), before_b);
    assert_eq!(before_b, [ikigai_knowledge::passage_iri(&b, 0, 37)]);
}

#[test]
fn a_changed_rule_re_derives_every_document_under_it() {
    let scratch = home();
    let kernel = kernel(&scratch);
    let cap = caller(&scratch);
    lines(&kernel, chunks("docs/a.md", "prose"), &cap);
    lines(&kernel, chunks("docs/b.md", "prose"), &cap);
    write(
        &scratch,
        "chunking/prose.ttl",
        "<> <https://ikigai-rs.dev/ns/knowledge#maxCharacters> 1000 .\n",
    );
    kernel.cut(doc("chunking/prose.ttl").as_str());
    assert!(!kernel.is_cached(&chunks("docs/a.md", "prose"), &cap));
    assert!(!kernel.is_cached(&chunks("docs/b.md", "prose"), &cap));
    assert_eq!(
        lines(&kernel, chunks("docs/a.md", "prose"), &cap),
        [ikigai_knowledge::passage_iri(&doc("docs/a.md"), 0, 69)]
    );
}

#[test]
fn a_caller_without_the_rule_grant_is_denied() {
    let scratch = home();
    let kernel = kernel(&scratch);
    let other = Capability::scoped([
        ikigai_knowledge::chunking_scope("another"),
        format!("urn:cap:fs:read:{}", scratch.knowledge().display()),
    ]);
    match issue(&kernel, chunks("docs/a.md", "prose"), &other) {
        Err(Error::Denied(why)) => assert!(
            why.contains("urn:cap:knowledge:read:chunking:name:prose"),
            "{why}"
        ),
        other => panic!("expected Denied, got {other:?}"),
    }
}

#[test]
fn refusals_name_what_was_wrong() {
    let scratch = home();
    let kernel = kernel(&scratch);
    let cap = caller(&scratch);
    // A document outside the knowledge mount.
    let outside = get("urn:knowledge:chunk:document:urn:file:etc/passwd:chunking:prose");
    assert!(matches!(
        issue(&kernel, outside, &cap),
        Err(Error::InvalidArgument { name, .. }) if name == "d"
    ));
    // A path that climbs out.
    let climb = chunks("../secret.md", "prose");
    assert!(matches!(
        issue(&kernel, climb, &cap),
        Err(Error::InvalidArgument { name, .. }) if name == "d"
    ));
    // A range past the text.
    let past = get(&ikigai_knowledge::passage_iri(&doc("docs/b.md"), 0, 500));
    match issue(&kernel, past, &cap) {
        Err(Error::NotFound(why)) => assert!(why.contains("38 characters"), "{why}"),
        other => panic!("expected NotFound, got {other:?}"),
    }
    // An empty range.
    let empty = get(&ikigai_knowledge::passage_iri(&doc("docs/b.md"), 5, 5));
    assert!(matches!(
        issue(&kernel, empty, &cap),
        Err(Error::InvalidArgument { name, .. }) if name == "end"
    ));
    // A document that is not there.
    match issue(&kernel, chunks("docs/absent.md", "prose"), &cap) {
        Err(Error::NotFound(why)) => assert!(why.contains("docs/absent.md"), "{why}"),
        other => panic!("expected NotFound, got {other:?}"),
    }
}

/// A host's file mount that serves any path, as the crate allows: `ikigai-fs` refuses a `:` in
/// a path, but which module answers at the file template is the host's choice.
fn kernel_over_any_path() -> Kernel {
    use ikigai_core::{
        Description, EndpointSpace, Fallback, FnEndpoint, ReprType, Representation, Space,
        UriTemplate,
    };
    use std::sync::Arc;
    let file = FnEndpoint::new("file", |inv| {
        let body = match inv.bindings.get("path") {
            Some("chunking/prose.ttl") => RULE,
            _ => "abcdefghij\n",
        };
        Ok(Representation::new(
            ReprType::new("text/plain"),
            body.as_bytes().to_vec(),
        ))
    })
    .with_description(
        Description::new("file")
            .verb(Verb::Source)
            .output("text/plain"),
    );
    let mount = EndpointSpace::new().bind(
        UriTemplate::parse(ikigai_knowledge::FILE_TEMPLATE).unwrap(),
        file,
    );
    let spaces: Vec<Arc<dyn Space>> = vec![Arc::new(ikigai_knowledge::space()), Arc::new(mount)];
    Kernel::new(Arc::new(Fallback::new(spaces)))
}

#[test]
fn a_document_whose_passage_names_would_not_read_back_is_refused() {
    let kernel = kernel_over_any_path();
    let cap = Capability::root();
    // The mount serves an ordinary name, and every name the list gives reads back.
    let names = lines(&kernel, chunks("docs/x", "prose"), &cap);
    assert_eq!(
        names,
        [ikigai_knowledge::passage_iri(&doc("docs/x"), 0, 10)]
    );
    for path in ["docs/x:range:0-3", "docs/x:range"] {
        match issue(&kernel, chunks(path, "prose"), &cap) {
            Err(Error::InvalidArgument { name, detail }) => {
                assert_eq!(name, "d", "{path}: {detail}");
                assert!(detail.contains("rename the file"), "{detail}");
            }
            Ok(list) => {
                let listed: Vec<_> = text(&list)
                    .lines()
                    .map(|name| {
                        (
                            name.to_string(),
                            issue(&kernel, get(name), &cap).map(|r| text(&r)),
                        )
                    })
                    .collect();
                panic!("{path}: a list whose names do not read back as its passages: {listed:?}");
            }
            Err(other) => panic!("{path}: expected InvalidArgument naming d, got {other:?}"),
        }
    }
}

#[test]
fn plain_passage_keeps_its_bytes_and_document_dependency() {
    let scratch = home();
    let kernel = kernel(&scratch);
    let cap = caller(&scratch);
    let request = get(&ikigai_knowledge::passage_iri(&doc("docs/a.md"), 0, 7));
    let answer = issue(&kernel, request.clone(), &cap).unwrap();
    assert_eq!(answer.bytes.as_slice(), b"# Alpha");
    let mut threads: Vec<&str> = answer.threads().iter().map(|t| t.as_str()).collect();
    threads.sort_unstable();
    assert_eq!(
        threads,
        ["urn:knowledge:file:path:docs/a.md", request.target.as_str()]
    );
    assert!(kernel.is_cached(&request, &cap));
    kernel.cut(doc("source/unrelated.ttl").as_str());
    assert!(kernel.is_cached(&request, &cap));
    kernel.cut(doc("docs/a.md").as_str());
    assert!(!kernel.is_cached(&request, &cap));
}

#[test]
fn passage_graph_face_exists() {
    let scratch = home();
    let kernel = kernel(&scratch);
    let name = ikigai_knowledge::passage_iri(&doc("docs/a.md"), 0, 7);
    let answer = issue(
        &kernel,
        request(Verb::Source, &name, &[("as", "text/turtle")]),
        &caller(&scratch),
    )
    .unwrap();
    assert_eq!(answer.repr_type.media_type, "text/turtle");
}

const BASE: &str = "@prefix k: <https://ikigai-rs.dev/ns/knowledge#> .\n@prefix d: <http://purl.org/dc/terms/> .\n<> k:documentBase <urn:knowledge:file:path:docs/> ";
const LICENSE: &str = "http://purl.org/dc/terms/license";
const RIGHTS: &str = "http://purl.org/dc/terms/rights";

fn graph(kernel: &Kernel, name: &str, cap: &Capability, media: &str) -> Vec<oxrdf::Triple> {
    let answer = issue(kernel, request(Verb::Source, name, &[("as", media)]), cap).unwrap();
    assert_eq!(answer.repr_type.media_type, media);
    if media == "text/turtle" {
        oxttl::TurtleParser::new()
            .for_slice(&answer.bytes)
            .map(Result::unwrap)
            .collect()
    } else {
        oxttl::NTriplesParser::new()
            .for_slice(&answer.bytes)
            .map(Result::unwrap)
            .collect()
    }
}

fn alias_passage() -> String {
    ikigai_knowledge::passage_iri(&ikigai_knowledge::document_iri("docs", "a.md"), 0, 7)
}

#[test]
fn graph_carries_the_source_terms_and_named_cited_range() {
    use oxrdf::{Literal, NamedNode, Triple};
    let scratch = home();
    scratch.declare("docs", &format!("{BASE}; d:license <https://example.org/license>; d:rights \"Crédit\"@fr, \"Credit\"@en ."));
    let kernel = kernel(&scratch);
    let name = alias_passage();
    let cap = reader(&scratch, "docs");
    let triples = graph(&kernel, &name, &cap, "text/turtle");
    let nt = graph(&kernel, &name, &cap, "application/n-triples");
    assert_eq!(
        triples.iter().collect::<std::collections::HashSet<_>>(),
        nt.iter().collect()
    );
    let n = |s: &str| NamedNode::new(s).unwrap();
    let p = n(&name);
    for t in [
        Triple::new(p.clone(), n(LICENSE), n("https://example.org/license")),
        Triple::new(
            p.clone(),
            n(RIGHTS),
            Literal::new_language_tagged_literal("Crédit", "fr").unwrap(),
        ),
        Triple::new(
            p.clone(),
            n(RIGHTS),
            Literal::new_language_tagged_literal("Credit", "en").unwrap(),
        ),
        Triple::new(
            p.clone(),
            n("http://www.w3.org/ns/oa#hasSource"),
            n(&ikigai_knowledge::document_iri("docs", "a.md")),
        ),
        Triple::new(
            n(&ikigai_knowledge::document_iri("docs", "a.md")),
            n("http://purl.org/dc/terms/source"),
            n("urn:knowledge:source:name:docs"),
        ),
        Triple::new(
            n(&format!("{name}#quote")),
            n("http://www.w3.org/ns/oa#exact"),
            Literal::new_simple_literal("# Alpha"),
        ),
        Triple::new(
            p.clone(),
            n("http://www.w3.org/ns/oa#hasSelector"),
            n(&format!("{name}#position")),
        ),
        Triple::new(
            n(&format!("{name}#position")),
            n("http://www.w3.org/ns/oa#start"),
            Literal::new_typed_literal(
                "0",
                n("http://www.w3.org/2001/XMLSchema#nonNegativeInteger"),
            ),
        ),
        Triple::new(
            n(&format!("{name}#position")),
            n("http://www.w3.org/ns/oa#end"),
            Literal::new_typed_literal(
                "7",
                n("http://www.w3.org/2001/XMLSchema#nonNegativeInteger"),
            ),
        ),
    ] {
        assert!(triples.contains(&t), "missing {t}");
    }
    assert!(triples.iter().all(
        |t| !matches!(t.subject, oxrdf::NamedOrBlankNode::BlankNode(_))
            && !matches!(t.object, oxrdf::Term::BlankNode(_))
    ));
}

#[test]
fn absent_terms_stay_absent_for_alias_and_plain_document() {
    let scratch = home();
    scratch.declare("docs", &format!("{BASE}."));
    let kernel = kernel(&scratch);
    let cap = reader(&scratch, "docs");
    for name in [
        alias_passage(),
        ikigai_knowledge::passage_iri(&doc("docs/a.md"), 0, 7),
    ] {
        let triples = graph(&kernel, &name, &cap, "text/turtle");
        assert!(!triples
            .iter()
            .any(|t| [LICENSE, RIGHTS].contains(&t.predicate.as_str())));
    }
}

#[test]
fn bad_source_terms_are_refused_naming_file_and_term() {
    let scratch = home();
    let kernel = kernel(&scratch);
    let cap = reader(&scratch, "docs");
    for (terms, term) in [
        ("d:license <urn:license:one>, <urn:license:two>", "license"),
        ("d:license \"not an IRI\"", "license"),
        ("d:rights 42", "rights"),
    ] {
        scratch.declare("docs", &format!("{BASE}; {terms}."));
        kernel.cut(doc("source/docs.ttl").as_str());
        match issue(
            &kernel,
            request(Verb::Source, &alias_passage(), &[("as", "text/turtle")]),
            &cap,
        ) {
            Err(Error::Endpoint(why)) => {
                assert!(why.contains("knowledge/source/docs.ttl"), "{why}");
                assert!(why.contains(term), "{why}");
            }
            other => panic!("expected refusal, got {other:?}"),
        }
    }
}

/// Dublin Core recommends an IRI here, so one is carried as it stands beside a credit line.
#[test]
fn a_rights_statement_may_be_an_iri() {
    let scratch = home();
    scratch.declare(
        "docs",
        &format!("{BASE}; d:rights <https://example.org/rights>, \"Credit\" ."),
    );
    let triples = graph(
        &kernel(&scratch),
        &alias_passage(),
        &reader(&scratch, "docs"),
        "text/turtle",
    );
    let mut rights: Vec<String> = triples
        .iter()
        .filter(|t| t.predicate.as_str() == RIGHTS)
        .map(|t| t.object.to_string())
        .collect();
    rights.sort_unstable();
    assert_eq!(rights, ["\"Credit\"", "<https://example.org/rights>"]);
}

/// Terms a passage's graph refuses leave everything that does not use them as it was: the
/// declaration's own answer and the document's structure, as an older release read them.
#[test]
fn terms_a_graph_refuses_do_not_stop_what_does_not_use_them() {
    let scratch = home();
    scratch.declare(
        "docs",
        &format!("{BASE}; d:rights 42; d:license \"ours\", \"theirs\" ."),
    );
    let kernel = kernel(&scratch);
    let cap = reader(&scratch, "docs");
    assert_eq!(
        text(&issue(&kernel, get(&alias_passage()), &cap).unwrap()),
        "# Alpha"
    );
    let structure = format!(
        "urn:knowledge:structure:document:{}",
        ikigai_knowledge::document_iri("docs", "a.md")
    );
    // This document has no lift, so its structure is refused, for that reason and no other.
    let why = format!("{:?}", issue(&kernel, get(&structure), &cap).unwrap_err());
    assert!(!why.contains(RIGHTS) && !why.contains(LICENSE), "{why}");
}

#[test]
fn credit_line_round_trips_special_characters() {
    let scratch = home();
    scratch.declare(
        "docs",
        &format!("{BASE}; d:rights \"Quote: \\\" < \\\\ \\nnext\" ."),
    );
    let triples = graph(
        &kernel(&scratch),
        &alias_passage(),
        &reader(&scratch, "docs"),
        "text/turtle",
    );
    let credit = triples
        .iter()
        .find(|t| t.predicate.as_str() == RIGHTS)
        .unwrap();
    assert_eq!(
        credit.object,
        oxrdf::Literal::new_simple_literal("Quote: \" < \\ \nnext").into()
    );
}

#[test]
fn editing_declaration_refreshes_graph_and_plain_alias_passage() {
    let scratch = home();
    scratch.declare("docs", &format!("{BASE}; d:license <urn:license:old>."));
    let kernel = kernel(&scratch);
    let cap = reader(&scratch, "docs");
    let name = alias_passage();
    let plain = get(&name);
    let graph_request = request(Verb::Source, &name, &[("as", "text/turtle")]);
    assert_eq!(
        text(&issue(&kernel, plain.clone(), &cap).unwrap()),
        "# Alpha"
    );
    assert!(graph(&kernel, &name, &cap, "text/turtle")
        .iter()
        .any(|t| t.object.to_string() == "<urn:license:old>"));
    assert!(kernel.is_cached(&plain, &cap));
    assert!(kernel.is_cached(&graph_request, &cap));
    scratch.declare("docs", &format!("{BASE}; d:license <urn:license:new>."));
    kernel.cut(doc("source/docs.ttl").as_str());
    assert!(!kernel.is_cached(&plain, &cap));
    assert!(!kernel.is_cached(&graph_request, &cap));
    assert_eq!(text(&issue(&kernel, plain, &cap).unwrap()), "# Alpha");
    assert!(graph(&kernel, &name, &cap, "text/turtle")
        .iter()
        .any(|t| t.object.to_string() == "<urn:license:new>"));
}

#[test]
fn graph_refuses_a_caller_without_the_declaration_file_grant() {
    let scratch = home();
    scratch.declare("docs", &format!("{BASE}; d:license <urn:license:one>."));
    let cap = Capability::scoped([
        ikigai_knowledge::source_scope("docs"),
        format!(
            "urn:cap:fs:read:{}",
            scratch.knowledge().join("docs").display()
        ),
    ]);
    let result = issue(
        &kernel(&scratch),
        request(Verb::Source, &alias_passage(), &[("as", "text/turtle")]),
        &cap,
    );
    match result {
        Err(Error::Denied(why)) => assert!(!why.is_empty(), "a refusal explains the missing grant"),
        other => panic!("expected Denied, got {other:?}"),
    }
}

#[test]
fn graph_reads_declaration_even_when_the_alias_is_independently_readable() {
    use ikigai_core::{
        Description, EndpointSpace, Fallback, FnEndpoint, ReprType, Representation, Space,
        UriTemplate,
    };
    use std::sync::Arc;
    let scratch = home();
    scratch.declare("docs", &format!("{BASE}; d:license <urn:license:one>."));
    let alias = ikigai_knowledge::document_iri("docs", "a.md");
    let stub = FnEndpoint::new("document-stub", |_| {
        Ok(Representation::new(
            ReprType::new("text/plain"),
            b"# Alpha".to_vec(),
        ))
    })
    .with_description(
        Description::new("document-stub")
            .verb(Verb::Source)
            .output("text/plain"),
    );
    let custom = EndpointSpace::new().bind(UriTemplate::parse(&alias).unwrap(), stub);
    let spaces: Vec<Arc<dyn Space>> = vec![
        Arc::new(custom),
        Arc::new(ikigai_knowledge::space()),
        Arc::new(mount(&scratch)),
    ];
    let kernel = Kernel::new(Arc::new(Fallback::new(spaces)));
    let cap = Capability::scoped([
        ikigai_knowledge::source_scope("docs"),
        format!(
            "urn:cap:fs:read:{}",
            scratch.knowledge().join("docs").display()
        ),
    ]);
    assert_eq!(
        text(&issue(&kernel, get(&alias_passage()), &cap).unwrap()),
        "# Alpha"
    );
    match issue(
        &kernel,
        request(Verb::Source, &alias_passage(), &[("as", "text/turtle")]),
        &cap,
    ) {
        Err(Error::Denied(why)) => assert!(!why.is_empty(), "a refusal explains the missing grant"),
        other => panic!("expected Denied, got {other:?}"),
    }
    let no_source =
        Capability::scoped([format!("urn:cap:fs:read:{}", scratch.knowledge().display())]);
    match issue(
        &kernel,
        request(Verb::Source, &alias_passage(), &[("as", "text/turtle")]),
        &no_source,
    ) {
        Err(Error::Denied(why)) => assert!(
            why.contains(&ikigai_knowledge::source_scope("docs")),
            "{why}"
        ),
        other => panic!("expected source grant refusal, got {other:?}"),
    }
}

#[test]
fn passage_description_lists_its_faces_and_unknown_face_is_refused() {
    let scratch = home();
    let kernel = kernel(&scratch);
    let name = ikigai_knowledge::passage_iri(&doc("docs/a.md"), 0, 7);
    let described = format!(
        "{:?}",
        kernel.describe(&Iri::parse(&name).unwrap()).unwrap()
    );
    for part in ["as", "text/plain", "text/turtle", "application/n-triples"] {
        assert!(described.contains(part), "missing {part}: {described}");
    }
    match issue(
        &kernel,
        request(Verb::Source, &name, &[("as", "image/png")]),
        &caller(&scratch),
    ) {
        Err(Error::InvalidArgument { name, detail }) => {
            assert_eq!(name, "as");
            for part in ["text/plain", "text/turtle", "application/n-triples"] {
                assert!(detail.contains(part), "{detail}");
            }
        }
        other => panic!("expected an as refusal, got {other:?}"),
    }
}

#[test]
fn plain_aliased_passage_keeps_its_bytes_and_dependencies() {
    let scratch = home();
    scratch.declare("docs", &format!("{BASE}."));
    let kernel = kernel(&scratch);
    let cap = reader(&scratch, "docs");
    let name = alias_passage();
    let answer = issue(&kernel, get(&name), &cap).unwrap();
    assert_eq!(answer.bytes.as_slice(), b"# Alpha");
    let mut threads: Vec<&str> = answer.threads().iter().map(|t| t.as_str()).collect();
    threads.sort_unstable();
    assert_eq!(
        threads,
        [
            "urn:knowledge:document:source:docs:id:a.md",
            "urn:knowledge:file:path:docs/a.md",
            "urn:knowledge:file:path:source/docs.ttl",
            name.as_str(),
        ]
    );
}
