//! RDF this crate parses is bounded in triple-term DEPTH before the parse (ledger #4804).
//!
//! With RDF 1.2 on (which a host's build turns on whenever any crate in it does: Cargo
//! unifies features), oxttl copies a nested triple term (`<<( … )>>`, `<< … >>`) recursively,
//! once per level, while it parses. So a correction whose `content` nests 20,000 levels (about
//! 600 KB) overflowed a door's 2 MiB stack and ABORTED the host: an abort cannot be caught,
//! and every caller of that host lost its door. The same held for a stored verdict, an
//! ontology file, a model's reply, a SHACL report and the store's N-Triples answer
//! (`tests/draft.rs`, `tests/ledger.rs`, each in a child process on a 2 MiB thread).
//!
//! Every such parse calls [`depth_bounded`] first. It is NOT a scanner of its own: the depth is
//! `ikigai_rdf::check_turtle_nesting`, the ecosystem's one scan, which reads the text the way
//! oxttl's lexer does (strings, IRIs, comments, escapes) in one pass with no recursion. Its
//! contract, which every caller here keeps: the parse after it stops at the parser's FIRST
//! error (`?` in the loop, or a collected `Result`), because oxttl's N-Triples parser would
//! otherwise resume on the next line, which the scan may have read as part of a string.

/// How deep the RDF this crate parses may nest triple terms, counted once per `<<`:
/// `ikigai_rdf::MAX_TURTLE_NESTING`, the same number as ikigai-store's SPARQL nesting bound.
/// `[`, `(` and `{` are not counted: oxttl parses them with an explicit stack.
pub(crate) const RDF_DEPTH: usize = ikigai_rdf::MAX_TURTLE_NESTING;

/// `Err` with the refusal, in words, when `bytes` (Turtle, N-Triples or a fragment of either)
/// nests triple terms past [`RDF_DEPTH`]; `what` names the text at the head of the sentence.
/// The caller words the error kind: `InvalidArgument` for a request's argument, `Endpoint`
/// for what a file, the store, a model or a validator answered.
pub(crate) fn depth_bounded(bytes: &[u8], what: &str) -> std::result::Result<(), String> {
    // The scan decides only on ASCII bytes, so a lossy decode reads the same.
    match ikigai_rdf::check_turtle_nesting(&String::from_utf8_lossy(bytes), "rdf") {
        Ok(()) => Ok(()),
        Err(_) => Err(format!(
            "{what} nests its RDF triple terms more than {RDF_DEPTH} deep, the most this crate \
             parses: it was refused before any parse; flatten the nesting"
        )),
    }
}
