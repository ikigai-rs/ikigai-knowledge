# A corpus whose graphs live in a peer host's store: which store a corpus means

Design note for ledger #4803, the spike that decision 13 of the notebook host (ledger #4797)
waits on. **Design only:** nothing here is built. The only code that lands with it is
`tests/peer.rs`, which pins the behavior this note reports and prints the measurements. Every
claim about another crate cites its source at the version this crate links:
`ikigai-core` 0.5.7, `ikigai-resolve` 0.8.0, `ikigai-quic` 0.7.0, `ikigai-wire` 0.7.0 and
`ikigai-store` 0.7.2.

## Decisions for the owner

Each question can be answered in a line. The recommendation comes first.

1. **Which design?** Recommend **D**: a source declaration names the store its graphs are
   in, `knowledge:storeBase <urn:peer:iki:store:>`, the way `knowledge:documentBase` names
   where a source's documents are (section 4). The other choices are A (a corridor binds the
   store), B (graphs named as resources by IRI) and C (the peer serves each graph under its own
   name).
2. **Is the default `urn:iki:store:` when the declaration names no base?** Recommend yes: every
   corpus today keeps its meaning, and no file changes.
3. **Does the base go on the source or on the corpus?** Recommend the source. A graph belongs
   to the source that declares it, so one corpus can hold local and peer sources together.
4. **When the peer refuses a source's enumeration with `Denied`, because the peer's grant and
   the caller's do not overlap, does the whole answer fail?** Recommend yes: a typed `Denied`
   that names the source and the grant family and no graph. Today that is what the store says
   across the hop (section 3.1).
5. **When the peer is down, does the answer fail rather than answer from the local sources
   alone?** Recommend fail, typed `Unavailable` or `Timeout`, and uncached. A partial answer
   that does not say it is partial is the silent drop the README forbids.
6. **Do we accept that nothing read across the hop is cached on this side for now** (each read
   costs about 0.6 ms for a graph list and 1.7 ms for a depth-2 neighborhood on loopback,
   against about 26 µs cached locally)? Recommend yes. Caching across the hop is a
   transport-level change (draft 3), and it should not block the notebook host.
7. **Is an override mount of `urn:iki:store:` a supported way to run a corpus over a peer?**
   Recommend: only for a host with no store of its own. It replaces the local store for
   EVERY corpus and every other module in that kernel (section 1).

## 1. What happens today, read from the source

