# A corpus whose graphs live in a peer host's store: which store a corpus means

Design note for ledger #4803, for a host that mounts another host's store as a peer. **Design
only:** nothing here is built. The only code that lands with it is `tests/peer.rs`, which pins
the behavior this note reports and prints the measurements.

**Versions.** Cites are read at these releases: `ikigai-core` 0.5.7, `ikigai-resolve` 0.8.0,
`ikigai-quic` 0.7.0, `ikigai-wire` 0.7.0 and `ikigai-store` 0.7.2. `ikigai-core`,
`ikigai-resolve` and `ikigai-quic` are read at their manifest floors. `ikigai-store`'s floor is
0.7.1 (`Cargo.toml:43`); 0.7.2 is what resolves here. `ikigai-wire` is not in the manifest: it
is a transitive dependency of `ikigai-quic`. This repository commits no `Cargo.lock`, so CI resolves the newest
release in each caret range (for core, the newest 0.5.x), and a line number cited here may
have moved there. What a host does is read from `ikigai-rs/ikigai-cli` at main, commit
`3e34075c`.

## Decisions for the owner

Each question can be answered in a line. The recommendation comes first. Decisions 8 to 15
are consequences of D that the note would otherwise decide without asking. Decision 16 is a
consequence of the test's dev-dependency.

Decided 2026-12-16: every recommendation below was accepted.

1. **Which design?** Recommend **D**: a source declaration names the store its graphs are in,
   `knowledge:storeBase <urn:peer:iki:store:>`, the way `knowledge:documentBase` names where a
   source's documents are (section 4). The others are A (a corridor binds the store), B
   (graphs named as resources by IRI) and C (the peer serves each graph under its own name).
2. **Is the default `urn:iki:store:` when the declaration names no base?** Recommend yes:
   every corpus today keeps its meaning, and no file changes.
3. **Does the base go on the source or on the corpus?** Recommend the source. A graph belongs
   to the source that declares it, so one corpus can hold local and peer sources together.
4. **When the peer refuses a source's enumeration with `Denied`, because the peer's grant and
   the caller's do not overlap, does the whole answer fail?** Recommend yes: a typed `Denied`
   that names the source and the grant family and no graph. Today the refusal across the hop
   names the grant family only (section 3.1); naming the source is draft 2.
5. **When the peer is down, does the answer fail rather than answer from the local sources
   alone?** Recommend fail, typed (`Unavailable`, `Timeout`, or `GaveUp` under a retry policy)
   and uncached. An answer from the local sources alone would be partial without saying so.
   Failing is slow, not fast: while the peer is down, every read waits out the 5 s connect
   bound, and the first read after each 30 s silence record lapses pays it twice, 10 s
   (section 3.4).
   The README says nothing of partial answers (it forbids silently ranking sources away, a
   different thing), so a partial answer would need a new, stated shape; failing needs none.
6. **Do we accept that nothing read across the hop is cached on this side for now** (a repeat
   costs about 0.35 ms for a graph list and 1.0 ms for a depth-2 neighborhood on loopback
   while the mount holds the peer's contract, and about 0.55 ms and 1.85 ms when it does not,
   against 13 and 18 µs cached locally; section 3.3)? Recommend yes. Caching across the hop needs
   the peer's cuts to cross the wire, which is not built (draft 3), and should not block this.
7. **Is an override mount of `urn:iki:store:` a supported way to run a corpus over a peer?**
   Recommend: only for a host with no store of its own. It replaces the local store for EVERY
   corpus and every other module in that kernel, writes included (section 1).
8. **Do we accept that one grant token opens the graph of that IRI in EVERY store the host
   reaches?** Recommend yes, and document it: the token `urn:cap:store:read:graph:<iri>` names
   a graph, never a store, and two stores can hold a graph of the same IRI (a ledger's graph
   has the same name on every host). Under D, a caller granted the LOCAL graph reads the PEER's
   graph of that name whenever a peer source declares it and the host's peer grant covers it
   (section 3.1). The alternative is a store-qualified token, a change to `ikigai-store`.
9. **Does the entity answer stop following `owl:sameAs` across stores?** Recommend yes, stated
   in the README. Today one CONSTRUCT closes `owl:sameAs` over all of a corpus's graphs
   (`src/graph.rs`, the entity query). Under D that is one CONSTRUCT per base and a merge, which
   drops every chain whose links sit in different stores. Keeping them needs the chain followed
   here, hop by hop, at one round trip per link.
