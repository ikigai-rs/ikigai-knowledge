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
//! - cost: a graph list and a neighborhood over a local store and over the peer, with the
//!   mount's contract memo held and off, printed
//!   (`cargo test -p ikigai-knowledge-peer-tests --test peer -- --nocapture`),
//!   never asserted, since a timing is not a fact about the code. The wire calls the peer
//!   answers per read ARE asserted.
//! - failure: with the peer's door drained, a caller sees a typed `Timeout` or `Unavailable`
//!   and nothing of it is cached.

#[path = "../../../tests/common/mod.rs"]
mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use common::*;
use ikigai_core::{Capability, Error, Fallback, Kernel, Request, Resolution, Scope, Space, Verb};
use ikigai_knowledge::{corpus_scope, source_scope, GRAPH_PREFIX, NEIGHBORHOOD_PREFIX};
use ikigai_quic::{
    bind, connect_with, generate, serve_draining_on, Admission, Drain, Identity, Minter, Served,
    Session,
};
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

/// Counts the resolutions that reach the peer's store: one per wire call the peer answers,
/// whether a read (`Issue`) or a contract read (`Meta`), as the peer's space sees them.
struct Counting(Arc<dyn Space>, Arc<AtomicUsize>);

impl Space for Counting {
    fn resolve(&self, request: &Request, scope: &Scope) -> Resolution {
        self.1.fetch_add(1, Ordering::SeqCst);
        self.0.resolve(request, scope)
    }
    fn entries(&self) -> Option<Vec<ikigai_core::SpaceEntry>> {
        self.0.entries()
    }
}

/// A peer host: the client the host mounts, the count of resolutions the peer's space has
/// answered, the drain that stops it, and the thread serving it.
struct Peer {
    client: Arc<ikigai_quic::QuicResolver>,
    resolutions: Arc<AtomicUsize>,
    drain: Drain,
    served: std::thread::JoinHandle<std::io::Result<Served>>,
}

/// Serve `store` from a kernel of its own over QUIC on localhost, minting every connection
/// the session `grant`, and connect one client: the peer host and the host's mount of it.
/// The peer HAS a `Meta` renderer, as a real host's kernel does, so it answers a contract
/// read; without one it refuses every such read, a refusal is never memoized, and the mount
/// asks again on every resolution.
fn peer_host(store: ikigai_store::DurableStore, grant: Capability) -> Peer {
    let resolutions = Arc::new(AtomicUsize::new(0));
    let space = Counting(
        Arc::new(ikigai_store::space(store)),
        Arc::clone(&resolutions),
    );
    let kernel = Arc::new(Kernel::with_meta_renderer(
        Arc::new(space),
        Arc::new(ikigai_vocab::TurtleRenderer),
    ));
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
    let drain = Drain::new();
    let door = drain.clone();
    let served = std::thread::spawn(move || {
        let identity = Identity { cert_pem, key_pem };
        let pinned = [client_cert];
        serve_draining_on(
            kernel,
            socket,
            &identity,
            Admission::Pinned(&pinned),
            minter,
            Duration::from_secs(300),
            None,
            &door,
        )
    });
    let client = Arc::new(
        connect_with(
            addr,
            &client_id,
            &server_id.cert_pem,
            Duration::from_secs(300),
        )
        .expect("the host connects to its peer"),
    );
    Peer {
        client,
        resolutions,
        drain,
        served,
    }
}

fn peer(store: ikigai_store::DurableStore, grant: Capability) -> Arc<ikigai_quic::QuicResolver> {
    peer_host(store, grant).client
}

