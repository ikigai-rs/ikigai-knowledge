//! A corpus whose graphs live in a PEER host's store (ledger #4803, a design spike): two
//! kernels in one test process, the peer serving its store over QUIC under a read grant and
//! the host mounting it. What these tests pin is what `docs/design/corpus-over-a-peer.md`
//! reports, so the note cannot drift from the code it describes:
//!
//! - which store a corpus means today: whatever answers `urn:iki:store:*` FIRST in the host's
//!   kernel. An alias mount leaves the corpus on the local store; an override mount replaces
//!   the local store whole, for every corpus at once.
//! - authority across the hop: the peer clamps every call to the grant it minted for the
//!   host, so even a root caller here reads only the graphs the peer granted.
//! - freshness: a write on the peer is read at once, because the host caches nothing a
//!   mount answered; a write on the local store cuts the cached answer by its thread.
//! - cost: a graph list and a neighborhood over a local store and over the peer, printed
//!   (`cargo test --test peer -- --nocapture`), never asserted, since a timing is not a fact
//!   about the code.

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use ikigai_core::{Capability, Error, Fallback, Kernel, Request, Space, Verb};
use ikigai_knowledge::{corpus_scope, source_scope, GRAPH_PREFIX, NEIGHBORHOOD_PREFIX};
use ikigai_quic::{bind, connect_with, generate, serve_bounded_on, Identity, Minter, Session};
use ikigai_resolve::MountedRemote;
use ikigai_store::cap_read_graph;

/// A graph the peer's store gains AFTER the host has read the corpus once.
const LATE: &str = "urn:iki:ledger:graph:late";

/// The ledger source, with [`LATE`] declared beside the seeded graphs.
const PEER_SOURCE: &str = "@prefix dcterms: <http://purl.org/dc/terms/> .

<> dcterms:title \"The work ledger\" ;
   dcterms:hasPart <urn:iki:ledger:graph:default>, <urn:iki:ledger:graph:acme>,
                   <urn:iki:ledger:graph:late> .
";

/// The wall clock, for the measurements only.
#[allow(clippy::disallowed_methods)] // native-only test: the ban is for code that runs on wasm
fn now() -> Instant {
    Instant::now()
}

/// Serve `store` from a kernel of its own over QUIC on localhost, minting every connection
/// the session `grant`, and connect one client: the peer host and the host's mount of it.
fn peer(store: ikigai_store::DurableStore, grant: Capability) -> Arc<ikigai_quic::QuicResolver> {
    let kernel = Kernel::new(Arc::new(ikigai_store::space(store)));
    let server_id = generate();
    let client_id = generate();
    let socket = bind("127.0.0.1:0".parse().expect("an address")).expect("a UDP socket");
    let addr = socket.local_addr().expect("its address");
    let client_cert = client_id.cert_pem.clone();
    let (cert_pem, key_pem) = (server_id.cert_pem.clone(), server_id.key_pem.clone());
    let minter: Minter = Arc::new(move |_| {
        Some(Session {
            capability: grant.clone(),
            file_segment: String::new(),
            principal: None,
        })
    });
    std::thread::spawn(move || {
        let identity = Identity { cert_pem, key_pem };
        let _ = serve_bounded_on(
            kernel,
            socket,
            &identity,
            &[client_cert],
            minter,
            Duration::from_secs(300),
            None,
        );
    });
    Arc::new(
        connect_with(
            addr,
            &client_id,
            &server_id.cert_pem,
            Duration::from_secs(300),
        )
        .expect("the host connects to its peer"),
    )
}

/// How the host mounts its peer.
#[derive(Clone, Copy, PartialEq)]
enum Mount {
    /// An override of `urn:iki:store:`, composed FIRST, as a host composes an override.
    Override,
    /// The same override with the mount's contract memo off (`contract_ttl(ZERO)`): every
    /// read pays the `Meta` round trip that a read more than `CONTRACT_TTL` (5 s) after the
    /// last one pays on a real host.
    OverrideMemoOff,
    /// A first-segment alias at `urn:peer:`, composed LAST, as a host composes an alias.
    Alias,
}