10. **Do we accept that one peer source makes EVERY answer over its corpus uncacheable here,
    the local sources' part included?** Recommend yes for now. A composite over a mounted read
    is uncacheable (resolve `lib.rs` 677–708), so a corpus answer that was a 13 to 18 µs cache
    hit becomes 0.35 to 1.0 ms with the contract held (0.55 to 1.85 ms when it is not), and
    while the peer is down, 5 s or 10 s per read (section 3.4). The alternative is a corpus
    per store.
11. **Does the host mount the peer at a first-segment alias (`--mount urn:peer:=…`), and does
    the peer's grant to the host list per-graph tokens?** Recommend yes to both. A deeper alias
    (`urn:peer:iki:store:`) forwards the name unchanged, so the peer is asked for
    `urn:peer:iki:store:graphs`, which it does not serve; only a first-segment alias rewrites.
    A mount at `urn:peer:` surfaces everything the peer grants the host, not only its store.
    And a broad `urn:cap:store:read` grant intersects to nothing with a caller's per-graph
    tokens (section 3.1). The alternative is a peer grant of the broad token, which every
    per-graph caller loses to the exact-string clamp, so it would need a store token that
    names a prefix: a change to `ikigai-store` and `ikigai-core`, not sized here. The cost of
    the recommendation: the peer's operator lists every graph a caller may read, and edits the
    list when a graph is added.
12. **Does the peer see the caller's whole capability and principal?** Recommend: mount with
    `--shed-principal` when the peer's ceiling is scoped. Today the caller's every scope string
    and its principal cross the hop; the mount can shed the principal, not the scopes. The
    alternative is to leave the principal crossing. The peer then gains a name for each
    caller in its audit trail, but one it has no way to verify, since it trusts only the
    host's certificate; and the peer learns who on the host reads which graph, which the
    host may not mean to disclose. Shedding costs a peer that wants per-principal audit
    that identity.
13. **Do we accept a host-local prefix (`urn:peer:`) in a source declaration?** Recommend yes,
    knowing it is the "location in the data" objection this note raises against B, smaller:
    one base per source rather than every graph IRI, and the grant tokens keep the graph's own
    name. A host that remounts the peer under another prefix must edit the declaration. The
    alternative is a logical name for the store (`knowledge:storeBase <urn:knowledge:store:peer>`)
    that the host maps to a prefix, which removes the host-local prefix from the data at the
    price of a second name to configure and a new host-side map this module would have to read
    through the kernel.
14. **Is `--prefer` on the store prefix supported?** Recommend: document it as unsupported,
    with the consequence, in the README (draft 1). Under `--prefer`, a down peer makes the
    corpus silently read the LOCAL store, which contradicts decision 5, and the mount is left
    ungoverned, so it never answers `GaveUp`. The module cannot detect `--prefer`: it sees
    only the names the kernel answers. The alternative is to refuse it, which needs the host
    to tell the module how the store is bound (a kernel-level fact about the answering space,
    in `ikigai-core`) or the module to probe the local store separately and compare. The cost
    of documenting: a host that does it anyway gets a partial answer without being told.
15. **The names: `knowledge:storeBase`, the suffixes `{base}graphs` and
    `{base}graph-construct`, a base that must be an absolute IRI ending in `:` or `/`; and
    does `urn:knowledge:graph:corpus:{c}` list graphs under two bases as one sorted list?**
    Recommend yes to each, the list unchanged in shape: one graph IRI per line, sorted, with no
    base shown, since a graph's identity is its IRI (decision 8). The alternatives: a base
    that is any IRI (a base not ending in `:` or `/` would concatenate into a different name,
    at the cost of a surprise), and a list that shows each graph's base (a second column, at
    the cost of changing the list's shape for every reader and exposing a host-local prefix).
16. **`rust-version`: raise it from 1.88 to 1.89, or keep 1.88?** Decided: kept at 1.88.
    `tests/peer.rs` moved into `crates/peer-tests/`, the unpublished workspace member
    `ikigai-knowledge-peer-tests` (`publish = false`, `rust-version = "1.89"`), which carries
    the dev-dependencies only the peer test needs (`ikigai-quic`, `ikigai-resolve` 0.8.0, which
    needs 1.89, and `ikigai-vocab`). Nothing in the published library needs 1.89.

What no option does: none has this module WRITE the far store. An override mount forwards the
near host's own store writes to the peer, whoever issues them. `ikigai-store`'s own doc names a
mount over the wire as the way a second process reaches a store (store `lib.rs` 182–196).

## 1. What happens today, read from the source

