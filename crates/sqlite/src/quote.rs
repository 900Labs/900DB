//! Identifier quoting (no string interpolation).
//!
//! adapter-contract §"Generated browsing": identifiers are quoted
//! segment-by-segment by the adapter; scalar values are bound as typed
//! parameters, never interpolated. This module implements the ONLY escaping
//! SQLite defines for a quoted identifier: each segment is wrapped in double
//! quotes and any embedded double-quote is doubled. The adapter uses this for
//! its own metadata queries (e.g. `PRAGMA table_xinfo("<name>")`) where a bind
//! parameter is not accepted by the PRAGMA grammar. User-supplied SQL in an
//! [`db900db_connectors::ExecuteRequest`] is run verbatim and binds its
//! parameters via `?` placeholders (typed), never via identifier interpolation.

/// Quote a single identifier segment for safe embedding in a SQL statement.
///
/// Wraps `ident` in `"..."` and doubles any embedded `"`. This is injection-safe
/// regardless of the identifier's content (which is engine-supplied, untrusted).
pub fn quote_identifier(ident: &str) -> String {
    let mut out = String::with_capacity(ident.len() + 2);
    out.push('"');
    for ch in ident.chars() {
        if ch == '"' {
            out.push('"');
            out.push('"');
        } else {
            out.push(ch);
        }
    }
    out.push('"');
    out
}

/// Quote a schema-qualified name segment-by-segment: `"schema"."name"`. If
/// `schema` is `None` or empty, only the name segment is quoted.
pub fn quote_qualified(schema: Option<&str>, name: &str) -> String {
    match schema {
        Some(s) if !s.is_empty() => {
            format!("{}.{}", quote_identifier(s), quote_identifier(name))
        }
        _ => quote_identifier(name),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_identifier_quoted() {
        assert_eq!(quote_identifier("synthetic_tbl"), "\"synthetic_tbl\"");
    }

    #[test]
    fn embedded_quote_is_doubled() {
        assert_eq!(quote_identifier("a\"b"), "\"a\"\"b\"");
    }

    #[test]
    fn qualified_quotes_each_segment() {
        assert_eq!(quote_qualified(Some("main"), "tbl"), "\"main\".\"tbl\"");
        assert_eq!(quote_qualified(None, "tbl"), "\"tbl\"");
        assert_eq!(quote_qualified(Some(""), "tbl"), "\"tbl\"");
    }

    #[test]
    fn injection_attempt_is_neutralized() {
        // A malicious object name must become a SINGLE quoted identifier token.
        // Quoting does not erase the payload text; it DOUBLES the embedded quote
        // and wraps everything in one balanced identifier, so SQLite parses the
        // whole thing as one name (never as `...; DROP TABLE ...`).
        let evil = "x\"; DROP TABLE y; --";
        let q = quote_identifier(evil);
        assert!(q.starts_with('"'));
        assert!(q.ends_with('"'));
        // The exact safe form: outer quotes + the inner quote doubled.
        assert_eq!(q, "\"x\"\"; DROP TABLE y; --\"");
        // Invariant: an even number of quotes (balanced) and the only way the
        // identifier can close is at the very end.
        assert_eq!(q.matches('"').count() % 2, 0);
        // Round-trip: SQLite's unquoting (strip outer quotes, halve doubles)
        // recovers the original identifier verbatim.
        let inner = &q[1..q.len() - 1];
        let recovered: String = inner.replace("\"\"", "\"");
        assert_eq!(recovered, evil);
    }

    #[test]
    fn empty_identifier_is_still_quoted() {
        assert_eq!(quote_identifier(""), "\"\"");
    }
}