**The names the corpus endpoints request.** `readable_graphs` (`src/graph.rs`) reads the
corpus file, then each source's file, and collects the `dcterms:hasPart` objects. It keeps
only the graphs the caller holds `urn:cap:store:read:graph:<iri>` for. It then issues `Source
urn:iki:store:graphs`, a fixed IRI, and keeps the graphs that call lists. The entity, the
neighborhood, the trail and a draft's `corpus=` all go on to issue `Source
urn:iki:store:graph-construct` (`construct`, also a fixed IRI), with `graph=` set to the
graphs joined by spaces. Nothing in a corpus or a source names a store. The store is
whatever answers those two fixed names in the host's kernel.

**How a host with a local store and a mounted peer resolves them.** A peer is mounted as
`ikigai_resolve::MountedRemote` over a `QuicResolver`. It is composed into the kernel's root
`Fallback` beside the host's own spaces. There are two modes (resolve `lib.rs` 1161–1220,
1301–1330):

- **Alias** (`MountedRemote::new(r, "urn:peer:", …)`) rewrites `urn:peer:rest` to `urn:rest`
  before forwarding. The peer's store answers at `urn:peer:iki:store:graphs` and
  `urn:peer:iki:store:graph-construct`. That is a second set of the same store names under a
  prefix the host chose. No corpus asks for them, so **a corpus keeps reading the local
  store**. Pinned by `beside_an_aliased_peer_a_corpus_reads_the_local_store_only`, which also
  shows that the peer is reachable under the alias.
- **Override** (`MountedRemote::overriding(r, "urn:iki:store:", …)`, composed before the local
  spaces) forwards the IRI unchanged. `Fallback` takes the first hit in list order (core
  `space.rs` 1911–1940), so **every** `urn:iki:store:*` request now reaches the peer. That
  includes other corpora, other modules and writes. The local store becomes unreachable.
  Pinned by `an_override_mount_replaces_the_local_store_for_every_corpus`.

So today the answer to "which store does a corpus mean" is: whichever space answers
`urn:iki:store:graphs` first in the host's composition. That choice belongs to the host, applies
to the whole kernel, and is not stated anywhere in the corpus.

## 2. The candidates

- **A. The corpus corridor binds which store its requests reach.** The host wraps the
  corpus endpoints in a corridor whose space maps `urn:iki:store:` to the peer, for example a
  corridor per corpus name.
- **B. A declaration names its graphs as resources by IRI, and those IRIs resolve through the
  mount.** A source would say `dcterms:hasPart <urn:peer:iki:store:graph:…>`. The graph's name
  would also be its location.
- **C. The peer offers its graphs under names of its own, and this module reads a graph as a
  resource, never through store names.** For example, the peer serves
  `urn:iki:graph:iri:{g}` as N-Quads, and this module reads whole graphs and queries them
  locally.
- **D (found here). The source names its store base.** `knowledge:storeBase
  <urn:peer:iki:store:>` in the source declaration, exactly once, as an IRI. The module issues
  `{base}graphs` and `{base}graph-construct` in place of the fixed names. Graph IRIs and grant
  tokens are unchanged. The host mounts the peer as an alias at a prefix it chooses. This is
  the pattern `knowledge:documentBase` already follows for documents.

## 3. The judgment

| | A. corridor | B. graph IRI as location | C. graph as a resource | D. store base on the source |
|---|---|---|---|---|
| Capabilities | unchanged tokens; peer clamps | tokens keyed on a location, not the graph's identity | a new read family on the peer | unchanged tokens; peer clamps |
| Freshness | as today over a mount | same | same, and the whole graph must be shipped | as today over a mount |
| Cost | as measured | as measured | a whole graph per read; a neighborhood runs here | as measured |
| Failure | typed, from the transport | same | same | same, and the source can be named |
| Names | none added; the meaning lives in host config | a graph's name changes when its host changes | new names on the peer | one vocabulary term; no new resource names |
| Mixes local and peer sources in one corpus | no: one corridor, one store | yes | yes | yes |
| Change size | host only, but unstated in the corpus | every declaration, the grant model | the store and this module | this module only |

### 3.1 Capabilities

- **The tokens.** The store checks `urn:cap:store:read:graph:<iri>` for every graph named to
  `graph-construct`. A single missing token refuses the whole call with `Denied`, listing what
  is missing (store `endpoints.rs` 951–990). `urn:iki:store:graphs` declares
  `urn:cap:store:read*` and, for a narrow caller, lists only the granted graphs that exist
  (1326–1370). This module narrows to the caller's tokens before it names anything, so it never
  names an ungranted graph.
- **Across the hop.** The host's forwarding endpoint sends the caller's own capability (resolve
  `lib.rs` 570). The peer runs the call under `session.authority().clamp(&carried)` (quic
  `lib.rs` 1323–1337). The session is the grant the peer minted for this host's certificate.
  `clamp` keeps only grants the ceiling already holds. For a root caller the result is the
  ceiling (core `capability.rs` 433–448). **Authority only narrows.** A grant across the hop
  has to name the same `urn:cap:store:read:graph:<iri>` tokens, on the PEER, in the session it
  mints for the host. The caller here needs them too. The answer is the intersection of the two.
- **Measured.** In `the_peer_grant_narrows_even_a_root_caller_here`, the peer grants one graph.
  A root caller on the host lists only that graph. A caller holding only `acme` is `Denied`
  across the hop: the clamp keeps no store grant, so the store's floor refuses the
  enumeration. The refusal names the family and no graph. Locally, the same caller would list
  `acme`. That is decision 4.
- A and D keep the tokens as they are. B keys authority on a location, so moving a graph to
  another host would change every grant. C needs a new read family on the peer.

### 3.2 Freshness

- **What `ikigai-core` provides.** Golden threads and cache invalidation work inside ONE
  kernel. A store reply carries one thread per graph plus its update and load threads
  (store `endpoints.rs` 490–543). The graph list hangs on the graph-update thread (509–510).
  `a_write_on_the_local_store_cuts_what_the_host_cached` shows a write through the same
  kernel cutting a cached graph list.
- **What the transport does not provide.** No thread crosses QUIC. `Representation` serializes
  its expiry but not its threads (core `repr.rs` 303–312). The wire's `Call` is Issue,
  IsCached, Entries, IssueAs, IssueTraced and IssueWith, and its `Reply` has no push variant
  (wire `lib.rs` 273–294, 461–476). Nothing subscribes, and nothing on the peer cuts anything
  here.
- **What makes it fresh anyway.** The mount marks every forwarded reply uncached
  (`UncachedReason::Mounted`, which forces `Expiry::Always`; resolve `lib.rs` 677–708, core
  `repr.rs` 606–607). Anything built on a mounted read is therefore uncacheable too. A write
  on the peer is read at once, because nothing here held a copy. Pinned by
  `a_write_on_the_peer_is_read_at_once_because_the_host_caches_nothing_of_it`.
- **The cost of that.** Every read across the hop is a round trip, and the answer's own
  caching is lost (section 3.3). The peer still caches on its own side.
- All four designs inherit this. None of them can be fresher or cheaper than the mount
  without a transport change (draft 3).

### 3.3 Caching and cost, measured

`measure_a_corpus_over_a_local_store_and_over_a_peer` uses two kernels in one test process.
One is the host with a local store. The other is the host with the same seeded store on a
peer kernel, served by `ikigai-quic` on 127.0.0.1 and override-mounted. Both give the same
answers, and the test asserts the neighborhoods are equal. Results are the median of 25 calls,
from a debug build on macOS (Darwin 27.2, rustc 1.100.1), from one run of
`cargo test --test peer measure -- --nocapture`:

| read | local store | peer over QUIC |
|---|---|---|
| graph list, first | 1.62 ms | 1.86 ms |
| graph list, repeated | 26 µs (cache hit) | 616 µs (no cache) |
| neighborhood, depth 2, a new answer (`nodes=` varies) | 1.83 ms | 3.18 ms |
| neighborhood, depth 2, repeated | 26 µs (cache hit) | 1.74 ms (no cache) |

An earlier run gave the same shape (local repeated 31 µs and 19 µs; peer repeated 528 µs and
1.41 ms). The numbers are printed, never asserted, because a timing is not a fact about the
code. What the test does assert is the ratio's cause: a repeat across the hop is never a hit.
A depth-2 neighborhood is three store round trips (the enumeration and two hops), so its cost
grows with depth times the hop. On a real network, each round trip adds the link's RTT.

C would ship whole graphs per read, which costs more than all of the above for any ledger of
real size. A, B and D cost the same as the measurement.

### 3.4 Failure

Read from the source. Not exercised by the test, because stopping a door mid-test needs the
draining door and was out of this spike's time.

- `quic_error` maps a missed deadline to `Error::Timeout`, a refused certificate to
  `Error::Denied`, and anything else (a connection that cannot be made or was lost) to
  `Error::Unavailable` (quic `lib.rs` 2153–2165). A missed deadline marks the connection stale,
  and the next call redials (1999–2030).
- The bounds: connect 5 s (`CONNECT_TIMEOUT`, 2430). The liveness timeout is 15 s, with a
  keep-alive every 5 s (326–335), so a dead peer is noticed within seconds. The per-call
  deadline equals the idle timeout, 300 s by default (310, 1462–1463). The describe deadline is
  30 s (347).
- **How long the answer is cached:** not at all. The kernel caches a failure only when the
  endpoint states an expiry, and never caches `Denied`, `NotFound`, `Unresolved` or `Timeout`
  (core `kernel.rs` 310–315, 3642–3690). The forwarding endpoint states none. The next call
  asks the peer again. Only the mount's own describe and enumerate failures are remembered,
  for 30 s (`DESCRIBE_COOLDOWN`, resolve `lib.rs` 770–785). That affects the catalog, not a
  corpus read.
- Today, a corpus endpoint passes these errors through unchanged, except that `Unresolved` on
  the enumeration becomes `NotFound`, saying how a host binds a store. Under D, the module
  knows which source a failing base belongs to and can name it (draft 2).

### 3.5 Names

D adds one term, `knowledge:storeBase`, and no resource name. The partitioning is unchanged:
a corpus by `name`, a source by `name`, and a graph by its IRI in the grant
(`urn:cap:store:read:graph:<iri>`). The base is an IRI prefix in data, like `documentBase`,
not a new segment of any name. A puts the choice in host configuration, where no reader of
the corpus can see it. B makes a graph's name carry its location (`urn:peer:…`), so the name
changes when the graph moves. C adds a family of names on the peer
(`urn:iki:graph:iri:{g}`), which is singular with the type first, but it duplicates what
`graph-construct` already serves.

## 4. Recommendation: D

D is the smallest change that makes "which store" a statement in the corpus's own files. It
keeps the graph tokens and the caller-narrowing order exactly as they are. It lets one corpus
hold local and peer sources, and it needs nothing from `ikigai-store` or `ikigai-core` to
work. Authority is composed as today, then clamped on the peer, so a caller is never shown a
graph it cannot read, and a graph it may not read is never named to either store.

How D works:

- Each source resolves to `(base, graphs)`, with `base` defaulting to `urn:iki:store:`.
- `readable_graphs` narrows by the caller's tokens as today. It then enumerates once per
  distinct base (`{base}graphs`) and returns graphs grouped by base.
- `construct` issues one `{base}graph-construct` per base and merges the results. The entity
  and the neighborhood already sort and deduplicate before cutting, so a merged answer cuts
  deterministically. The one-more-than-the-limit probe has to be asked of each base, with the
  cut made after the merge.
- A base must be an absolute IRI ending in `:` or `/`. A source naming it more than once, or
  naming a literal, is refused naming its file, like `documentBase`.

### Draft items

**Draft 1 (ikigai-knowledge): a source names the store its graphs are in.** Add
`knowledge:storeBase` to `src/vocabulary.ttl` and the README, and read it in
`readable_graphs`: exactly once, as an IRI, defaulting to `urn:iki:store:`. Enumerate
`{base}graphs` once per base, run `{base}graph-construct` per base in the entity, the
neighborhood walk, the trail and a draft's `corpus=`, and merge the results before the
existing sort and cut. Tests: extend `tests/peer.rs` with a corpus holding one local source and
one peer source behind an alias mount, read by a narrow caller, with a refusal paired with
each permitted read. Also test that a declaration naming the base twice is refused naming
its file. Done when the README's corpus section states the term and both tests pass.

**Draft 2 (ikigai-knowledge): a corpus read names the source whose store failed.** When
`{base}graphs` or `{base}graph-construct` returns `Unavailable`, `Timeout` or `Denied`, wrap the
error, keeping its variant, in a message that names the source and the base and no graph.
Document in the README that such an answer is never cached, and test it with a peer behind a
draining door (`ikigai_quic::serve_draining_on`) that has been stopped. Depends on draft 1.

**Draft 3 (ikigai-resolve, optional, later): a bounded cache across a mount.** Let a host opt
in, per mount, to caching a forwarded `Source` reply for at most a stated duration. That
needs an expiry the peer states, carried on the wire as expiry already is. A write on the peer
is then seen within that bound rather than at once. Measure it against
`measure_a_corpus_over_a_local_store_and_over_a_peer`. It is not needed for D. It only trades
the cost in section 3.3 for bounded staleness, and that trade is the owner's to make
(decision 6). True invalidation across the hop (threads on the wire and a push `Reply`) is a
larger change, and this note does not size it.

No change to `ikigai-store` or `ikigai-core` is needed for D.