**The names the corpus endpoints request.** `readable_graphs` (`src/graph.rs`) reads the
corpus file, then each source's file, and collects the `dcterms:hasPart` objects. It keeps
only the graphs the caller holds `urn:cap:store:read:graph:<iri>` for. It then issues `Source
urn:iki:store:graphs`, a fixed IRI, and keeps the graphs that call lists. The entity, the
neighborhood, the trail and a draft's `corpus=` all go on to issue `Source
urn:iki:store:graph-construct` (`construct`, also a fixed IRI), with `graph=` set to the
graphs joined by spaces. Nothing in a corpus or a source names a store. The store is whatever
answers those two fixed names in the host's kernel.

**At the library level.** A peer is mounted as `ikigai_resolve::MountedRemote` over a
`QuicResolver`, composed into the kernel's root `Fallback` beside the host's own spaces, in
one of two modes (resolve `lib.rs` 1161–1220, 1301–1330). An alias (`MountedRemote::new`)
rewrites `urn:peer:rest` to `urn:rest`. An override (`MountedRemote::overriding`) forwards the
IRI unchanged. `Fallback` takes the first hit in list order (core `space.rs` 1911–1940).

**How a host composes them.** `ikigai-cli` (`crates/ikigai-cli/src/main.rs` help, 215–235)
offers three mount kinds:

- `--mount <p>=<t>`, an alias, tried after every local space;
- `--override <p>=<t>`, the same namespace served remotely, IRIs unchanged, ahead of local;
- `--prefer <p>=<t>`, "like `--override`, but falls back to the LOCAL binding when the peer is
  unreachable (transient failures only; denials still propagate)".

`compose_mounts` (`crates/ikigai-embedded/src/lib.rs` 5582–5760) runs in this order. It
splits the mounts into overrides and prefers, deeper aliases, and first-segment aliases, and
sorts the deeper aliases longest prefix first (5645–5657) and the overrides and prefers
longest prefix first (5663). It builds the aliases, every deeper one and then every
first-segment one in declared order (5685–5703). It appends the aliases after the local
spaces (`spaces.extend(aliases)`, 5736) and seals that group, the local spaces then the
aliases, into one `Fallback` (5740), which is what a `--prefer` falls back to (5750–5753).
Last, it puts the overrides and prefers ahead of that group (5742–5760). Only a
FIRST-SEGMENT alias is rewritten: `alias_forwards_unchanged` (same file, 5772) is true for a prefix that still holds a colon after `urn:` (`urn:quakes:near:`), and such
a mount forwards the name the caller used, unchanged. So an alias at `urn:peer:iki:store:`
would send the peer `urn:peer:iki:store:graphs`, a name the peer does not serve. Reaching the
peer's store at `urn:peer:iki:store:*` takes a mount at `urn:peer:`, and that surfaces
everything the peer grants the host, not only its store. The same function warns when an alias
prefix is also served locally, because the local binding wins.

What that means for a corpus:

- **Alias** (`--mount urn:peer:=…`): the peer's store answers at `urn:peer:iki:store:graphs`
  and `urn:peer:iki:store:graph-construct`, a second set of the same store names. No corpus
  asks for them, so **a corpus keeps reading the local store**. Pinned by
  `beside_an_aliased_peer_a_corpus_reads_the_local_store_only`, which also reads the peer
  under the alias.
- **Override** (`--override urn:iki:store:=…`): **every** `urn:iki:store:*` request reaches
  the peer. That includes other corpora, other modules and writes. The local store becomes
  unreachable. Pinned by `an_override_mount_replaces_the_local_store_for_every_corpus`.
- **Prefer** (`--prefer urn:iki:store:=…`): as override while the peer answers; when it is
  unreachable, every corpus silently reads the LOCAL store instead. Not exercised by the test.

So today the answer to "which store does a corpus mean" is: whichever space answers
`urn:iki:store:graphs` first in the host's composition. That choice belongs to the host,
applies to the whole kernel, and is not stated anywhere in the corpus.

## 2. The candidates

- **A. The corpus corridor binds which store its requests reach.** The host wraps the corpus
  endpoints in a corridor whose space maps `urn:iki:store:` to the peer, for example a
  corridor per corpus name.
- **B. A declaration names its graphs as resources by IRI, and those IRIs resolve through the
  mount.** A source would say `dcterms:hasPart <urn:peer:iki:store:graph:…>`. The graph's name
  would also be its location.
- **C. The peer offers its graphs under names of its own, and this module reads a graph as a
  resource, never through store names.** For example, the peer serves `urn:iki:graph:iri:{g}`
  as N-Quads, and this module reads whole graphs and queries them locally.
- **D (found here). The source names its store base.** `knowledge:storeBase
  <urn:peer:iki:store:>` in the source declaration, at most once, as an IRI, with a default. The module issues
  `{base}graphs` and `{base}graph-construct` in place of the fixed names. Graph IRIs and grant
  tokens are unchanged. The host mounts the peer as a first-segment alias (`urn:peer:`). This
  is the pattern `knowledge:documentBase` already follows for documents.

## 3. The judgment

| | A. corridor | B. graph IRI as location | C. graph as a resource | D. store base on the source |
|---|---|---|---|---|
| Capabilities | unchanged tokens; peer clamps | tokens keyed on a location, not the graph's identity | a new read family on the peer | unchanged tokens; peer clamps; one token opens a graph of that IRI in every store |
| Freshness | as today over a mount | same | same, and the whole graph must be shipped | as today over a mount |
| Cost | as measured | as measured | a whole graph per read; a neighborhood runs here | as measured; a mixed corpus is uncacheable whole |
| Failure | typed, from the transport | same | same | same, and the source can be named |
| Names | none added; the meaning lives in host config | a graph's name changes when its host changes | new names on the peer | one vocabulary term; a host-local prefix in the declaration |
| Mixes local and peer sources in one corpus | no: one corridor, one store | yes | yes | yes, but `owl:sameAs` stops at a store boundary |
| Change size | host only, but unstated in the corpus | every declaration, the grant model | the store and this module | this module only |

### 3.1 Capabilities

- **The tokens.** The store checks `urn:cap:store:read:graph:<iri>` for every graph named to
  `graph-construct`. A single missing token refuses the whole call with `Denied`, listing what
  is missing (store `endpoints.rs` 951–990). `urn:iki:store:graphs` declares
  `urn:cap:store:read*` and, for a narrow caller, lists only the granted graphs that exist
  (1326–1370). This module narrows to the caller's tokens before it names anything, so it never
  names an ungranted graph.
- **What crosses the hop.** The host's forwarding endpoint sends the caller's whole capability,
  every scope string, and its principal (resolve `lib.rs` 570). A mount with
  `--shed-principal` sends it without the principal (cli `main.rs` 147–152); the scopes always
  cross.
- **The clamp.** The peer runs the call under `session.authority().clamp(&carried)` (quic
  `lib.rs` 1323–1337), where the session is the grant the peer minted for this host's
  certificate. `clamp` (core `capability.rs` 433–448) keeps a root caller at the ceiling;
  otherwise it calls `attenuate`, which keeps only the scope STRINGS both sides hold, plus
  every deny scope (387–411). It compares strings, not meanings: a peer that grants the host the
  broad `urn:cap:store:read` and a caller holding `urn:cap:store:read:graph:<iri>` intersect to
  nothing. **Authority only narrows, and only by exact string.** So the peer's grant to the
  host must list the same per-graph tokens the callers hold.
- **Measured.** In `the_peer_grant_narrows_even_a_root_caller_here`, the peer grants one graph.
  A root caller on the host lists only that graph. A caller holding only `acme` is `Denied`
  across the hop: the clamp keeps no store grant, so the store's floor refuses the enumeration.
  The refusal names the family and no graph. Locally, the same caller would list `acme`. That
  is decision 4.
- **A token names a graph, never a store.** It is checked in three places: this module, which
  narrows `dcterms:hasPart` by it before naming anything (`readable_graphs`); the store's
  `graphs`, which lists only granted graphs; and the store's `graph-construct`, which refuses an
  ungranted one. None of the three sees which store it is in. Two stores can hold a graph of
  the same IRI: a ledger's graph has the same name on every host. Under D, a caller granted
  `urn:cap:store:read:graph:<iri>` for the LOCAL graph also reads the PEER's graph of that IRI,
  whenever a peer source declares it and the host's peer grant covers it. Under A and an
  override it is the same, for the whole kernel. That is decision 8.
- A and D keep the tokens as they are. B keys authority on a location, so moving a graph to
  another host would change every grant. C needs a new read family on the peer.

### 3.2 Freshness

- **What `ikigai-core` provides.** Golden threads and cache invalidation work inside ONE
  kernel. A store reply carries one thread per graph plus its update and load threads (store
  `endpoints.rs` 490–543); the graph list hangs on the graph-update thread (509–510). The store
  also serves `urn:iki:store:graph-written:{graph}` (2326–2371), a Sink that changes no data
  and cuts that graph's thread, needing the grant that writes the graph: the door a writer
  elsewhere can use today to cut readers IN THIS kernel.
  `a_write_on_the_local_store_cuts_what_the_host_cached` asserts the list is cached before the
  write and not after it.
- **What does not cross the hop: the dependency set, of both kinds.** `Representation`
  serializes its expiry but not its threads (core `repr.rs` 303–312). The wire's `Call` is
  Issue, IsCached, Entries, IssueAs, IssueTraced and IssueWith, and its `Reply` has no push
  variant (wire `lib.rs` 273–294, 461–476). Nothing subscribes, and nothing on the peer cuts
  anything here.
- **Why carrying the names would not help.** `as_held_here` (resolve `lib.rs` 677–708) says
  so: "carrying them would not change this: a name this kernel holds is cut only by what
  happens HERE, and the cuts that matter happen THERE". The shape it records is a wire call
  that streams the peer's cut listeners (`Kernel::listen`) to the mounting side, and it is "a
  protocol addition, not a fix, and it is not built".
- **What makes it fresh anyway.** The mount marks every forwarded reply uncached
  (`UncachedReason::Mounted`, forcing `Expiry::Always`; resolve `lib.rs` 677–708, core
  `repr.rs` 606–607), "`Never` and a time-bounded `At` alike (a deadline bounds staleness, it
  does not remove it: the peer may cut before it)", the rule recorded as ledger #92. Anything
  built on a mounted read is uncacheable too. A write on the peer is read at once, because
  nothing here held a copy. Pinned by
  `a_write_on_the_peer_is_read_at_once_because_the_host_caches_nothing_of_it`, which asserts
  the list is not cached.
- All four designs inherit this. None can be fresher or cheaper than the mount without the
  protocol addition above (draft 3).

### 3.3 Caching and cost, measured

`measure_a_corpus_over_a_local_store_and_over_a_peer` uses two kernels in one test process:
the host with a local store, and the host with the same seeded store on a peer kernel, served
by `ikigai-quic` on 127.0.0.1. Both give the same answers, and the test asserts the
neighborhoods are equal. After the repeats it asserts the cache status: the local answers are
held (`is_cached`), and the answers across the hop are not.

| read | local store | peer, memo held | peer, memo off |
|---|---|---|---|
| corpus graph list, first (one sample) | 574–605 µs | 1.28–1.35 ms | 1.09–1.20 ms |
| corpus graph list, repeated (median of 25) | 12.7 µs (held) | 344–367 µs (not held) | 542–550 µs |
| neighborhood, depth 2, a new answer (median of 25, `nodes=` varies) | 1.25–1.28 ms | 1.99–2.00 ms | 2.85–2.86 ms |
| neighborhood, depth 2, repeated (median of 25) | 18.0–18.1 µs (held) | 978–987 µs (not held) | 1.85–1.87 ms |
| the store's own `graphs` list, by its store name (median of 25) | 10.3 µs | 184–185 µs; alias at `urn:peer:`: 190–192 µs | not measured |
| wire calls the peer answers, one repeated list | 0 | 1 | 2 |
| wire calls the peer answers, one repeated depth-2 neighborhood | 0 | 3 | 6 |

Each cell is the range over three runs of `cargo test --test peer measure -- --nocapture`,
debug build, loopback, macOS (Darwin 27.2), rustc 1.100.1, with no other heavy work on the
machine: the repeated rows spread under 7 % and the first-sample rows up to 10 %. A
reviewer's three runs with other work on the machine spread more: about 7 % on the memo-off
list and 26 % on the override store list. Both peer columns are an override mount of `urn:iki:store:`
over a peer whose kernel HAS a `Meta` renderer (`ikigai_vocab::TurtleRenderer`), as a real
host's kernel does. They differ in the mount's contract memo:

- **Memo held** (the steady state on a real host): the mount holds the peer's contract for 5 s
  (`CONTRACT_TTL`, resolve `lib.rs` 895–934), so a read inside it is one `Issue` per store
  name.
- **Memo off** (`contract_ttl(ZERO)`): every read first asks the peer for its contract, one
  `Meta` and one `Issue` per store name. This is the cost of a read more than 5 s after the
  last one on a real host. It is also what a peer WITHOUT a Meta renderer costs on every read:
  it refuses the contract read, and a refusal is never memoized (resolve `lib.rs` 640–662).
- The counts are what the peer's space answered (the test counts resolutions reaching the
  peer's store space, one per wire call), and the test asserts them: a list is 1 or 2, a
  depth-2 neighborhood (the enumeration and two hops, three store names) is 3 or 6.
- An earlier revision of this note measured the peer with no Meta renderer, so every peer
  figure in it was the memo-off cost, and it called the memo-off cost unmeasured. That was
  wrong, and the figures above replace it.

How to read it:

- The "first" rows are one sample each. The local host is measured first, in a process whose
  caches are cold, and each peer host after it, so the first rows are not comparable across
  columns.
- The repeated rows are where the cost is: a repeat here is a cache hit; across the hop it is
  never a hit (asserted), so it is one or more round trips to the peer's cache.
- **Alias.** A corpus read never reaches an alias mount today (section 1), so the corpus rows
  are unmeasured over an alias. The store-list row reads the store's list directly through
  each mount kind: an alias costs the same as an override.
- The timings are printed, never asserted, because a timing is not a fact about the code. The
  cache status and the wire-call counts are asserted. On a real network each round trip adds
  the link's RTT: a depth-2 neighborhood is 3 of them with the memo held and 6 without.

C would ship whole graphs per read, which costs more than all of the above for any ledger of
real size. A, B and D cost the same as the measurement.

### 3.4 Failure

Read from the source, and exercised:
`a_caller_sees_a_typed_error_when_the_peer_is_down_and_it_is_never_cached` serves the peer
through `ikigai_quic::serve_draining_on`, drains it, waits for it to return, and reads the
corpus three times. By then `serve_draining_on` has returned and shut its runtime down (quic
`lib.rs` 859–866), so nothing is listening on the peer's port, and each connect runs to its
5 s bound. Each read is `Error::Timeout("quic transport: connect 127.0.0.1:…: timed out after
5s")` and none is cached. The test asserts the variant, that nothing is held, and the wait:
the first read 5 s, the second 10 s, the third 5 s (asserted as 4–9 s, 9–15 s and 4–9 s;
measured 5.0, 10.0 and 5.0 s). The test takes about 21 s, where the other six in the file
take about half a second together. Dropping the kernel and the client after it takes about
1 s more.

**What a caller pays per read while the peer is down**, traced in `ikigai-resolve` 0.8.0.
Every forwarded read first has the mount's endpoint describe itself (the kernel's floor
check), then forwards the call:

