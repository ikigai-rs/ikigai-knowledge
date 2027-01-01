# ikigai-knowledge

Grounded, cited answers over an organization's documents, as ikigai resources.

Ask a question of your repositories, docs and work ledger, and get an answer you can check:

- **Cited.** Every claim names the passage it came from: a document, a page or a character
  range. A claim with no citation is refused before the answer leaves, and so is a citation to a
  passage that does not exist.
- **Capability-scoped.** An answer is composed only from what the CALLER may read. The model
  never sees a graph the caller cannot, so there is nothing to filter afterward. A citation the
  caller may not read is `Denied`, never quietly dropped.
- **Disagreement shown.** When two sources say different things about the same fact, both are
  listed with their citations and their authority. Nothing is silently ranked away, and source
  authority is data you can read and argue with.
- **Fresh by golden threads.** A changed file, a new ledger comment or a merged pull request
  re-derives only what depended on it. There is no scheduled re-ingest.
- **Deterministic and cached.** The same question under the same capability over the same graph
  is a cache hit.

Every step is a resource with a name: a source, a document's lift, a passage, a model's draft, a
person's verdict, an entity, a question and its answer. Model output is provisional and
provenanced: it lands in its own graph, carrying the model that wrote it, and becomes accepted
only by a person's verdict or a stated rule.

**Status: a scaffold.** These resources exist today: the source declaration; over the work
ledger, the first source, a corpus's graphs, an entity, a bounded neighborhood and a decision
trail, the first cited answer; over files, a source's document by its id, its lift and
mapping as the declaration states them, ingest of a source into the store, a chunking
rule, a document's passages under it, one passage, a document's revision and a passage as of a
revision, which a persistent HTTP IRI reaches through ikigai-name; and over a passage, a
prompt, an ontology, a model's draft and a person's verdict on it. The map below is the
contract the rest is built to; each planned row names the ledger item that builds it.

## Use it today

`urn:knowledge:source:name:{name}` serves a **source declaration**: a Turtle file in the config
home that says what a corpus ingests, how it is lifted and how much authority it carries.

```text
<config home>/knowledge/source/{name}.ttl
```

```turtle
@prefix dcterms: <http://purl.org/dc/terms/> .

<> dcterms:title "The work ledger" ;
   dcterms:source <urn:iki:ledger:item> .
```

`<>` names the source itself (`urn:knowledge:source:name:ledger` for `ledger.ttl`). The endpoint
serves what the file states, as long as it is valid Turtle with no blank nodes. Consumers validate
the terms they use, including the source terms described below.

```text
source urn:knowledge:source:name:ledger
source urn:knowledge:source:name:ledger as=text/turtle
```

- **Faces.** `text/plain` by default: a count, then each subject with its statements beneath it.
  `as=text/turtle` for the graph, every IRI absolute.
- **Authority.** Reading the source `{name}` takes `urn:cap:knowledge:read:source:name:{name}`.
  The declaration is read through the kernel, so the caller also needs read authority over the
  file (with `ikigai-fs`, a `urn:cap:fs:read:` grant).
- **Errors.** A name with nothing behind it is `NotFound`, naming the file it looked for. A
  malformed declaration, or one with a blank node, is refused naming the file.
- **Caching.** The answer is cached under the file's golden thread, so editing the file through
  the kernel, or a watcher over the mount, refreshes it.

### The work ledger, the first source

The ledger's items, links, comments and labels are already RDF in ikigai-store, one named graph
per ledger (`urn:iki:ledger:graph:{name}`), so its lift is the identity and its entities (items,
people, repositories) are the IRIs it already uses. Declare it, and a corpus holding it:

```turtle
# <config home>/knowledge/source/ledger.ttl
@prefix dcterms: <http://purl.org/dc/terms/> .
<> dcterms:title "The work ledger" ;
   dcterms:hasPart <urn:iki:ledger:graph:default> .

# <config home>/knowledge/corpus/work.ttl
@prefix dcterms: <http://purl.org/dc/terms/> .
<> dcterms:title "Our repositories, docs and ledger" ;
   dcterms:hasPart <urn:knowledge:source:name:ledger> .
```

```text
source urn:knowledge:graph:corpus:work
source urn:knowledge:entity:id:urn:iki:ledger:default:item:01m2h5t1z80m3b2f corpus=work
source urn:knowledge:neighborhood:entity:urn:iki:ledger:default:item:01m2h5t1z80m3b2f:depth:2 corpus=work nodes=50
```

- **Graphs.** `urn:knowledge:graph:corpus:{c}` lists the corpus's named graphs that exist and
  that the caller may read: sorted IRIs, one per line, empty when there are none.
- **Entity.** Every statement about `{e}`, or naming it, in those graphs, closed over
  `owl:sameAs`: one SPARQL CONSTRUCT through `urn:iki:store:graph-construct`, at most 1000
  statements, the first 1000 in a stable order.
- **Neighborhood.** The statements within `{n}` hops (1 to 3) of `{e}`, in either direction: a
  breadth-first walk of CONSTRUCTs that stops at a node budget (`nodes=`, 1 to 1000, default
  100), keeping each hop's statements in lexical order until the budget is spent, so the cut is
  deterministic. A class (the object of `rdf:type`) is not a neighbor. Each hop asks the store
  for at most 10 statements per node of budget, in a stable order, so a hub node (a state or a
  person that thousands of items name) shortens the walk instead of failing it on the store's
  own limits.
- **Cut answers say so.** An entity past its 1000 statements, or a neighborhood cut by its
  budget or a hop's limit, carries one more statement on the answer's own IRI,
  `<{answer}> <https://ikigai-rs.dev/ns/knowledge#truncated> true`. A complete answer carries
  none.
- **Vocabulary.** `knowledge:truncated` is defined in the module's own vocabulary,
  [`src/vocabulary.ttl`](src/vocabulary.ttl) (the `VOCABULARY` constant): an `owl:Ontology` for
  `https://ikigai-rs.dev/ns/knowledge` whose `owl:versionInfo` is the crate version. A test
  holds every term under that namespace the crate names to a definition there. The vocabulary is
  published at its namespace once deployed.
- **Faces.** The graph list is `text/plain`; an entity and a neighborhood are `text/turtle` by
  default, `as=application/n-triples` for one statement per line. Entity and neighborhood
  answers omit statements with a blank subject or object before applying statement limits.
- **Authority.** All three take `urn:cap:knowledge:read:corpus:name:{c}`, read a source's graphs
  only under `urn:cap:knowledge:read:source:name:{s}` (a source the caller may not read
  contributes nothing, as an undeclared one), read the corpus and
  source files through the kernel (so a `urn:cap:fs:read:` grant with `ikigai-fs`), and read the
  store only under the NARROW grants, `urn:cap:store:read:graph:<iri>`. A graph the caller holds
  no grant for is never named to the store: it is absent from every answer exactly as an
  undeclared graph is, so a caller learns nothing about a ledger it holds no token for beyond
  what `urn:iki:store:graphs` already says. A caller with no store graph grant at all is refused
  by the kernel's floor, naming the grant family and no graph.

### A decision trail, the first cited answer

"Who decided X, where, and what is still open", over a structured corpus. The ledger is
already RDF, so the answer needs no extraction, no drafts and no vector index:

```text
source urn:knowledge:trail:corpus:work topic=oxigraph
source urn:knowledge:trail:corpus:work topic=oxigraph as=text/turtle
```

The old name with `topic=` keeps answering for one release, with the keyed IRI as the
subject (not a forward: the same graph, the keyed name). It goes away after that release; the
keyed name is `ikigai_knowledge::trail_answer_iri(corpus, topic)`. A consumer that stored the
old subject IRI sees a new subject.

