# Changelog

## Unreleased

### Patch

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

Nothing persisted changes. A verdict in a host's verdict store, or an ontology file, that an
older release wrote or read and that nests triple terms more than 64 deep is now refused in
words where it aborted the process before; flatten it, or remove it from the store.