- The describe (resolve `lib.rs` 625–674) answers from the contract memo while it is fresh,
  5 s after the last contract read (`CONTRACT_TTL`, 934; the memo read, 648–651). Past that,
  it checks the peer's silence record first (640–646): a silence recorded in the last 30 s
  (`DESCRIBE_COOLDOWN`, 785) answers a placeholder at once. With neither, it sends the peer a
  `Meta` (`lookup`, 518–550), which runs to the 5 s connect bound and records the silence
  (539–542). That is when the host prints "did not answer with a contract for
  `urn:iki:store:graphs`". A failed contract read is never memoized (928).
- The forward then runs to the same 5 s bound. Its `Timeout` records no silence (only the
  describe does) and does not evict the memo (`distrust_on_refusal`, 511–515, evicts on
  `Denied` and `Unresolved` only).

So a read while the peer is down costs 5 s inside the memo or inside the silence record, and
10 s otherwise. In steady state that is 5 s per read, and 10 s for the first read after each
30 s silence record lapses. In the test: the first read is inside the memo the last good
read left (5 s), the second is past it with no silence recorded (10 s), and the third is
inside the silence its second read recorded (5 s). A depth-2 neighborhood is three store
calls made in turn, so it can cost up to three times that; that was not measured. On a real
network the bound is the same, since it is the connect timeout, not a round trip.