/// How the host mounts its peer.
#[derive(Clone, Copy, PartialEq)]
enum Mount {
    /// An override of `urn:iki:store:`, composed FIRST, as a host composes an override.
    Override,
    /// The same override with the mount's contract memo off (`contract_ttl(ZERO)`): every
    /// read pays one `Meta` round trip before its `Issue`, the cost of a read more than
    /// `CONTRACT_TTL` (5 s) after the last one on a real host. With the memo on (`Override`)
    /// and a peer that answers a contract read, a read inside the 5 s pays the `Issue` alone.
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
fn measure(
    label: &str,
    kernel: &Kernel,
    cap: &Capability,
    runs: usize,
    cached: bool,
    peer: Option<(&AtomicUsize, usize, usize)>,
) {
    let seen = || peer.map_or(0, |(p, _, _)| p.load(Ordering::SeqCst));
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
    let before = seen();
    graphs(kernel, cap).unwrap();
    let list_calls = seen() - before;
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
    let before = seen();
    neighborhood(kernel, "100", cap).unwrap();
    let hood_calls = seen() - before;
    // The wire calls the peer answered, asserted: they are a fact about the code. A read
    // under a held memo is one `Issue` per store name; with the memo off, a `Meta` and an
    // `Issue`.
    if let Some((_, list, hood)) = peer {
        assert_eq!((list_calls, hood_calls), (list, hood), "{label}");
    }
    eprintln!(
        "measure {label}: graph list first {first_list:?} (one sample), repeated {warm_list:?}; \
         neighborhood depth 2 new {new_hood:?}, repeated {warm_hood:?} (median of {runs}); \
         peer resolutions for one repeated list {list_calls}, one repeated neighborhood {hood_calls}"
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
    measure("local", &local, &cap, runs, true, None);
    let held = peer_host(seeded_store(), Capability::root());
    let remote = host(&s, None, held.client.clone(), Mount::Override);
    measure(
        "peer, override, contract memo held",
        &remote,
        &cap,
        runs,
        false,
        Some((&held.resolutions, 1, 3)),
    );
    let off = peer_host(seeded_store(), Capability::root());
    let cold = host(&s, None, off.client.clone(), Mount::OverrideMemoOff);
    measure(
        "peer, override, contract memo off",
        &cold,
        &cap,
        runs,
        false,
        Some((&off.resolutions, 2, 6)),
    );
    // Both answered the same thing.
    assert_eq!(
        neighborhood(&local, "100", &cap).unwrap(),
        neighborhood(&remote, "100", &cap).unwrap()
    );
    assert_eq!(
        neighborhood(&local, "100", &cap).unwrap(),
        neighborhood(&cold, "100", &cap).unwrap()
    );
    // The store's list itself, local and through each mount kind.
    measure_store_list("local store", &local, "urn:iki:store:graphs", runs);
    measure_store_list("override, memo held", &remote, "urn:iki:store:graphs", runs);
    let aliased = host(
        &s,
        None,
        peer(seeded_store(), Capability::root()),
        Mount::Alias,
    );
    measure_store_list("alias", &aliased, "urn:peer:iki:store:graphs", runs);
}

// ------------------------------------------------------------------ failure

#[test]
fn a_caller_sees_a_typed_error_when_the_peer_is_down_and_it_is_never_cached() {
    let s = setup("peer-down");
    let up = peer_host(seeded_store(), Capability::root());
    let kernel = host(&s, None, up.client.clone(), Mount::Override);
    let cap = Capability::root();
    assert_eq!(
        graphs(&kernel, &cap).unwrap(),
        format!("{ACME}\n{DEFAULT}\n")
    );
    // Stop the peer's door through its drain, as a host stops one, and wait for it to return.
    up.drain.trigger(Duration::from_millis(500));
    let served = up
        .served
        .join()
        .expect("the door's thread")
        .expect("a drain");
    assert!(matches!(served, Served::Drained { .. }), "drained");
    // What a caller pays per read while the peer is down (resolve 0.8.0, `ForwardingEndpoint`):
    // the forward itself runs to the transport's 5 s connect bound; a read whose contract memo
    // (`CONTRACT_TTL`, 5 s) has expired, with no silence recorded in the last 30 s
    // (`DESCRIBE_COOLDOWN`), first pays a `Meta` to the same bound, and records the silence;
    // while that record holds, the describe answers at once. So: 5 s, then 10 s, then 5 s.
    let read = |expected: std::ops::Range<Duration>, which: &str| {
        let start = now();
        let down = graphs(&kernel, &cap).unwrap_err();
        let waited = start.elapsed();
        eprintln!("peer down, {which} read: {down:?} after {waited:?}");
        // A typed transport error, never a stale list and never a `Denied`.
        assert!(matches!(down, Error::Timeout(_)), "{which} read: {down:?}");
        assert!(
            expected.contains(&waited),
            "{which} read waited {waited:?}, expected {expected:?}"
        );
        // Nothing of it is held: the next read asks the peer again.
        assert!(!kernel.is_cached(&graphs_request(), &cap), "{which} read");
    };
    let s = Duration::from_secs;
    // Inside the memo the first read held: the forward alone.
    read(s(4)..s(9), "first");
    // The memo has expired and no silence is recorded: a `Meta`, then the forward.
    read(s(9)..s(15), "second");
    // The silence is recorded for 30 s: the forward alone again.
    read(s(4)..s(9), "third");
}