/// The host: the module, the file mount, and its own `local` store, with the peer mounted
/// as `how` says.
fn host(
    scratch: &Scratch,
    local: Option<ikigai_store::DurableStore>,
    peer: Arc<ikigai_quic::QuicResolver>,
    how: Mount,
) -> Kernel {
    let mut spaces: Vec<Arc<dyn Space>> = Vec::new();
    if how != Mount::Alias {
        let mut mount = MountedRemote::overriding(peer.clone(), "urn:iki:store:", "quic://peer");
        if how == Mount::OverrideMemoOff {
            mount = mount.contract_ttl(Duration::ZERO);
        }
        spaces.push(Arc::new(mount));
    }
    spaces.push(Arc::new(ikigai_knowledge::space()));
    spaces.push(Arc::new(mount(scratch)));
    if let Some(store) = local {
        spaces.push(Arc::new(ikigai_store::space(store)));
    }
    if how == Mount::Alias {
        spaces.push(Arc::new(MountedRemote::new(
            peer,
            "urn:peer:",
            "quic://peer",
        )));
    }
    Kernel::new(Arc::new(Fallback::new(spaces)))
}

fn setup(tag: &str) -> Scratch {
    let scratch = Scratch::new(tag);
    scratch.declare("ledger", PEER_SOURCE);
    scratch.declare_corpus("work", WORK);
    scratch
}

/// The caller's grants here: the corpus, the source, the files and the store graphs named.
fn grants(scratch: &Scratch, graphs: &[&str]) -> Capability {
    let mut scopes = vec![
        corpus_scope("work"),
        source_scope("ledger"),
        format!("urn:cap:fs:read:{}", scratch.knowledge().display()),
    ];
    scopes.extend(graphs.iter().map(|g| cap_read_graph(g)));
    Capability::scoped(scopes)
}

fn graphs_request() -> Request {
    request(Verb::Source, &format!("{GRAPH_PREFIX}work"), &[])
}

fn graphs(kernel: &Kernel, cap: &Capability) -> Result<String, Error> {
    issue(kernel, graphs_request(), cap).map(|r| text(&r))
}

fn neighborhood_request(nodes: &str) -> Request {
    let iri = format!("{NEIGHBORHOOD_PREFIX}{ITEM1}:depth:2");
    let args = [
        ("corpus", "work"),
        ("nodes", nodes),
        ("as", "application/n-triples"),
    ];
    request(Verb::Source, &iri, &args)
}

fn neighborhood(kernel: &Kernel, nodes: &str, cap: &Capability) -> Result<String, Error> {
    issue(kernel, neighborhood_request(nodes), cap).map(|r| text(&r))
}

/// A store holding only `graph`, with one statement in it, written by its own kernel.
fn store_of(graph: &str) -> ikigai_store::DurableStore {
    let store = ikigai_store::DurableStore::in_memory().expect("an in-memory store");
    let kernel = Kernel::new(Arc::new(ikigai_store::space(store.clone())));
    let quad = format!("<{ITEM3}> <http://purl.org/dc/terms/title> \"late\" <{graph}> .\n");
    issue(
        &kernel,
        request(
            Verb::Sink,
            "urn:iki:store:load",
            &[("content", &quad), ("format", "application/n-quads")],
        ),
        &Capability::root(),
    )
    .expect("writing the store");
    drop(kernel);
    store
}

// ------------------------------------------------------------------ which store

#[test]
fn beside_an_aliased_peer_a_corpus_reads_the_local_store_only() {
    let s = setup("peer-alias");
    // The host's own store holds `acme`; the peer's holds the seeded `default` and `acme`.
    let resolver = peer(seeded_store(), Capability::root());
    let kernel = host(&s, Some(store_of(ACME)), resolver, Mount::Alias);
    // The corpus asks `urn:iki:store:graphs`, which the local store answers: the peer's
    // `default` is not in it, though the peer holds it and the caller may read it.
    assert_eq!(
        graphs(&kernel, &Capability::root()).unwrap(),
        format!("{ACME}\n")
    );
    // Paired: the peer IS reachable, under the alias names, which no corpus asks for.
    let listed = issue(
        &kernel,
        request(Verb::Source, "urn:peer:iki:store:graphs", &[]),
        &Capability::root(),
    )
    .map(|r| text(&r))
    .unwrap();
    assert!(listed.contains(DEFAULT), "{listed}");
}