- **The transport.** `quic_error` maps a missed deadline to `Error::Timeout`, a refused
  certificate to `Error::Denied`, and anything else (a connection that cannot be made or was
  lost) to `Error::Unavailable` (quic `lib.rs` 2153–2165). A missed deadline marks the
  connection stale, and the next call redials (1999–2030). Connect is bounded at 5 s
  (`CONNECT_TIMEOUT`, 2430); liveness at 15 s with a keep-alive every 5 s (326–335); the
  per-call deadline equals the idle timeout, 300 s by default (310, 1462–1463); describe at
  30 s (347).
- **On a real host.** With `connect.retry.*` set in `config.toml`, every `--mount` and
  `--override` remote runs under one retry policy and one breaker (a `--prefer` mount is left
  ungoverned, `crates/ikigai-embedded/src/lib.rs` 5705–5733, so it never answers `GaveUp`), and a
  caller sees core's typed `Error::GaveUp`,
  naming the attempts and the elapsed time (`crates/ikigai-embedded/src/retry.rs` 1–12;
  core `error.rs` 380–410). Under `--prefer`, a down peer means the corpus silently reads the
  LOCAL store (cli help, above). A served host (`ikigai serve`) whose `--mount` or `--override`
  peer does not answer at start does not start, unless the mount is followed by `--pending`,
  in which case each read is `Unavailable` until the peer answers (cli `main.rs` 140–146).