1. **Link.** The topic is matched, case-insensitively and as a literal, against `dcterms:title`,
   `rdfs:label` and `skos:prefLabel` in the corpus's graphs the caller may read: one SPARQL
   CONSTRUCT, the first 5 entities in IRI order.
2. **Context.** Each linked entity's two-hop neighborhood (an item, its comments and what they
   name), walked exactly as the neighborhood endpoint walks, under the CALLER's capability, with
   its node budget (`nodes=`, default 100). A passage is a subject with a title or a body: an
   item's text is its title and its body joined by a blank line, a comment's is its body.
3. **Draft.** `urn:llm:ask` (ikigai-llm, which the host binds), given the passages only, fenced
   as data, and asked for claim blocks: `CLAIM:`, `CITE:` a passage's IRI, `QUOTE:` its exact
   words.
4. **Check.** A claim is kept only if it cites a passage of the context and its quote is found
   verbatim in that passage's text (at least 8 characters, or the whole passage). Every other
   claim is removed and counted. Literal quotation marks are kept when the whole quote matches.
   With none left, or a topic that links to nothing, the answer abstains, and a topic that links
   to nothing never reaches the model.

- **Faces.** `text/plain` by default: the topic, then each kept claim with its passage, its
  character range and its quote, then how many claims were removed. `as=text/turtle` is one
  [Web Annotation](https://www.w3.org/TR/annotation-model/) per claim, `oa:bodyValue` the claim,
  targeting the passage with an `oa:TextQuoteSelector` and an `oa:TextPositionSelector`
  (`oa:start` inclusive, `oa:end` exclusive, in characters). The answer's own IRI is
  `urn:knowledge:trail:corpus:{c}:topic:{digest}`, `{digest}` the hex BLAKE3 of the topic text as
  given, so each topic's answer is its own node, and every annotation says it
  `dcterms:isPartOf` it. That IRI carries `knowledge:abstained true` when it abstains, `knowledge:removedClaims n` when the check removed
  any, and `knowledge:truncated true` when a neighborhood was cut.
- **Authority.** As the neighborhood: `urn:cap:knowledge:read:corpus:name:{c}`, source grants,
  the files, and the narrow store graph grants. A graph the caller may not read is never in
  the context, so the model never sees it, and a claim citing it is removed. The model call is
  the caller's too, so the trail also declares `urn:cap:llm:use:*`, the family ikigai-llm
  enforces at `urn:llm:ask`: a caller with no `urn:cap:llm:use:<provider>` is `Denied` before
  any model call, and `urn:kernel:actions` does not offer it the trail. ikigai-llm still judges
  which provider and its own network grant.
- **Caching.** None: a model drafts it, so it is live by decision. Its prompt is a constant in
  the crate; the prompt resource (below) serves the extraction prompt, and moving the trail's
  onto it is the answer's work (ledger #3859).
- **Errors.** A topic that is empty, longer than 200 characters or on more than one line is
  `InvalidArgument` naming `topic`; a kernel with nothing at `urn:llm:ask` is `NotFound` saying
  how a host binds one.

### Documents and passages

A document's passages come from a **chunking rule**, which is itself a resource: a Turtle file
in the config home.

```turtle
# <config home>/knowledge/chunking/prose.ttl
<> <https://ikigai-rs.dev/ns/knowledge#maxCharacters> 1200 .
```

```text
source urn:knowledge:chunking:name:prose
source urn:knowledge:chunk:document:urn:knowledge:file:path:docs/README.md:chunking:prose
source urn:knowledge:passage:document:urn:knowledge:file:path:docs/README.md:range:0-412
```

- **Rule.** A paragraph is a run of lines that are not blank. Paragraphs are packed into one
  passage while it spans at most `maxCharacters` characters (1 to 100000); a longer paragraph
  is cut into pieces of that many. A passage runs from its first paragraph's first character to
  its last paragraph's last, in characters, start inclusive and end exclusive, as a
  `TextPositionSelector` counts them.
- **Documents.** `{d}` is the document's own IRI: a file under the config home's `knowledge`
  directory, `urn:knowledge:file:path:{path}`, read through the kernel from the mount the host
  binds, or a source's document, `urn:knowledge:document:source:{s}:id:{id}` (below). A path
  that leaves the mount is `InvalidArgument` naming `d`. Repository trees through
  `urn:repo:*`, ikigai-markdown's lift and browse's archived explanations are not built yet.
- **Faces.** The rule and chunk list are `text/plain`: the rule as one sentence and the list
  as passage names, one per line in document order (empty for a document with no text). A
  passage defaults to `text/plain`, its text exactly. `as=text/turtle` and
  `as=application/n-triples` answer the passage's cited range and source terms as a graph.
- **Authority.** The rule and the chunk list take `urn:cap:knowledge:read:chunking:name:{n}`;
  all three read the files through the kernel, so the caller also needs read authority over
  them (with `ikigai-fs`, a `urn:cap:fs:read:` grant).
- **Errors.** A document whose path holds `:range:` or ends in `:range` is `InvalidArgument`
  naming `d`: a passage name splits `{d}` at its first `:range:`, so its passages would be
  listed under names that do not read back. A range that ends before it starts is
  `InvalidArgument` naming `end`; one past the text is `NotFound` saying how many characters
  the document has. A missing document or rule is `NotFound` naming it; a rule that does not
  state `maxCharacters` exactly once, as a whole number in range, is refused naming its file.
- **Dependencies.** Each answer is cached under the threads of the files it read: a passage
  and a chunk list under the document's file, a chunk list also under the rule's. A changed
  file re-derives only its own passages, and every other document's stay cached
  (`tests/passage.rs` edits one file and shows it); a changed rule re-derives every chunk list
  under it.

### A source's documents

A source that holds documents says where they live, once, in its declaration:

```turtle
# <config home>/knowledge/source/docs.ttl
@prefix dcterms: <http://purl.org/dc/terms/> .
@prefix knowledge: <https://ikigai-rs.dev/ns/knowledge#> .
<> dcterms:title "Our docs" ;
   knowledge:documentBase <urn:knowledge:file:path:docs/> ;
   dcterms:license <https://example.org/license> ;
   dcterms:rights "Credit the documentation authors"@en, "Crédit aux auteurs"@fr .
```

```text
source urn:knowledge:document:source:docs:id:guide/intro.md
source urn:knowledge:chunk:document:urn:knowledge:document:source:docs:id:guide/intro.md:chunking:prose
```

A declaration may state `dcterms:license` once, as an IRI, and `dcterms:rights` any number
of times, each a credit line in plain or language-tagged text or the IRI of a rights statement. Both are optional and apply to the source's
documents. These statements state terms and enforce nothing: a client that quotes a passage
must decide how to honor them. A graph face never guesses a license or credit line. A license
stated more than once or as text, or a `dcterms:rights` that is a number or another typed value,
is refused naming the file and the term when a passage's graph is asked for. Lifting and ingest
do not read these terms, so they never refuse a declaration over them.

For example, if `guide/intro.md` begins `Hello`, asking for the passage `0-5` with
`as=text/turtle` answers a graph equivalent to this (IRIs abbreviated here for readability):

```turtle
@prefix oa: <http://www.w3.org/ns/oa#> .
@prefix dcterms: <http://purl.org/dc/terms/> .
@prefix xsd: <http://www.w3.org/2001/XMLSchema#> .
@prefix ex: <urn:knowledge:passage:document:urn:knowledge:document:source:docs:id:guide/intro.md:range:0-5> .

ex: a oa:SpecificResource ;
    oa:hasSource <urn:knowledge:document:source:docs:id:guide/intro.md> ;
    oa:hasSelector <urn:knowledge:passage:document:urn:knowledge:document:source:docs:id:guide/intro.md:range:0-5#quote>,
                   <urn:knowledge:passage:document:urn:knowledge:document:source:docs:id:guide/intro.md:range:0-5#position> ;
    dcterms:license <https://example.org/license> ;
    dcterms:rights "Credit the documentation authors"@en, "Crédit aux auteurs"@fr .
<urn:knowledge:passage:document:urn:knowledge:document:source:docs:id:guide/intro.md:range:0-5#quote>
    a oa:TextQuoteSelector ; oa:exact "Hello" .
<urn:knowledge:passage:document:urn:knowledge:document:source:docs:id:guide/intro.md:range:0-5#position>
    a oa:TextPositionSelector ; oa:start "0"^^xsd:nonNegativeInteger ;
    oa:end "5"^^xsd:nonNegativeInteger .
<urn:knowledge:document:source:docs:id:guide/intro.md>
    dcterms:source <urn:knowledge:source:name:docs> .
```

- **Alias.** `urn:knowledge:document:source:{s}:id:{id}` answers what the base followed by
  `{id}` answers (`urn:knowledge:file:path:docs/guide/intro.md` here), byte for byte and in
  its media type. `{id}` is a relative path: no empty, `.` or `..` segment, no whitespace,
  `?` or `#`, so it names only something beneath the base.
- **Passages.** The chunk list and the passage take an alias as their `{d}`, like a file. A
  passage of an aliased document is named under the alias, so a citation names the source it
  rests on. Its graph face carries the document's source and that source's stated terms, on
  the passage IRI. The selector and quote are named IRIs; document and credit text are RDF
  literals. A plain document has no source or terms in its graph.
- **Authority.** The alias takes `urn:cap:knowledge:read:source:name:{s}`, refused with
  `Denied` before anything is read, and the declaration's file read; the target is read
  through the kernel under the caller's own capability, so the resource there judges it.
- **Errors.** An id that is not a relative path is `InvalidArgument` naming `d`. A source not
  declared is `NotFound` naming its file, and one that does not state `knowledge:documentBase`
  exactly once, as an IRI, is refused naming its file. A document the base does not hold is
  `NotFound` naming the alias and the target.
- **Dependencies.** The alias is cached under the declaration's file and the target's
  thread. A changed file re-derives only the documents and passages over it
  (`tests/document.rs` edits one file and shows the other stays cached); a changed
  declaration re-derives every document of that source, including its plain and graph passages.
  The graph face reads the declaration under the caller's capability; an alias already reads
  it, so the caller needs the same source and declaration-file grants. Refusal to read it is
  reported, never silently treated as absent terms. A plain file's graph needs only its document
  read and reads no declaration. The plain passage face makes no additional reads.
- **Vocabulary.** `knowledge:documentBase` is defined in [`src/vocabulary.ttl`](src/vocabulary.ttl).

### Lifting a source's documents, and ingest

A source that holds documents may also say how they become RDF. Four terms sit beside
`knowledge:documentBase`, each read from the declaration the same way, and none of them names
a format: the lift is a resource the host binds, the mapping a query a person writes.

```turtle
# <config home>/knowledge/source/notes.ttl
@prefix knowledge: <https://ikigai-rs.dev/ns/knowledge#> .
<> knowledge:documentBase <urn:knowledge:file:path:notes/> ;
   knowledge:lift <urn:example:lift> ;                              # answers RDF, given src=
   knowledge:mapping <urn:knowledge:file:path:mapping/notes.rq> ;   # a SPARQL CONSTRUCT
   knowledge:include "**/*.txt" ;                                   # a glob over the base
   knowledge:mode knowledge:Mirror .                                # Mirror, Seed or Read
```

```text
source urn:knowledge:lift:document:urn:knowledge:document:source:notes:id:2026/12/06.txt
source urn:knowledge:structure:document:urn:knowledge:document:source:notes:id:2026/12/06.txt
sink   urn:knowledge:graph:source:notes
```

- **Terms.** `knowledge:lift` is the IRI of a resource that answers a document's structure as
  RDF (Turtle, N-Triples, N-Quads or TriG), given `src=` the document's IRI.
  `knowledge:mapping` is the IRI of a resource whose text is a SPARQL CONSTRUCT.
  `knowledge:include` is a glob over the paths under the base, as the `globset` crate reads
  it with `/` a literal separator: `*`, `?` and `[abc]` (or `[!abc]`) stay within one
  segment, `**` as a whole segment matches any number of segments (none included), `{a,b}`
  is either, and `\` escapes the character after it. `?` matches one byte, so it does not
  match a non-ASCII character (`?.txt` does not match `é.txt`); a name holding a literal `[`,
  `{` or `\` is matched by escaping it. A match takes time linear in the path, whatever the
  pattern. A glob it cannot parse (an unclosed `[`, say), or one longer than 1,024 bytes
  (`glob_matches` answers false for it, without compiling it), is refused, naming the
  declaration and the term. Several may be stated, and none means every document. `knowledge:mode`
  is `knowledge:Mirror`, `knowledge:Seed` or `knowledge:Read`;
  absent means `Read`. Each but `include` is stated at most once, as an IRI; otherwise the
  declaration is refused naming its file and the term. **A declaration with none of them
  behaves exactly as before**: the declaration's faces, the document alias and its passages
  are unchanged (`tests/lift.rs`
  `a_declaration_from_each_released_version_reads_as_before` holds a declaration as 0.1.0,
  0.1.1 and 0.1.2 wrote it, and a source of documents as 0.1.2 wrote it, with
  `documentBase` only, to that).
- **Structure.** `urn:knowledge:structure:document:{d}` is the lift's own answer for the
  source's document `{d}`: the lift issued with `src={d}`. With no lift declared, a document
  that is already RDF is its own structure, and any other is `NotFound`, saying the source
  declares no lift and naming the type the document is served as. `application/n-triples`.
- **Lift.** `urn:knowledge:lift:document:{d}` is the structure with the mapping applied: the
  mapping's text run by `urn:sparql:construct` (ikigai-sparql, which the host binds) over
  `urn:knowledge:structure:document:{d}`. With no mapping, it is the structure.
  `text/turtle` by default, `as=application/n-triples`.
- **Every sub-request is the caller's.** The mapping is read, then the lift issued, both under
  the CALLER's capability, so a caller without the mapping's scope, or the lift's, is refused
  with `Denied` before the document is read (`tests/lift.rs` shows the stub lift never ran).
- **Bounds.** Two statement caps, each refused in its own sentence, saying it was refused,
  not cut. A document's structure, what its lift answers before any mapping, holds at most
  10,000 statements; past that the sentence names the structure and says to have the lift
  answer less or split the document, whatever the mapping would make of it. A document's
  lift, after its mapping, holds at most 10,000 statements (`LIFT_STATEMENTS`); past that
  the sentence names the mapping and the count and says to narrow the mapping. The SPARQL
  engine is asked for at most 8 MiB of answer; when it refuses (for its rows or its bytes),
  its own sentence is passed on, inside this crate's own, so a byte refusal is never called a
  count. That refusal reaches the caller as an `Endpoint` refusal that says the engine
  refused to run the mapping, and it refuses the whole ingest with nothing written: the
  engine reports a refused bound, a refused clause (SERVICE, for one) and an answer past its
  bound as `InvalidArgument` on `query`, and those are the ones wrapped; a query that does not
  parse is an `Endpoint` refusal in the engine's own words ("SPARQL syntax error: …"), passed
  on unchanged. It offers no typed value that tells an answer past a bound from the rest (its
  only test reads a word of its sentence). A document whose mapped answer is past the
  engine's bound is therefore NOT left out like one past 10,000 statements. What the engine
  would need to offer is a typed refusal for an answer past a bound (a distinct error kind
  or field). Every RDF
  answer this crate parses (a lift's, the mapping's, or a document that
  is already RDF), and every source declaration, is at most 8 MiB (`RDF_BYTES`) and nests
  RDF 1.2 triple terms (`<<( … )>>`, `<< … >>`) at most 64 deep, counted once per `<<`
  (`RDF_DEPTH`, ikigai-rdf's `MAX_TURTLE_NESTING`, the same number as ikigai-store's SPARQL
  nesting bound). ikigai-rdf's `check_turtle_nesting`, the ecosystem's one scan, refuses it in
  words before any parse, and every parse here stops at the parser's first error, as that
  scan requires, so no answer can exhaust a parser's stack. Blank-node lists and collections
  are not counted: oxttl parses them without recursion.
- **Names a sub-request cannot carry.** A document whose name holds a comma is refused by the
  lift, typed, before anything is issued: `urn:sparql:construct` reads `graph=` as a
  comma-separated list, so the name would read a second resource. Ingest leaves such a
  document out, reads nothing for it, and counts it.
- **Ordinary file names.** Ingest lists each directory twice: the names as written (what
  `include` is matched against) and the file module's `text/uri-list` face, which spells each
  child with canonical percent escapes. A document's IRI carries the second spelling, so
  `my notes.txt`, `résumé.txt`, `a(b).txt`, `a&b.txt` and `100%.txt` are documents, as is a
  name with a comma (its comma is an escape, and no longer a second graph). No encoder is
  written here.
- **Only changed documents are lifted.** The record states the source's own
  `knowledge:liftedUnder`: a digest of the declared lift, the declared mapping and the
  mapping's text. A document the record settled at its current revision under the same digest
  is not lifted: its recorded statements stand, so a no-change ingest lifts no document and
  never calls the lift, so nothing checks the lift's grant. The skip does NOT notice a lift
  whose answers change under the same IRI (measured: 0 lift calls, and the old statements
  stay), nor a new version of this crate or of the bundled vocabulary. To make every document
  lift again, change the declared lift or the declared mapping, or the mapping's text (each
  gave the right graph in `tests/lift.rs`, the second lift answering differently from the
  first). Do NOT remove the source's record graph: every document then reads as added and
  nothing is deleted, so the graph keeps the old statements beside the new, and a document
  removed meanwhile keeps its statements. The fingerprint is written last and the old one
  first, so an ingest stopped midway leaves none, and the next ingest lifts every document.
  The answer's fifth line counts the statements left out of the documents lifted in this run,
  and says so: a no-change ingest lifts none, so it reads 0 though a too-long statement is
  still left out. A changed mapping, mapping IRI or lift IRI lifts every document again;
  `include` and `mode` do not change what a document lifts.
- **Passages over a lifted document.** When the source declares a lift or a mapping and the
  lift gives blocks with character ranges (a subject with one `oa:start` and one `oa:end`,
  start inclusive, end exclusive, within the text), the chunk list answers those blocks, in
  document order, as the document's passages, so a passage is a block a person can point at;
  `urn:knowledge:passage:document:{d}:range:{start}-{end}` serves each. A lift that gives no
  block leaves the chunking rule's paragraphs.
- **Ingest.** A `Sink` on `urn:knowledge:graph:source:{s}` brings the store's named graph of
  that name in step with the files: every document under the base that `include` takes
  (listed through the kernel; a directory answers its listing), each lifted as above. A
  document whose revision or lift changed has exactly its own statements replaced; a document
  that is gone has them removed; a statement another document still states stays. Each
  document's revision and statements are recorded in `urn:knowledge:record:source:{s}`, so
  running it twice changes nothing. It answers what it did as counts, `text/plain`:

  ```text
  ingest notes: 3 documents into urn:knowledge:graph:source:notes, mode Mirror
  added 0, replaced 1, removed 0, unchanged 2
  statements inserted 2, deleted 2
  left out 0: 0 whose name holds a comma, 0 that could not be lifted
  left out 0 statements among the documents lifted in this run: each, as the record writes it, is longer than the 524288 bytes this crate puts in one update
  ```

  The last two lines are on every answer. The fourth counts the documents left out: those
  whose name holds a comma, and those that could not be lifted. A document cannot be lifted
  when its own answer cannot be used: with no lift declared, it is not RDF or not valid RDF
  (`bad.ttl` that is not valid Turtle); with a lift, the lift answers no RDF or RDF that does
  not parse; or its structure or its mapped answer is past 10,000 statements. Such a
  document is left out and the rest of the run lands; what the record had of it stays in the
  graph, made pending, so the next ingest lifts it again. Any other refusal (a grant missing, a
  lift or an engine not served, a lift that refuses the document itself, or a lift with a blank
  node) still refuses the whole ingest with nothing written. The fifth counts a statement whose
  record line (the statement as N-Triples, written into the record with each `"` and `\` doubled)
  is longer than the 524,288 bytes (`UPDATE_BYTES`) this crate puts in one update: it is left out
  of the graph, never cut, and the sentence says what was measured, which is the record line, not
  the statement. One such statement reads "left out 1 statement".

  "statements inserted" counts what ingest sends the graph, not the net change: for a document
  that is new, pending (a run stopped midway through it) or recorded in an older shape, every
  one of its statements is sent again, since what a stopped run wrote is not known, and the
  store takes a statement it already holds as no change. Such a pending or older-shape
  document is counted "replaced" even when its file has not changed.

  Only `Sink` runs ingest: `Source`, `Exists`, `Delete` and every other verb on that name are
  refused `Unsupported` before anything is read, and a `Sink` with non-empty `content=` or any other
  argument (ingest declares none) is refused `InvalidArgument`, in words, since ingest reads
  the source's documents itself. An empty `content` is none, and the HTTP door's own
  `received`, `client`, `principal`, `content-type` and `as` are ignored. A document whose name, as
  `urn:knowledge:document:source:{s}:id:{id}`, is longer than 512 bytes refuses the ingest in
  words before anything is written: the record's sizing read answers a line of about the name
  and 140 bytes per statement, 20,000 a read, so the bound keeps one answer under 13 MiB,
  inside the store's 16 MiB.

  It writes through `urn:iki:store:graph-update` only, in updates of at most 512 KiB
  (`UPDATE_BYTES`, under the store's 1 MiB bound on SPARQL text), and reads the record in
  pages bounded by the bytes they hold: one read of short sizing lines (a key and a length per
  statement, 20,000 a read), then each range of statements that fits 8 MiB read once, so a
  record of 5,000 documents is a handful of queries, not one per few hundred revisions. A
  record of more bytes costs more than in proportion: every range read hashes every statement
  of its predicate again before it keeps its own range, so a record read in k ranges hashes the
  record about k times. Measured: 21 MiB of record read in 2.08 s (11 queries), 42 MiB in
  5.42 s (16 queries). The number of documents alone does not do this: 2,500 small documents
  read in 0.30 s and 5,000 in 0.59 s, 6 queries at either count. A statement's key is its
  subject and the SHA-256 of its whole literal, so two literals that share their opening
  characters still have two keys. So 5,000 documents of five statements ingest, and so do their
  removals (`tests/ingest_scale.rs`). The order lets the next ingest repair a run stopped at any
  update: the record first names each changed document's old and new statements as pending,
  then the documents' graph is written, then the record settles each document at its revision
  and forgets each document that is gone. A stopped run never leaves a statement in the graph
  that the record does not name, and a pending document is redone whole by the next ingest
  (the test stops a run at every one of its updates, then runs clean). **Ingest never
  writes a file**: `mode` is recorded (on the source's own IRI in the record) and answered
  here, and enforced by whatever writes. A lift with a blank node (which no later ingest could
  remove exactly), a base that does not
  end in `/`, more than 10,000 documents (`INGEST_DOCUMENTS`), or a directory more than 32
  below the base (ingest walks no deeper, and never leaves a deeper file out in silence) is
  refused with nothing written. To read the source's graph in a corpus, name it as a part of the
  source:
  `<> dcterms:hasPart <urn:knowledge:graph:source:notes>`.
- **Authority.** The lift and the structure take `urn:cap:knowledge:read:source:name:{s}`,
  refused before anything is read, and whatever the lift, the mapping and the document take.
  Ingest takes that, `urn:cap:store:write:graph:<urn:knowledge:graph:source:{s}>`,
  `urn:cap:store:write:graph:<urn:knowledge:record:source:{s}>` and
  `urn:cap:store:read:graph:<urn:knowledge:record:source:{s}>`, each checked before anything
  is read and every one missing named in the `Denied`.
  **The record graph's read token reads the whole source**: the record holds every document's
  statements again, as text, so a caller granted
  `urn:cap:store:read:graph:<urn:knowledge:record:source:{s}>` reads every statement of every
  document of the source, as much as the source graph's own read token gives. Grant it only
  to whoever may read the whole source.
- **Dependencies.** The lift and the structure are cacheable, and the kernel records what
  each read as its dependencies: the declaration, the document, the lift's answer and the
  mapping. A cut of a changed document drops only that document's cached lift; a cut of a
  changed mapping drops the lift of every document of the source. (No golden thread is
  declared here: a golden thread is a name someone declares, and these are only the
  dependencies the kernel records.) Ingest is a write and is never cached; a second ingest
  over unchanged files lifts nothing (see below).
- **Vocabulary.** `knowledge:lift`, `knowledge:mapping`, `knowledge:include`,
  `knowledge:mode`, `knowledge:Mirror`, `knowledge:Seed` and `knowledge:Read` are defined in
  [`src/vocabulary.ttl`](src/vocabulary.ttl); the record uses `knowledge:revision` and
  `knowledge:statements`, whose definitions now say so.

#### One graph per source, measured

Each document's triples could have their own named graph, or every document of a source could
share one graph with each document's triples replaceable. Measured with
`tests/ingest_measure.rs` (`cargo test --release --test ingest_measure -- --ignored
--nocapture`; rustc 1.100.1, release, an Intel i7-11800H, ikigai-store 0.7 in memory): 5,000
documents of five statements each, one `urn:iki:store:graph-construct` read under exact
graph tokens, the median of nine runs, each a distinct query so none came from the cache:

| Query | One graph per document (5,000 graphs, 5,000 tokens, a `graph=` of 118,889 bytes) | One graph per source (one graph, one token) |
|---|---|---|
| one document's title, by value | 17.4 ms | 1.3 ms |
| every document's title | 20.5 ms | 7.3 ms |

**Chosen: one graph per source**, each document's triples replaceable through the record.
The read is 13 times cheaper for a selective query and nearly 3 times for a whole one, and the
grant is the deciding cost: the store's graph tokens are exact (no prefix), so granting a
caller a whole source of per-document graphs takes one token per document, 5,000 here, and
every document added later needs a new token before anyone can read it. One graph per source
is granted with one token, `urn:cap:store:read:graph:<urn:knowledge:graph:source:{s}>`, however
many documents it holds or gains. What it gives up, a grant to one document alone, is not a
distinction the source grant makes either: a caller who may read a source may read all of it.

### Citations that stay put

A passage name is a range of the document's CURRENT text, so it moves when the document
changes: a citation made with it can later point at different words, and nothing says so.
A citation meant to be checked later names the document's **revision** as well:

```text
sink   urn:knowledge:revision:document:urn:knowledge:file:path:docs/README.md
source urn:knowledge:passage:revision:{r}:document:urn:knowledge:file:path:docs/README.md:range:0-412
source urn:knowledge:passage:revision:{r}:document:urn:knowledge:file:path:docs/README.md:range:0-412 as=text/turtle
```

- **Revision.** `urn:knowledge:revision:document:{d}` answers the document's revision: the
  BLAKE3 digest of its text, named with its algorithm (`blake3-` and 64 lowercase hex
  digits, so a later algorithm can sit beside it), one line. `Source` only reads it (cached
  under the document's thread). `Sink` also **archives** the text, content-addressed, at
  `urn:knowledge:file:path:revision/{r}.txt` (the config home's `knowledge/revision/{r}.txt`),
  written through the kernel with `if-none-match=*`, so an archive is never overwritten.
  Whoever cites sinks first, then mints the name (`passage_at_iri`).
- **Passage as of a revision.** `urn:knowledge:passage:revision:{r}:document:{d}:range:{start}-{end}`
  is the text of revision `{r}` from `{start}` to `{end}`. The text face reads the archive
  when there is one, so an edit to the document never recomputes it, and the document only
  while it is still that revision and nothing is archived; the Turtle face also reads the
  current document, to find the current passage. With no file archive, a host that keeps
  verdicts (`space_with_verdicts`) answers from the text its verdict store kept for `{d}` when
  a draft was served over that revision, so a passage a verdict cites never needs a file
  write. The store keeps each revision with its document and answers only for that document,
  and only to a caller the kernel lets read `{d}`: the module reads `{d}` under the caller's
  capability first and refuses with `Denied` when that read is denied (or when nothing
  serves `{d}`, so no one can decide it). A document since removed still answers a caller
  whose grant covers its path, because the file mount judges the grant before it looks for
  the file. An
  archive whose digest is not `{r}` is refused, never served as that revision. `text/plain`
  is the text exactly.
- **Its Turtle face** (`as=text/turtle`) is the [Web Annotation](https://www.w3.org/TR/annotation-model/)
  target: an `oa:SpecificResource` whose `oa:hasSource` is the document, with an
  `oa:TextQuoteSelector` (`oa:exact`, and up to 32 characters of `oa:prefix` and `oa:suffix`)
  and an `oa:TextPositionSelector` (`oa:start` inclusive, `oa:end` exclusive, characters of
  that revision), and `knowledge:revision`. **The current version is one link away:**
  `knowledge:currentPassage` names the passage of the current text holding the same words,
  found by the quote selector (exact with its prefix and suffix, else exact where it occurs
  once), and is absent when the words are gone; `oa:hasSource` is the current document.
- **A persistent HTTP IRI.** ikigai-name answers it with a 302, as data in its registry: a
  `redirect` claim whose rule maps `passage/revision/{revision}/range/{range}/path/{path*}`
  onto the URL the host serves the knowledge kernel's resources at. Every level of the path
  is partitioned by a named key. `persistent_path` gives the path under the prefix, each
  segment of `{path}` percent-encoded by core's RFC 6570 expansion (the encoding ikigai-name
  gives a capture), so
  `https://{name host}/knowledge/passage/revision/{r}/range/{start}-{end}/path/{path}`
  redirects to the passage as of `{r}`:

  ```json
  {"prefix": "knowledge", "owner": "urn:cap:name:admin:knowledge",
   "strategy": "redirect", "target": "https://knowledge.example/", "status": 302,
   "rules": [{"match": "passage/revision/{revision}/range/{range}/path/{path*}",
              "target": "https://knowledge.example/urn:knowledge:passage:revision:{revision}:document:urn:knowledge:file:path:{path}:range:{range}"}]}
  ```

  `tests/revision.rs` resolves such an IRI through ikigai-name's own space, after the document
  has changed, and follows the 302 to the exact cited words. 302 because the name is logical
  and its target may move; the name, `{r}` and the range never do.
- **Authority.** Every face takes the file read (with `ikigai-fs`, a `urn:cap:fs:read:`
  grant). Archiving also takes the write, `urn:cap:fs:write:*`, judged by path where the
  archive is written; a later reader needs only the read.
- **Errors.** A revision that is not `blake3-` and 64 lowercase hex digits (a bare digest
  included) is `InvalidArgument` naming `r`;
  the range refusals are a passage's, counted in the revision's characters. A revision that
  is neither the document's current one nor archived is `NotFound`, saying so and naming the
  current document. A Sink that finds a different text already archived under the revision
  is `Conflict`, saying it was not archived and naming the digest found; the archive is
  left as it was.
- **Not built yet.** Revisions of documents other than files in the config home (a commit of a
  repository tree through `urn:repo:*`, the ledger's append-only record) and the as-of corridor
  over lifts (ledger #3049); the trail still cites ledger subjects, which are not files, and
  the planned `answer` (ledger #3859) is what mints these names for files.

### Drafts and verdicts

A model drafts over a passage; only a person decides what is accepted. The prompt and the
ontology are files in the config home, and the verdict is a person's atom, kept in a verdict
store the HOST holds (`ikigai_knowledge::space_with_verdicts`), apart from everything derived.

```text
# <config home>/knowledge/prompt/extraction.txt    what the model is told
# <config home>/knowledge/ontology/extraction.ttl  SHACL shapes a draft must satisfy
# the host's VerdictStore                           declares who is a person, keeps verdicts

source urn:knowledge:prompt:name:extraction
source urn:knowledge:ontology:name:extraction
source urn:knowledge:draft:passage:urn:knowledge:passage:document:urn:knowledge:file:path:docs/a.md:range:0-412:model:claude-sonnet
source urn:knowledge:draft:passage:…:model:claude-sonnet as=application/trig corpus=work
sink urn:knowledge:verdict:draft:urn:knowledge:draft:passage:…:model:claude-sonnet decision=accept digest=…
source urn:knowledge:verdict:draft:urn:knowledge:draft:passage:…:model:claude-sonnet
```

- **Draft.** `urn:llm:ask` with `model={m}`, told the prompt (`prompt=`, default `extraction`)
  and given the passage as fenced data, replies with Turtle. A statement with a blank node is
  removed; with `corpus=`, a statement the corpus's graphs the caller may read already state
  is left out; the rest are checked against the ontology (`ontology=`, default `extraction`)
  through `urn:shacl:validate` (ikigai-shacl, which the host binds), and each subject a
  violation is focused on is removed with its statements until the rest conforms. At most 200
  statements are kept, in lexical order.
- **Inferred, always.** `text/plain` by default: the draft's name, its statement count and
  `inferred`, a sentence saying the statements are provisional until a person's verdict
  accepts them, the draft's `digest`, then each statement as `inferred <s> <p> <o> .`.
  `as=application/trig` is one Web Annotation (`oa:Annotation`) whose body is the draft's own
  named graph, holding the statements, targeting the passage's document with an
  `oa:TextQuoteSelector` and an `oa:TextPositionSelector`, carrying `knowledge:inferred true`,
  `knowledge:digest`, and `prov:wasGeneratedBy` an activity that `prov:used` the passage, the
  prompt and the ontology and names `knowledge:model`. `knowledge:removedStatements` and
  `knowledge:alreadyStated` count what was removed. A draft never stops being inferred: what a
  person accepts is in their verdict.
- **Verdict.** `Sink` with `decision=accept`, `reject`, `correct` (with `content=`, the
  person's own statements as Turtle) or `retract`, and an optional one-line `note=`. An accept,
  reject or correction names `digest=`, the draft's digest as the person read it. Each draft
  served is kept in the verdict store under its digest (its `oa:` annotation, TriG), and the
  verdict judges that kept draft: no model is asked again, so a model that answers otherwise
  the next time never makes a verdict conflict. A digest no draft was served under is refused
  with `Conflict`. The digest covers the passage as of its document's revision, the model,
  the prompt, the ontology, the `corpus=` (if any) and the statements, so a draft read with
  `corpus=` is accepted as read, and a draft of the same range of other text is another
  draft.
  A write is conditional on the verdict's version when the act began: when another act
  landed first it is refused with `Conflict`, never dropped
  (`two_acts_at_once_never_drop_one`). Each act records the person, the decision, the
  draft's digest, the passage judged as of its document's revision
  (`knowledge:judgedPassage`, `urn:knowledge:passage:revision:{r}:document:{d}:range:{start}-{end}`,
  above) and the statements it accepts, and supersedes the one before (`dcterms:replaces`);
  every act stays in the verdict. `Source` replays the verdict: `text/plain` by default (the
  decision in effect, by whom, whether it holds, the judged passage, the statements accepted,
  the note, then the history), `as=text/turtle` for the atom's statements.
- **Persons only.** Writing takes `urn:cap:knowledge:write:verdict` AND a capability that
  names a principal (`urn:cap:principal:<iri>`, minted by the door that authenticated the
  person) that the host's `VerdictStore` declares a person. Root names nobody and is refused;
  so is a principal the store does not declare a person: no model writes a verdict, whatever
  grants it holds (`tests/draft.rs` `no_model_writes_a_verdict`). The store is authority the
  host holds, reached by no request under the caller's capability: the verdict `Sink`
  declares only `urn:cap:knowledge:write:verdict`, no published grant writes a file, and an
  agent holding every published grant and a file write over the whole config home still
  cannot add itself as a person or record a verdict
  (`the_published_grants_reach_no_person_list_and_no_verdict`). `MemoryVerdictStore` is an
  in-memory store for tests and for hosts that keep verdicts no longer than they run.
- **Survives a rebuild.** A verdict lives in the host's verdict store, never inside a
  derived graph, so
  re-deriving passages or re-running a model never touches it. Replayed over a fresh kernel
  with a model that now drafts something else, it still holds on the statements the person
  accepted and is never applied to the new draft; when its passage is gone or now holds other
  text, it is reported orphaned (`knowledge:orphaned true`), never dropped
  (`tests/draft.rs` `a_verdict_survives_a_rebuild_and_is_orphaned_when_its_passage_is_gone`).
  An orphaned verdict still cites the exact text the person judged: the host's store keeps
  the document's text at each revision a draft was served over, so the judged passage, and
  its persistent HTTP IRI (`persistent_path`), answer those words after the document
  changes (`a_verdict_cites_the_passage_as_of_the_revision_the_person_judged`).
- **Authority.** The prompt takes `urn:cap:knowledge:read:prompt:name:{n}`, the ontology
  `urn:cap:knowledge:read:ontology:name:{n}`, both with the file's read. A draft takes both
  for the prompt and ontology it uses, refused with `Denied` before any model is asked, the
  passage's file read, and the caller's `urn:cap:llm:use:<provider>`; with `corpus=`, the
  corpus grants as the entity takes them. Reading a verdict takes
  `urn:cap:knowledge:read:verdict`; writing one takes `urn:cap:knowledge:write:verdict` and a
  principal the host declares a person, nothing else. A host that builds the module with
  `space()` keeps no verdicts: a verdict is `Unavailable` there.
- **Caching.** The prompt and the ontology are cached under their files' threads. A verdict
  is never cached: the host's store has no golden thread, so it is read each time. A draft is cacheable by its inputs, so it is cached
  when the model's answer is; ikigai-llm's is not, so a draft is live today.
- **Errors.** A name that is not one path segment is `InvalidArgument`; a missing prompt or
  ontology is `NotFound` naming its file; an empty prompt or a malformed ontology is refused
  naming its file; a `{p}` that is not a passage name is `InvalidArgument` naming `p`, and a
  model name outside `[A-Za-z0-9._:/@-]` is `InvalidArgument` naming `m`. A draft's name
  splits at its first `:model:`. A kernel with nothing at `urn:llm:ask` or
  `urn:shacl:validate` is `NotFound` saying how a host binds one. A verdict nobody wrote is
  `NotFound`; a retraction with nothing in effect is `Conflict`.
- **Deep RDF is refused, never parsed.** A correction's `content=`, a verdict read back from
  the host's store, the ontology file, the model's reply, the SHACL report and the store's
  N-Triples answer to every CONSTRUCT here (an entity, a neighborhood, a decision trail, a
  draft's `corpus=`) are scanned before the parse by ikigai-rdf's `check_turtle_nesting`.
  Nesting RDF 1.2 triple terms (`<<( … )>>`, `<< … >>`) more than 64 deep is refused with
  "{what} nests its RDF triple terms more than 64 deep, the most this crate parses: it was
  refused before any parse; flatten the nesting": `InvalidArgument` naming `content` for a
  correction, `Endpoint` for the rest. The parser copies a triple term recursively, once per
  level, so without the bound such text overflows a door's stack and aborts the host
  (`tests/draft.rs` and `tests/ledger.rs`, `a_deep_…_is_refused_on_a_small_stack`, each in a
  child process on a 2 MiB thread).
- **Not built yet.** The entity's closure over accepted verdicts, `owl:sameAs` verdicts and
  ikigai-reason (below), and ikigai-judge's correction loop driving the `Sink` (ikigai-judge
  is not published yet).

### Mounting it in a host

The space is configuration-free and names itself `urn:iki:space:knowledge`. This crate opens no
file: the host binds a file module at `urn:knowledge:file:path:{path}`, jailed to the config
home's `knowledge` directory, beside the space.

```rust,ignore
use std::sync::Arc;
use ikigai_core::{EndpointSpace, Fallback, Kernel, Space, UriTemplate};

let mount = EndpointSpace::new().bind(
    UriTemplate::parse(ikigai_knowledge::FILE_TEMPLATE)?,
    ikigai_fs::FileEndpoint::new(config_home.join("knowledge")).cacheable(),
);
let spaces: Vec<Arc<dyn Space>> = vec![
    Arc::new(ikigai_knowledge::space()),
    Arc::new(mount),
    // The corpus endpoints read the ledger's graphs through the store, by IRI: `store` is
    // the `ikigai_store::DurableStore` the host opened once. A host that already binds a
    // store space (for the ledger, say) reuses THAT one and adds none: a second space over
    // the same store turns its caching off, and one bound after a cached read refuses
    // every request.
    Arc::new(ikigai_store::space(store.clone())),
    // A draft asks the model and checks the result: ikigai-llm at `urn:llm:ask` and
    // ikigai-shacl at `urn:shacl:validate`, each the host's to bind.
    Arc::new(llm),
    Arc::new(ikigai_shacl::space()),
];
let kernel = Kernel::new(Arc::new(Fallback::new(spaces)));
```

## The resource map

Names follow one rule: singular, the type first, and every partition by a named key. The first
corpus is our own: repositories, docs and the work ledger.

**Kinds.** An **ATOM** holds state. Everything else is composed: an alias, a transreption, a
small pure function, a SPARQL composer or a call to a model.

### ikigai-knowledge

| Set | Name | Kind | How | Status |
|---|---|---|---|---|
| source declaration | `urn:knowledge:source:name:{s}` | **ATOM** (config) | a Turtle file in the config home: which resources to ingest (`knowledge:documentBase`, `knowledge:include`), their lift (`knowledge:lift`, `knowledge:mapping`), their mode (`knowledge:mode`), their license and credit lines (`dcterms:license`, `dcterms:rights`), their authority rank, the corpus they belong to | **live** |
| corpus | `urn:knowledge:corpus:name:{c}` | list of names | the sources a corpus holds; a corpus is also a corridor (below). Today a Turtle file in the config home, `knowledge/corpus/{c}.ttl`, read by the graph list; not served at its own name yet | planned, ledger #3857 |
| document | `urn:knowledge:document:source:{s}:id:{d}` | alias rule | onto the underlying resource: the source declaration's `knowledge:documentBase` followed by `{d}`, a pass-through in the target's media type; cached under the declaration's and the target's threads. Over files in the config home today (`urn:knowledge:file:path:…`); `urn:iki:ledger:item:N` and `urn:repo:{repo}:file:…` targets are ledger #3857 | **live** (files), planned, ledger #3857 |
| lift | `urn:knowledge:lift:document:{d}` | transreption | the source's document as RDF: the lift its declaration names (`knowledge:lift`, issued with `src={d}` under the caller's capability, or the document itself when it is already RDF and none is declared) with its `knowledge:mapping` applied, a SPARQL CONSTRUCT run by `urn:sparql:construct`; at most 10,000 statements; cached under the document's and the mapping's threads. Which lift answers (ikigai-markdown's, ikigai-html, a PDF text transreptor, R2RML) is the host's binding and the declaration's choice | **live** (ledger #4800); the lifts themselves are ledger #3857, #3860, #3861 |
| structure | `urn:knowledge:structure:document:{d}` | alias rule | the lift's own answer for the document before any mapping, N-Triples: what the mapping runs over | **live** (ledger #4800) |
| source graph | `urn:knowledge:graph:source:{s}` | **ATOM** (the store's named graph) and a Sink | ingest: the source's documents' lifts in one named graph, each document's triples replaced when it changes and removed when it is gone, recorded in `urn:knowledge:record:source:{s}`; answers counts; never writes a file, and `knowledge:mode` is answered and enforced by whatever writes | **live** (ledger #4800) |
| chunking rule | `urn:knowledge:chunking:name:{n}` | **ATOM** (config) | a Turtle file in the config home, `knowledge/chunking/{n}.ttl`: paragraphs packed into passages of at most `knowledge:maxCharacters` | **live** |
| chunk list | `urn:knowledge:chunk:document:{d}:chunking:{n}` | list of names | a document's passages under a rule, in document order; cached under the document's and the rule's threads. Over files in the config home and source documents over them today; a lifted document's passages are the blocks its lift gives with character ranges (ledger #4800); repository trees are ledger #3857 | **live** (files), planned, ledger #3857 |
| passage | `urn:knowledge:passage:document:{d}:range:{start}-{end}` | composition | a slice of the document's text, in characters, end exclusive; graph faces carry its cited range and stated source terms. Over files in the config home today; a slice of the lift's text once lifts land | **live** (files), planned, ledger #3857 |
| revision | `urn:knowledge:revision:document:{d}` | tiny pure function, and a Sink | the BLAKE3 digest of the document's text, tagged `blake3-{hex}`; `Sink` archives the text, content-addressed, at `urn:knowledge:file:path:revision/{r}.txt`, never overwriting one. Over files in the config home today; a repository commit is ledger #3049 | **live** (files) |
| passage as of a revision | `urn:knowledge:passage:revision:{r}:document:{d}:range:{start}-{end}` | tiny pure function | the text of revision `{r}`, from the document, its archive or the host's verdict store, checked against `{r}`; its Turtle face a Web Annotation target with quote and position selectors and `knowledge:currentPassage`; behind a persistent HTTP IRI that ikigai-name 302s to it (above) | **live** (files) |
| prompt | `urn:knowledge:prompt:name:{n}` | resource | a text file in the config home, `knowledge/prompt/{n}.txt`, golden-threaded; the extraction prompt a draft is told. The decision trail's and the answer's prompts are still constants, ledger #3859 | **live** (extraction) |
| ontology | `urn:knowledge:ontology:name:{n}` | resource | SHACL shapes the extracted entities and relations must satisfy: a Turtle file in the config home, `knowledge/ontology/{n}.ttl`, each blank node named under the ontology | **live** |
| draft | `urn:knowledge:draft:passage:{p}:model:{m}` (`prompt=`, `ontology=`, `corpus=`) | composition | `urn:llm:ask` over passage and prompt; what the corpus already states left out; the rest SHACL-checked against the ontology through `urn:shacl:validate`; served as one `oa:` annotation whose body is the draft's own named graph, with `prov:wasGeneratedBy` and the model, labeled `knowledge:inferred` in every face; cacheable by input | **live** (ledger #3858) |
| verdict | `urn:knowledge:verdict:draft:{x}` | **ATOM** | a person's accept, reject, correction or retraction, each superseding the last, in the host's verdict store, apart from everything derived and replayed over it (holds, or orphaned when its passage is gone or changed), citing the passage judged as of its document's revision; sealed from models: a principal declared `prov:Person` only. ikigai-judge's correction loop and `sameAs` verdicts are planned | **live** (ledger #3858) |
| entity | `urn:knowledge:entity:id:{e}` (`corpus=`) | generic composer | SPARQL CONSTRUCT over the corpus's graphs the caller may read, closed over `owl:sameAs` by a property path. Over the work ledger's structured graphs today; the closure over accepted verdicts, and ikigai-reason's closure, are planned (ledger #3858) | **live** (ledger), planned #3858 |
| graph | `urn:knowledge:graph:corpus:{c}` | list of names | the named graphs of a corpus that exist and the caller may read, for `graph=` sources | **live** |
| neighborhood | `urn:knowledge:neighborhood:entity:{e}:depth:{n}` (`corpus=`, `nodes=`) | generic composer | a bounded SPARQL CONSTRUCT walk: a depth (1 to 3) and a node budget (default 100, at most 1000) | **live** |
| decision trail | `urn:knowledge:trail:corpus:{c}` (`topic=`, `nodes=`); the answer is `urn:knowledge:trail:corpus:{c}:topic:{digest}` (`{digest}` the hex BLAKE3 of the topic) | composition | over a structured corpus: label match (SPARQL), the linked entities' neighborhoods, `urn:llm:ask` over their passages, then the citation check; claims as `oa:` annotations with quote and position selectors; abstains when nothing is grounded. The question-addressed `answer` below generalizes it to prose sources | **live** (ledger #3888) |
| trail annotation and its components | `urn:knowledge:trail:corpus:{c}:topic:{digest}#claim-{digest}-{n}` with `-target`, `-quote` and `-position` suffixes for its components | output IRIs | the digest covers the topic, claim text, cited passage IRI, exact quote and character range; `n` is the claim's one-based position, distinguishing duplicates | **live** (in Turtle output) |
| disagreement | `urn:knowledge:disagreement:entity:{e}` | generic composer | SPARQL: functional properties with more than one value, each with its sources and their authority ranks; one shape shared with ikigai-judge, designed in [docs/design/disagreement.md](docs/design/disagreement.md) (ledger #3891) | planned, ledger #3859 |
| question | `urn:knowledge:question:hash:{h}` | resource | the question text and its corpus, content-addressed | planned, ledger #3859 |
| link | `urn:knowledge:link:question:{h}` | composition | the entities a question names: label match first (SPARQL), a model's draft only as residual | planned, ledger #3859 |
| context | `urn:knowledge:context:question:{h}` | list of names | the linked entities' neighborhoods, plus the nearest passages from `urn:vector:nearest` | planned, ledger #3859 |
| answer | `urn:knowledge:answer:question:{h}` | composition | `urn:llm:ask` over context and the answer prompt, then a citation check: every claim names a passage in the context, which the caller may read. Text, Turtle and JSON-LD faces | planned, ledger #3859 |
| citation | `urn:knowledge:citation:answer:{h}` | generic composer | the answer's `oa:` annotations, each targeting a passage with its selectors | planned, ledger #3859 |

A citation is a [Web Annotation](https://www.w3.org/TR/annotation-model/) whose target is a
passage, located by a `TextQuoteSelector` and a `TextPositionSelector` (page, character range).
Lifts conform to the vocabularies the data already speaks (Dublin Core, SKOS, schema.org, BIBO)
rather than inventing one.

### ikigai-vector (a separate module, pluggable)

Vector search is its own module, with backends behind one contract. Its design is ledger #3855,
written up in [docs/vector-design.md](docs/vector-design.md).

| Set | Name | Kind | How | Status |
|---|---|---|---|---|
| index declaration | `urn:vector:declaration:index:{n}` | **ATOM** (config) | a Turtle file in the config home: the index's backend (`flat` first), its embedding model and its dimensions; sealed from models | planned, ledger #3855 |
| index | `urn:vector:index:name:{n}` | **ATOM** (a materialized cache) | the vectors of a set of passages, held by a backend chosen by configuration (an in-process index first; an external service mounted later): one contract, backends behind it. Rebuildable from its inputs at any time | planned, ledger #3855 |
| embedding | `urn:vector:embedding:model:{m}:hash:{h}` | composition | an embedding call through ikigai-llm; pure, cacheable by text hash and model | planned, ledger #3855 |
| member | `urn:vector:member:index:{n}:passage:{p}` | Sink edge | added when a passage appears, removed when its thread is cut | planned, ledger #3855 |
| nearest | `urn:vector:nearest:index:{n}` (`text=`, `k=`) | composition | the backend's query; hangs on the index's thread; answers passage names, never text | planned, ledger #3855 |

### Corridors and sealed names

- **Corpus.** A corridor per corpus, each binding its own store graphs and index. The first is
  repositories, docs and the work ledger; the second is a rebuilt semantic CMS of notes,
  presentations, a reference library and bookmarks (ledger #3862).
- **Capability.** The caller's capability decides which named graphs exist for the request.
  There is nothing to filter afterward.
- **Temporal (as-of).** "What did we know on 2026-10-01": git history and the ledger's
  append-only record make this real for the first corpus, as an as-of corridor over the lifts.
  A passage as of a revision is the first piece: one cited passage, pinned by its document's
  digest and archived when it is cited.
- **Model.** Which model drafts is context, never an argument threaded everywhere.
- **Sealed.** Verdicts (no model writes one: a principal the host's verdict store
  declares a person only), source declarations (configuration, not a model's
  choice), and the citation check (no answer bypasses it).

### Views

Composition produces data (ikigai-ui's renderer-neutral model), never code in a renderer, and a
view is a query plus a renderer. The lenses: an entity card, a passage with its cited range
highlighted, the disagreement list, and an answer with its citations.

### Code that cannot be a composition, and why

- **The chunker:** a tiny pure function; the rule it follows is a resource.
- **The PDF and slide text transreptor:** needs a vetted extraction crate, and must keep page and
  character offsets or citations lose their target.
- **The R2RML/RML engine:** a W3C standard. A vetted crate if one exists; otherwise implemented
  once, in its natural home, with the W3C test cases as vectors.
- **The vector backend:** stateful by nature.
- **The citation check:** a tiny pure function over the answer and the context list.

Everything else is SPARQL, templates, `urn:llm:ask` and lists of names. If the answer assembly
wants Rust, an s-expression program is tried first, and the reason it fell short is written
down.

**As built today:** the source declaration is the one atom. Its endpoint reads the file through
the kernel, parses it with the RDF library (oxttl) and writes each face back with it. The graph
list, the entity and the neighborhood are SPARQL through ikigai-store's narrow doors; the only
code beyond the queries is reading the corpus and source files, and the neighborhood's
breadth-first loop, which keeps the node budget (one CONSTRUCT cannot count nodes as it walks). The
decision trail adds the citation check, a small pure function over the draft and the
passages, and the parsing of the draft's claim blocks; its link is a SPARQL CONSTRUCT and its
context is the neighborhood's walk. A model's draft is `urn:llm:ask` and `urn:shacl:validate`;
the code beyond them parses the reply, removes what the check reports, and writes the
annotation. A verdict is a second atom: the code reads and appends its acts, checks the
writer is a declared person, and compares digests on replay.

## Accessibility

What this crate emits that people read, the rules that output follows and how it is tested are
in [ACCESSIBILITY.md](ACCESSIBILITY.md).

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT) at your option.