#[test]
fn an_override_mount_replaces_the_local_store_for_every_corpus() {
    let s = setup("peer-override");
    let resolver = peer(seeded_store(), Capability::root());
    // The host's own store holds only LATE: an override hides it whole.
    let kernel = host(&s, Some(store_of(LATE)), resolver, Mount::Override);
    assert_eq!(
        graphs(&kernel, &Capability::root()).unwrap(),
        format!("{ACME}\n{DEFAULT}\n")
    );
}

#[test]
fn the_peer_grant_narrows_even_a_root_caller_here() {
    let s = setup("peer-narrow");
    // The peer grants this host one graph.
    let resolver = peer(
        seeded_store(),
        Capability::scoped([cap_read_graph(DEFAULT)]),
    );
    let kernel = host(&s, None, resolver, Mount::Override);
    assert_eq!(
        graphs(&kernel, &Capability::root()).unwrap(),
        format!("{DEFAULT}\n")
    );
    // A caller here granted only `acme`: the peer clamps its grants to the ceiling, which
    // keeps none, so the store's floor refuses the enumeration. Locally the same caller
    // would list `acme`; across the hop it is `Denied`, naming the family and no graph.
    let refused = graphs(&kernel, &grants(&s, &[ACME])).unwrap_err();
    assert!(matches!(refused, Error::Denied(_)), "{refused:?}");
    assert!(!refused.to_string().contains(ACME), "{refused}");
    // Paired: the caller granted `default` reads it, with its statements.
    let got = neighborhood(&kernel, "100", &grants(&s, &[DEFAULT])).unwrap();
    assert!(got.contains(ITEM2), "{got}");
}

// ------------------------------------------------------------------ freshness

#[test]
fn a_write_on_the_peer_is_read_at_once_because_the_host_caches_nothing_of_it() {
    let s = setup("peer-fresh");
    let resolver = peer(seeded_store(), Capability::root());
    let kernel = host(&s, None, resolver, Mount::Override);
    let before = graphs(&kernel, &Capability::root()).unwrap();
    assert_eq!(before, format!("{ACME}\n{DEFAULT}\n"));
    // Nothing a mount answered is held here, so neither is the list built on it.
    assert!(!kernel.is_cached(&graphs_request(), &Capability::root()));
    // A write on the peer, by the peer's own kernel (the one writer of its path): the
    // override mount forwards this Sink there unchanged.
    let quad = format!("<{ITEM3}> <http://purl.org/dc/terms/title> \"late\" <{LATE}> .\n");
    issue(
        &kernel,
        request(
            Verb::Sink,
            "urn:iki:store:load",
            &[("content", &quad), ("format", "application/n-quads")],
        ),
        &Capability::root(),
    )
    .expect("writing the peer's store");
    // The next read here has it: not because a thread crossed the hop (none does), but
    // because a mounted reply is never cached on this side, so neither is the list.
    assert_eq!(
        graphs(&kernel, &Capability::root()).unwrap(),
        format!("{ACME}\n{DEFAULT}\n{LATE}\n")
    );
}

#[test]
fn a_write_on_the_local_store_cuts_what_the_host_cached() {
    let s = setup("local-fresh");
    let store = seeded_store();
    let kernel = kernel_with_store(&s, store.clone());
    let before = graphs(&kernel, &Capability::root()).unwrap();
    assert_eq!(before, format!("{ACME}\n{DEFAULT}\n"));
    // Held BEFORE the write, so the read after it shows the write cut it.
    assert!(kernel.is_cached(&graphs_request(), &Capability::root()));
    // Written through the SAME kernel, as the one writer of the path would.
    let quad = format!("<{ITEM3}> <http://purl.org/dc/terms/title> \"late\" <{LATE}> .\n");
    issue(
        &kernel,
        request(
            Verb::Sink,
            "urn:iki:store:load",
            &[("content", &quad), ("format", "application/n-quads")],
        ),
        &Capability::root(),
    )
    .expect("writing the store");
    assert!(!kernel.is_cached(&graphs_request(), &Capability::root()));
    assert_eq!(
        graphs(&kernel, &Capability::root()).unwrap(),
        format!("{ACME}\n{DEFAULT}\n{LATE}\n")
    );
}