- **How long the answer is cached:** not at all. The kernel never caches `Denied`,
  `NotFound`, `Unresolved`, `DepthExceeded`, `OverBudget`, `Timeout` or `GaveUp`; it caches an
  `Unavailable` only when the endpoint states an expiry (core `kernel.rs` 3642–3690;
  `cache.rs` 112). The forwarding endpoint states none, so the next call asks the peer again. Only the mount's own describe and
  enumerate failures are remembered, for 30 s (`DESCRIBE_COOLDOWN`, resolve `lib.rs` 770–785),
  which affects the catalog, not a corpus read.
- Today, a corpus endpoint passes these errors through unchanged, except that `Unresolved` on
  the enumeration becomes `NotFound`, saying how a host binds a store. Under D, the module
  knows which source a failing base belongs to and can name it (draft 2).

### 3.5 Names

D adds one term, `knowledge:storeBase`, and no resource name. The partitioning is unchanged: a
corpus by `name`, a source by `name`, and a graph by its IRI in the grant
(`urn:cap:store:read:graph:<iri>`). The base is an IRI prefix in data, like `documentBase`,
not a new segment of any name; it is, though, a host-local prefix written into the data
(decision 13). A puts the choice in host configuration, where no reader of the corpus can see
it. B makes a graph's name carry its location (`urn:peer:…`), so the name changes when the
graph moves. C adds a family of names on the peer (`urn:iki:graph:iri:{g}`), singular with
the type first, but it duplicates what `graph-construct` already serves.

