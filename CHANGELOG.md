# Changelog

## Unreleased

### Tests

- The core 0.5 cascade's test-only aliases are gone: ikigai-name 0.10.0 and ikigai-shacl 0.8.1 are
  bound directly on core 0.5 again, with no `ikigai-core-03` alias or SHACL bridge (ledger
  number 4651).

### Minor

- A source declares how its documents are lifted, mapped, chosen and kept (ledger #4800):
  `knowledge:lift`, `knowledge:mapping`, `knowledge:include` and `knowledge:mode`. New names:
  `urn:knowledge:structure:document:{d}` (a document's structure) and
  `urn:knowledge:lift:document:{d}` (the structure with the mapping applied). A `Sink` on
  `urn:knowledge:graph:source:{s}` ingests a source into its one graph, lifting only what
  changed, with its record at `urn:knowledge:record:source:{s}`. A document that cannot be
  lifted is left out and counted. Bounds, refused in words: 10,000 statements a document,
  10,000 documents an ingest, 8 MiB of RDF. A declaration with none of the new terms behaves
  as before. New dependency: `globset`.
- Each topic's trail answer has its own name, `urn:knowledge:trail:corpus:{c}:topic:{digest}`,
  `{digest}` the hex BLAKE3 of the topic text as given (ledger #4926). Before, every topic's
  answer was the one node `urn:knowledge:trail:corpus:{c}`, so answers to two topics made
  conflicting statements about it (abstained, and kept claims). The keyed name carries
  `knowledge:abstained`, `knowledge:removedClaims` and `knowledge:truncated`, and every
  annotation is `dcterms:isPartOf` it; annotation IRIs are now fragments of it. The trail
  endpoint's description (Meta, the catalog) names the keyed form, says it is asked with
  `topic=`, and that a digest which is not the topic's is refused. New: `trail_answer_iri`,
  `TRAIL_TOPIC_TEMPLATE`.
- The answer is now cacheable, so each topic is its own cache entry. An answer that abstains
  before drafting never calls the model, so it is now cached outright; one that drafted is
  cached only when the model door's answer is, because uncacheability propagates.
- The old name with `topic=` still works for one release and answers the same graph with the
  keyed subject. It goes away after that release.

### Patch

- Document mappings now query only the listed structure (`dataset=listed`), so the SPARQL
  engine's bundled vocabulary no longer contributes statements to a lift (ledger #5678).

- Builds for wasm32 again on a fresh resolve.
- RDF this crate parses is bounded in triple-term depth before the parse (ledger #4804): a
  person's correction (`content=`), a verdict read back from the host's verdict store, an
  ontology file, a model's drafted answer, the SHACL report and the store's N-Triples answer
  to a CONSTRUCT. Nesting RDF 1.2 triple terms (`<<( … )>>`, `<< … >>`) more than 64 deep is
  refused in words: "… nests its RDF triple terms more than 64 deep, the most this crate
  parses: it was refused before any parse; flatten the nesting", as `InvalidArgument` naming
  `content` for a correction and as `Endpoint` for the other five. Before, such text overflowed
  a door's stack and ABORTED the host process: a correction 20,000 levels deep (about 600 KB)
  did it from a single request. The scan is ikigai-rdf's `check_turtle_nesting` (a new
  dependency, ikigai-rdf 0.7, default features off), and every parse after it stops at the
  parser's first error, as that scan requires.

#### Upgrading

Bind ikigai-sparql 0.7.4 or later. Older engines silently ignore `dataset=listed`. To refresh
previously ingested mappings, change the mapping text (for example, add a SPARQL comment)
and ingest again. An unchanged mapping and document reuse the recorded statements.

Trail answers are computed, so nothing persisted changes for them. A consumer that stored the
old trail subject or annotation IRIs sees new ones; read the subject from the keyed name
`urn:knowledge:trail:corpus:{c}:topic:{digest}`. Because the subject IRI changes, this is a
minor version under 0.x even though every old caller still gets an answer.

For the nesting bound, nothing persisted changes either. A verdict in a host's verdict store, or an ontology file, that an
older release wrote or read and that nests triple terms more than 64 deep is now refused in
words where it aborted the process before; flatten it, or remove it from the store.