// ------------------------------------------------------------------ cost

/// One sample of the first graph list (in whatever process state the call finds), then the
/// median of `runs` repeats of it; the median of `runs` neighborhoods each with its own
/// `nodes=` (so each is a NEW answer for the endpoint); and the median of `runs` repeats of
/// one. After the repeats it ASSERTS whether the host holds the answer: `cached` for a local
/// store, never across the hop.
fn measure(label: &str, kernel: &Kernel, cap: &Capability, runs: usize, cached: bool) {
    let median = |mut d: Vec<Duration>| {
        d.sort();
        d[d.len() / 2]
    };
    let start = now();
    graphs(kernel, cap).unwrap();
    let first_list = start.elapsed();
    let warm_list = median(
        (0..runs)
            .map(|_| {
                let start = now();
                graphs(kernel, cap).unwrap();
                start.elapsed()
            })
            .collect(),
    );
    assert_eq!(kernel.is_cached(&graphs_request(), cap), cached, "{label}");
    let new_hood = median(
        (0..runs)
            .map(|i| {
                let start = now();
                let got = neighborhood(kernel, &(100 + i).to_string(), cap).unwrap();
                assert!(got.contains(ITEM2), "{got}");
                start.elapsed()
            })
            .collect(),
    );
    let warm_hood = median(
        (0..runs)
            .map(|_| {
                let start = now();
                neighborhood(kernel, "100", cap).unwrap();
                start.elapsed()
            })
            .collect(),
    );
    assert_eq!(
        kernel.is_cached(&neighborhood_request("100"), cap),
        cached,
        "{label}"
    );
    eprintln!(
        "measure {label}: graph list first {first_list:?} (one sample), repeated {warm_list:?}; \
         neighborhood depth 2 new {new_hood:?}, repeated {warm_hood:?} (median of {runs})"
    );
}

/// The store's own graph list, read by its store name `iri` through `kernel`: the median of
/// `runs` calls. For the alias mount, which no corpus read reaches today.
fn measure_store_list(label: &str, kernel: &Kernel, iri: &str, runs: usize) {
    let mut d: Vec<Duration> = (0..runs)
        .map(|_| {
            let start = now();
            let listed = issue(kernel, request(Verb::Source, iri, &[]), &Capability::root())
                .map(|r| text(&r))
                .unwrap();
            assert!(listed.contains(DEFAULT), "{listed}");
            start.elapsed()
        })
        .collect();
    d.sort();
    eprintln!(
        "measure {label}: {iri} {:?} (median of {runs})",
        d[d.len() / 2]
    );
}

#[test]
fn measure_a_corpus_over_a_local_store_and_over_a_peer() {
    let runs = 25;
    let s = setup("measure");
    let cap = grants(&s, &[DEFAULT, ACME]);
    let local = kernel_with_store(&s, seeded_store());
    measure("local", &local, &cap, runs, true);
    let remote = host(
        &s,
        None,
        peer(seeded_store(), Capability::root()),
        Mount::Override,
    );
    measure("peer, override", &remote, &cap, runs, false);
    let cold = host(
        &s,
        None,
        peer(seeded_store(), Capability::root()),
        Mount::OverrideMemoOff,
    );
    measure(
        "peer, override, contract memo off",
        &cold,
        &cap,
        runs,
        false,
    );
    // Both answered the same thing.
    assert_eq!(
        neighborhood(&local, "100", &cap).unwrap(),
        neighborhood(&remote, "100", &cap).unwrap()
    );
    // The store's list itself, local and through each mount kind.
    measure_store_list("local store", &local, "urn:iki:store:graphs", runs);
    measure_store_list("override", &remote, "urn:iki:store:graphs", runs);
    let aliased = host(
        &s,
        None,
        peer(seeded_store(), Capability::root()),
        Mount::Alias,
    );
    measure_store_list("alias", &aliased, "urn:peer:iki:store:graphs", runs);
}