## 4. Recommendation: D

D is the smallest change that makes "which store" a statement in the corpus's own files. It
keeps the graph tokens and the caller-narrowing order exactly as they are, lets one corpus hold
local and peer sources, and needs nothing from `ikigai-store` or `ikigai-core` to work.
Authority is composed as today, then clamped on the peer, so a caller is never shown a graph it
cannot read, and a graph it may not read is never named to either store. Its costs are
decisions 8 to 15: the owner should accept them before choosing it.

How D works:

- Each source resolves to `(base, graphs)`, with `base` defaulting to `urn:iki:store:`.
- `readable_graphs` narrows by the caller's tokens as today. It then enumerates once per
  distinct base (`{base}graphs`) and returns graphs grouped by base.
- `construct` issues one `{base}graph-construct` per base and merges the results. The entity
  and the neighborhood already sort and deduplicate before cutting, so a merged answer cuts
  deterministically. The one-more-than-the-limit probe has to be asked of each base, with the
  cut made after the merge. `owl:sameAs` is closed within each base only (decision 9).
- A base must be an absolute IRI ending in `:` or `/`. A source naming it more than once, or
  naming a literal, is refused naming its file, like `documentBase`.

### Draft items

Each draft stands alone; a worker needs nothing but its text.

**Draft 1. `ikigai-rs/ikigai-knowledge`, branch from `main`: a source declaration names the
store its graphs are in.**

Today every corpus read issues the fixed names `urn:iki:store:graphs` and
`urn:iki:store:graph-construct` (`src/graph.rs`, `readable_graphs` and `construct`), so a
corpus always reads whichever store the host binds at `urn:iki:store:`. Add one term,
`knowledge:storeBase`, to a source declaration:

- Rules: the term appears at most once on the source, as an IRI (never a literal); the IRI is
  absolute and ends in `:` or `/`; without it the base is `urn:iki:store:`. A declaration that
  breaks a rule is refused with an error naming its file, as `knowledge:documentBase` is.
- `readable_graphs` narrows each source's `dcterms:hasPart` by the caller's
  `urn:cap:store:read:graph:<iri>` tokens exactly as today, then issues `{base}graphs` once per
  distinct base and keeps the listed graphs, grouped by base.
- Fail whole (decisions 4 and 5): if any base's `{base}graphs` or `{base}graph-construct`
  fails, the whole answer fails with that error, typed as the kernel typed it (`Denied`,
  `Unavailable`, `Timeout`, `GaveUp`). The module never answers from the sources that did
  answer, and a refusal names no graph the caller may not read.
- `construct` issues `{base}graph-construct` once per base, with that base's graphs, and
  merges the results before the existing sort, deduplication and cut, in the entity, the
  neighborhood walk, the trail and a draft's `corpus=`. The one-more-than-the-limit probe is
  asked of each base; the cut is made after the merge. `owl:sameAs` is closed within each base.
- `urn:knowledge:graph:corpus:{c}` keeps its shape: one graph IRI per line, sorted, no base.
- Files: `src/graph.rs`; `src/vocabulary.ttl` (the term, with a label and comment, and
  `owl:versionInfo` from `"0.1.2"` to `"0.1.3"`, in the namespace
  `https://ikigai-rs.dev/ns/knowledge`); `Cargo.toml` and `Cargo.lock` if any (`0.1.3`);
  `ACCESSIBILITY.md` (the new refusal message); README, in the "source declaration" row of the
  resource map (README line 473) and its section, documenting: the term and its default
  (decision 2); that `owl:sameAs` is closed within one base, not across (decision 9); that a
  corpus holding a peer source is never cached on this host, the local sources' part included
  (decision 10); that one grant token opens the graph of that IRI in every store the host
  reaches (decision 8); that the peer's grant must list the per-graph tokens and the host
  must mount the peer at a first-segment alias (decision 11); that the principal can be shed
  (decision 12); that the base is a host-local prefix written into the declaration, so a
  host that remounts the peer under another prefix edits the declaration (decision 13); and
  that `--prefer` on a store prefix is unsupported, with the consequence (decision 14: a down
  peer reads the local store silently).
- Tests, in `tests/peer.rs` unless it has moved (decision 16):
  `a_source_naming_a_peer_base_reads_the_peers_graphs`: a corpus holding one local source and
  one peer source behind a first-segment alias mount (`MountedRemote::new(r, "urn:peer:", …)`,
  base `urn:peer:iki:store:`), read by a narrow caller;
  `a_peer_source_never_names_a_graph_the_caller_may_not_read`: a refusal of an ungranted
  graph that names no graph, paired with the permitted read;
  `a_corpus_with_no_base_reads_as_before`: unchanged behavior;
  `a_declaration_naming_the_base_twice_or_as_a_literal_is_refused_naming_its_file`;
  `a_failing_peer_source_fails_the_whole_answer`: the fail-whole rule of decisions 4 and 5.
- Version: `0.1.3`. An additive term under 0.x is a patch. The
  vocabulary's own version moves with it (`owl:versionInfo "0.1.3"`); its namespace document
  is deployed by hand, by the owner, as for every vocabulary change, so the PR says so and
  does not publish it.
- `## Upgrade from older versions`: an existing declaration keeps its meaning (no base means
  `urn:iki:store:`), and nothing persisted changes.

**Draft 2. `ikigai-rs/ikigai-knowledge`, branch from `main`, after draft 1 is merged: a corpus
read names the source whose store failed.**

When `{base}graphs` or `{base}graph-construct` returns `Unavailable`, `Timeout`, `GaveUp` or
`Denied`, return the same variant with a message that names the source and the base, and no
graph. The kernel caches none of `Denied`, `Timeout` and `GaveUp`. It caches an `Unavailable`
only when an endpoint states an expiry (core `kernel.rs` 3668–3679); the forwarding endpoint
states none, so this answer is uncached because none is stated, not because the kernel
refuses to. Files: `src/graph.rs`, README (a sentence on failure), `ACCESSIBILITY.md` (the new
messages). Test: `a_down_peer_names_its_source_and_is_asked_again`: a peer served by
`ikigai_quic::serve_draining_on` (as the test already added here does), drained mid-test, read
through an alias mount: the caller gets `Unavailable` or `Timeout` naming the source, and an
immediate re-read asks again (`!kernel.is_cached`). Version: `0.1.4` after draft 1's `0.1.3`
(a patch). `## Upgrade from older versions`: the variants are unchanged; only messages
change, and nothing persisted changes.

**Draft 3. `ikigai-rs/ikigai-cli` (the crates `ikigai-wire` and `ikigai-quic`) and
`ikigai-rs/ikigai-engine` (the crate `ikigai-resolve`), optional and later: a design note on a
peer's cuts crossing the hop.**

*Deliverable:* one file, a design note in `ikigai-rs/ikigai-cli`, because it holds
`ikigai-wire`: the wire's `Call` and `Reply` are what the note designs first, and the mount
side in `ikigai-resolve` builds on them. The note answers: what the wire call that subscribes to a peer's cut
listeners (`Kernel::listen`) looks like, in `ikigai-wire`'s `Call` and `Reply`; what the
mounting side holds and cuts (`as_held_here` and the mount's `Uncached`); what happens on a
lost stream (everything held from that peer is dropped); what it costs on the wire per held
thread; and how to measure it against `measure_a_corpus_over_a_local_store_and_over_a_peer`
in `ikigai-rs/ikigai-knowledge`'s `tests/peer.rs`. It changes no code, no version and
nothing persisted, so it has no tests, no version line and no upgrade section: the note is
the whole item, and any implementation is a later item sized by it.

Today a mount rewrites every forwarded reply to `Expiry::Always` (`as_held_here`,
`ikigai-resolve` `lib.rs` 677–708), including a time-bounded expiry, because a mounting kernel
cannot learn of a cut on its peer (the rule recorded as ledger #92). Carrying thread names
would not change that. Until then, the store's `urn:iki:store:graph-written:{graph}` Sink is
what exists: a writer can cut readers of a graph in a kernel it can reach.

No change to `ikigai-store` or `ikigai-core` is needed for D.
