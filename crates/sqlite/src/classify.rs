//! SQLite statement classification: the M1 dialect-aware write/DDL classifier
//! (DEC-0003, BUILD-SPEC §3.1 "Writes and schema").
//!
//! [`classify`] is a PURE function: no I/O, no logging, and no panic on any
//! `&str` (every index derives from the same linear scan that produced it). It
//! tokenizes SQL the way SQLite lexes it — whitespace (including CRLF), `--`
//! line comments, `/* */` block comments (SQLite block comments do NOT nest:
//! the first `*/` closes), `'…'` string literals with `''` escapes, `"…"`
//! quoted identifiers with `""` escapes, `` `…` `` and `[…]` quoted
//! identifiers, UTF-8 BOMs at token boundaries, and leading semicolons. It
//! matches significant keywords case-insensitively:
//!
//! - [`StatementClass::ReadOnly`] — `SELECT` / `VALUES`, including reads
//!   prefixed with `WITH`, `EXPLAIN`, or `EXPLAIN QUERY PLAN`.
//! - [`StatementClass::DataWrite`] — `INSERT` / `UPDATE` / `DELETE` /
//!   `REPLACE`.
//! - [`StatementClass::SchemaChange`] — `CREATE` / `ALTER` / `DROP`.
//! - [`StatementClass::Admin`] — `PRAGMA`, `ATTACH`, `DETACH`, `VACUUM`,
//!   `ANALYZE`, `REINDEX`, `BEGIN`, `COMMIT`, `ROLLBACK`, `END`, `SAVEPOINT`,
//!   `RELEASE` (connection-level verbs, never row-returning reads).
//! - [`StatementClass::Unknown`] — anything else (bare identifiers, leading
//!   punctuation or digits, unicode look-alike keywords, empty or comment-only
//!   input). Per DEC-0003, unknown fails into the stricter mutation barrier.
//!
//! ## Fail-closed rules
//!
//! - **CTE resolution**: a `WITH`-prefixed statement is classified by its
//!   PRIMARY statement verb (the statement after the CTE definitions), so
//!   `WITH x AS (…) INSERT INTO t …` is [`StatementClass::DataWrite`], never
//!   ReadOnly, while `WITH x AS (…) SELECT …` stays
//!   [`StatementClass::ReadOnly`]. A `WITH` that does not match the strict CTE
//!   shape (comma-separated definitions, optional column list, optional
//!   `AS [NOT] MATERIALIZED`, balanced parentheses) resolves to
//!   [`StatementClass::Unknown`].
//! - **Explain plans**: `EXPLAIN` and `EXPLAIN QUERY PLAN` admit only wrapped
//!   `SELECT` or `VALUES` reads, including those with a resolved CTE prefix.
//!   Other or unresolved statements resolve to [`StatementClass::Unknown`]
//!   so the read gate can refuse them before SQLite prepares the statement.
//! - **Multi-statement**: BUILD-SPEC §3.1 runs ONE native statement per
//!   request and forbids naive semicolon splitting. If any significant token
//!   follows the first statement (outside literals and comments; trailing
//!   semicolons are ignored), `multi_statement` is `true` and the class is
//!   forced to [`StatementClass::Unknown`]. The input is rejected, never
//!   split.
//! - **Destructive detection** (SPRINT-023b): [`Classification::destructive`]
//!   is `true` for every [`StatementClass::SchemaChange`] and for a
//!   [`StatementClass::DataWrite`] whose primary verb is `REPLACE`, an
//!   `UPDATE`/`DELETE` without a TOP-LEVEL `WHERE`, or an `INSERT` with
//!   `OR REPLACE` or any top-level `ON CONFLICT … DO UPDATE` arm. "Top-level" is a
//!   paren-depth-0 scan of the significant tokens past the primary verb: a
//!   `WHERE` inside a subquery (`IN (SELECT … WHERE …)`), inside a CTE body,
//!   inside a string literal, or inside a quoted identifier NEVER qualifies a
//!   mutation. For multi-statement input the flag still reports the FIRST
//!   statement's analysis (fail-closed display); execution paths refuse
//!   multi-statement input regardless.
//! - **Primary verb whitelist** (SPRINT-023a INFO finding):
//!   [`Classification::primary_verb`] returns the keyword-table verb ONLY for
//!   non-`Unknown` classes and `None` for `Unknown`, because
//!   [`Classification::first_keyword`] on an `Unknown` classification may echo
//!   an arbitrary leading user word that must never be used as confirmation
//!   or error evidence.
//!
//! ## Scope note
//!
//! The `StatementClass -> OperationKind` mapping for the session mutation
//! barrier is deliberately NOT landed here: `OperationKind` lives in
//! `db900db-core`, and engine adapters depend inward on the connector
//! interfaces only (system-architecture "Dependency direction"), so this crate
//! cannot name that type without a new dependency, which the SPRINT-023a
//! contract forbids. See the SPRINT-023a verification record for resolution
//! options.

/// The class of ONE SQLite statement (DEC-0003 / BUILD-SPEC §3.1 categories).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatementClass {
    /// Row-returning `SELECT` or `VALUES` read, with supported prefixes.
    ReadOnly,
    /// Data mutation: `INSERT` / `UPDATE` / `DELETE` / `REPLACE`.
    DataWrite,
    /// Schema mutation: `CREATE` / `ALTER` / `DROP`.
    SchemaChange,
    /// Connection-level verb: `PRAGMA`, `ATTACH`, `DETACH`, `VACUUM`,
    /// `ANALYZE`, `REINDEX`, transaction control (`BEGIN`/`COMMIT`/
    /// `ROLLBACK`/`END`/`SAVEPOINT`/`RELEASE`).
    Admin,
    /// Not confidently classifiable (unknown verb, malformed CTE shape,
    /// multi-statement input, empty/comment-only text). Fail-closed: callers
    /// must treat this as the strictest mutation barrier, never as a read.
    Unknown,
}

/// The result of [`classify`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classification {
    /// The statement class. [`StatementClass::Unknown`] whenever the input is
    /// empty, unclassifiable, or multi-statement.
    pub class: StatementClass,
    /// The ASCII-uppercased keyword that determined the class: the first
    /// significant word of the first statement and, for a `WITH` statement in
    /// the resolved CTE shape, the primary statement verb after the CTE
    /// definitions. For an `EXPLAIN` wrapper, this is `EXPLAIN`. `None` when
    /// there is no leading word token. Use [`Self::primary_verb`] for safe
    /// confirmation or error evidence.
    pub first_keyword: Option<String>,
    /// True when any significant token follows the first statement. The class
    /// is forced to [`StatementClass::Unknown`] in that case.
    pub multi_statement: bool,
    /// True when the FIRST statement is a schema change, a `REPLACE`, an
    /// `UPDATE`/`DELETE` without a top-level `WHERE`, or an `INSERT` with a
    /// row-replacing conflict action (see the module docs). `false` for reads,
    /// admin verbs, and unknown classes. Multi-statement input reports the
    /// first statement's analysis and is refused by every execution path.
    pub destructive: bool,
}

impl Classification {
    /// The keyword-table primary verb of the classified statement, or `None`
    /// for [`StatementClass::Unknown`].
    ///
    /// This is the SPRINT-023a INFO whitelist fix: `first_keyword` on an
    /// `Unknown` classification can carry an arbitrary leading user word, so
    /// callers MUST use this accessor — never `first_keyword` — when the verb
    /// becomes confirmation or error evidence. A non-`Unknown` class always
    /// has a recognized, classifier-owned verb.
    pub fn primary_verb(&self) -> Option<&str> {
        match self.class {
            StatementClass::Unknown => None,
            _ => self.first_keyword.as_deref(),
        }
    }
}

/// Classify one SQLite statement (pure, fail-closed, never panics).
///
/// See the module docs for the keyword table, tokenizer coverage, CTE
/// resolution, and the multi-statement rule.
pub fn classify(sql: &str) -> Classification {
    let tokens = tokenize(sql);
    let mut start = 0;
    while start < tokens.len() && tokens[start] == Token::Semi {
        start += 1;
    }
    if start == tokens.len() {
        return Classification {
            class: StatementClass::Unknown,
            first_keyword: None,
            multi_statement: false,
            destructive: false,
        };
    }
    let end = tokens[start..]
        .iter()
        .position(|t| *t == Token::Semi)
        .map_or(tokens.len(), |p| start + p);
    let rest: &[Token] = if end < tokens.len() {
        &tokens[end + 1..]
    } else {
        &[]
    };
    let multi = rest.iter().any(|t| *t != Token::Semi);
    let analyzed = classify_statement(&tokens[start..end]);
    let class = if multi {
        StatementClass::Unknown
    } else {
        analyzed.class
    };
    Classification {
        class,
        first_keyword: analyzed.first_keyword,
        multi_statement: multi,
        // Destructive is computed from the FIRST statement's own class/verb
        // (before the multi-statement forcing) so multi-statement review
        // output stays fail-closed for the display path.
        destructive: analyzed.destructive,
    }
}

/// A significant SQLite token. Literals and quoted identifiers are opaque:
/// their content can never influence classification or statement boundaries.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    /// A bare word: run of ASCII alphanumerics, `_`, `$`, or any non-ASCII
    /// character (so unicode look-alike keywords form one word that cannot
    /// equal an ASCII keyword).
    Word(String),
    /// A consumed string literal or quoted identifier (content discarded).
    Literal,
    /// Any single significant punctuation character.
    Punct(char),
    /// A statement separator `;` outside literals and comments.
    Semi,
}

/// Tokenize `sql`, skipping whitespace and comments and collapsing literals
/// and quoted identifiers into opaque [`Token::Literal`]s.
fn tokenize(sql: &str) -> Vec<Token> {
    let chars: Vec<char> = sql.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        // SQLite skips a UTF-8 BOM at the start of a token. A BOM within a
        // word already being scanned is part of that identifier.
        if c.is_whitespace() || c == '\u{feff}' {
            i += 1;
        } else if c == '-' && chars.get(i + 1) == Some(&'-') {
            i += 2;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && chars.get(i + 1) == Some(&'*') {
            i += 2;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    i += 2;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                // Unterminated block comment consumes the rest of the input
                // (nothing after it can classify or separate statements).
                break;
            }
        } else if c == '\'' || c == '"' || c == '`' {
            i = scan_quoted(&chars, i, c, true);
            tokens.push(Token::Literal);
        } else if c == '[' {
            i += 1;
            while i < chars.len() && chars[i] != ']' {
                i += 1;
            }
            if i < chars.len() {
                i += 1;
            }
            tokens.push(Token::Literal);
        } else if c == ';' {
            tokens.push(Token::Semi);
            i += 1;
        } else if is_word_char(c) {
            let start = i;
            while i < chars.len() && is_word_char(chars[i]) {
                i += 1;
            }
            tokens.push(Token::Word(chars[start..i].iter().collect()));
        } else {
            tokens.push(Token::Punct(c));
            i += 1;
        }
    }
    tokens
}

/// True for characters that may appear in a bare word token.
fn is_word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$' || !c.is_ascii()
}

/// Scan a `'…'` / `"…"` / `` `…` `` token starting at `open` (the quote
/// character). With `doubled_escape`, a doubled quote is an escape and the
/// token continues; the scan always terminates (at the closing quote or end of
/// input), so it can never panic or loop forever.
fn scan_quoted(chars: &[char], open: usize, quote: char, doubled_escape: bool) -> usize {
    let mut i = open + 1;
    while i < chars.len() {
        if chars[i] == quote {
            if doubled_escape && chars.get(i + 1) == Some(&quote) {
                i += 2;
                continue;
            }
            return i + 1;
        }
        i += 1;
    }
    chars.len()
}

/// The classification of ONE statement plus the internal evidence the
/// destructive rule needs (the primary verb's token index within the
/// statement).
struct AnalyzedStatement {
    class: StatementClass,
    first_keyword: Option<String>,
    destructive: bool,
}

/// Classify one statement from its significant tokens.
fn classify_statement(stmt: &[Token]) -> AnalyzedStatement {
    let first = match stmt.first() {
        Some(Token::Word(w)) => w.to_ascii_uppercase(),
        _ => {
            return AnalyzedStatement {
                class: StatementClass::Unknown,
                first_keyword: None,
                destructive: false,
            }
        }
    };
    if first == "WITH" {
        return match resolve_with(stmt) {
            Some((class, verb, verb_index)) => AnalyzedStatement {
                destructive: destructive_of(class, &verb, stmt, verb_index),
                first_keyword: Some(verb),
                class,
            },
            None => AnalyzedStatement {
                class: StatementClass::Unknown,
                first_keyword: Some(first),
                destructive: false,
            },
        };
    }
    let class = match first.as_str() {
        "EXPLAIN" if explains_read(&stmt[1..]) => StatementClass::ReadOnly,
        _ => keyword_class(&first),
    };
    AnalyzedStatement {
        destructive: destructive_of(class, &first, stmt, 0),
        first_keyword: Some(first),
        class,
    }
}

/// Recognize a read after `EXPLAIN` or `EXPLAIN QUERY PLAN` without preparing
/// SQL. This validates the wrapper and primary verb. SQLite validates the
/// underlying read syntax when it prepares an admitted statement.
fn explains_read(tokens: &[Token]) -> bool {
    let wrapped = if is_word(tokens.first(), "QUERY") && is_word(tokens.get(1), "PLAN") {
        &tokens[2..]
    } else {
        tokens
    };
    if is_word(wrapped.first(), "WITH") {
        return matches!(resolve_with(wrapped), Some((StatementClass::ReadOnly, _, index))
            if wrapped.get(index + 1).is_some());
    }
    wrapped.len() > 1 && (is_word(wrapped.first(), "SELECT") || is_word(wrapped.first(), "VALUES"))
}

/// True when a mutation statement must carry the stronger typed confirmation
/// (DEC-0003 / BUILD-SPEC §3.1 "stronger typed confirmation for
/// destructive/unqualified/bulk operations"):
/// - every schema change (CREATE/ALTER/DROP) is destructive;
/// - `REPLACE` is destructive (delete+insert semantics affect existing rows);
/// - `UPDATE`/`DELETE` are destructive iff they have NO top-level `WHERE`;
/// - `INSERT` is destructive iff it carries a row-replacing conflict clause
///   (`INSERT OR REPLACE`, or `ON CONFLICT ... DO UPDATE` at paren depth 0 —
///   SPRINT-024 M4); plain inserts and the non-replacing conflict actions
///   (`OR ABORT/FAIL/IGNORE/ROLLBACK`, `DO NOTHING`) stay non-destructive.
fn destructive_of(class: StatementClass, verb: &str, stmt: &[Token], verb_index: usize) -> bool {
    match class {
        StatementClass::SchemaChange => true,
        StatementClass::DataWrite => match verb {
            "REPLACE" => true,
            "UPDATE" | "DELETE" => !has_top_level_where(stmt, verb_index),
            "INSERT" => insert_has_replacing_conflict(stmt, verb_index),
            _ => false,
        },
        _ => false,
    }
}

/// True when an `INSERT` statement replaces existing rows (SPRINT-024 M4).
///
/// Both scans run over the significant tokens AFTER the primary verb with a
/// paren-depth counter, so conflict-looking text inside a literal, a quoted
/// identifier, a column/value list, a subquery, or a CTE body never counts:
///
/// - `INSERT OR REPLACE` — the `OR <action>` clause sits immediately after the
///   verb; only `REPLACE` replaces rows (`OR ABORT/FAIL/IGNORE/ROLLBACK` do
///   not change the insert semantics).
/// - `ON CONFLICT ... DO UPDATE` at depth 0 — an upsert that rewrites the
///   conflicting row. `DO NOTHING` leaves existing rows untouched and stays
///   non-destructive. The conflict target `(cols)` and the `DO UPDATE SET`
///   assignments may contain nested parens; the scan only decides on the
///   depth-0 conflict action. SQLite allows multiple arms, so `DO NOTHING`
///   ends the current arm and scanning continues for subsequent arms. `DO`
///   can be an unquoted SQLite identifier in a conflict-target predicate,
///   so a bare `DO` does not end the scan or reset the arm.
fn insert_has_replacing_conflict(stmt: &[Token], verb_index: usize) -> bool {
    if is_word(stmt.get(verb_index + 1), "OR") && is_word(stmt.get(verb_index + 2), "REPLACE") {
        return true;
    }
    let mut depth: i64 = 0;
    let mut saw_on_conflict = false;
    let mut i = verb_index + 1;
    while i < stmt.len() {
        match &stmt[i] {
            Token::Punct('(') => depth += 1,
            Token::Punct(')') => depth -= 1,
            Token::Word(w) if depth == 0 => {
                if !saw_on_conflict {
                    if w.eq_ignore_ascii_case("ON") && is_word(stmt.get(i + 1), "CONFLICT") {
                        saw_on_conflict = true;
                        i += 1;
                    }
                } else if w.eq_ignore_ascii_case("DO") {
                    if is_word(stmt.get(i + 1), "UPDATE") {
                        return true;
                    }
                    if is_word(stmt.get(i + 1), "NOTHING") {
                        saw_on_conflict = false;
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    false
}

/// True when a `WHERE` word appears at paren depth 0 anywhere after the
/// primary verb token. WHEREs inside subqueries/CTE bodies (depth >= 1), in
/// string literals, or in quoted identifiers are opaque/parenthesized tokens
/// and never count.
fn has_top_level_where(stmt: &[Token], verb_index: usize) -> bool {
    let mut depth: i64 = 0;
    for token in &stmt[verb_index + 1..] {
        match token {
            Token::Punct('(') => depth += 1,
            Token::Punct(')') => depth -= 1,
            Token::Word(w) if depth == 0 && w.eq_ignore_ascii_case("WHERE") => return true,
            _ => {}
        }
    }
    false
}

/// Map an ASCII-uppercased leading keyword to its statement class.
fn keyword_class(keyword: &str) -> StatementClass {
    match keyword {
        "SELECT" | "VALUES" => StatementClass::ReadOnly,
        "INSERT" | "UPDATE" | "DELETE" | "REPLACE" => StatementClass::DataWrite,
        "CREATE" | "ALTER" | "DROP" => StatementClass::SchemaChange,
        "PRAGMA" | "ATTACH" | "DETACH" | "VACUUM" | "ANALYZE" | "REINDEX" | "BEGIN" | "COMMIT"
        | "ROLLBACK" | "END" | "SAVEPOINT" | "RELEASE" => StatementClass::Admin,
        _ => StatementClass::Unknown,
    }
}

/// Resolve a `WITH …` statement to the class of its PRIMARY statement verb:
/// scan past the CTE definitions (`[RECURSIVE] name [(cols)] AS [NOT]
/// MATERIALIZED ( body ) [, …]`) to the leading verb of the statement that
/// follows. Returns the class, the verb, and the verb's token INDEX (the
/// destructive WHERE-scan starts there, so a `WHERE`-looking CTE name or CTE
/// body before the verb can never qualify the mutation). `None` for any shape
/// deviation (fail-closed).
fn resolve_with(stmt: &[Token]) -> Option<(StatementClass, String, usize)> {
    let mut i = 1;
    if is_word(stmt.get(i), "RECURSIVE") {
        i += 1;
    }
    loop {
        match stmt.get(i) {
            Some(Token::Word(_)) | Some(Token::Literal) => i += 1,
            _ => return None,
        }
        if matches!(stmt.get(i), Some(Token::Punct('('))) {
            i = skip_parens(stmt, i)?;
        }
        if !is_word(stmt.get(i), "AS") {
            return None;
        }
        i += 1;
        if is_word(stmt.get(i), "NOT") && is_word(stmt.get(i + 1), "MATERIALIZED") {
            i += 2;
        } else if is_word(stmt.get(i), "MATERIALIZED") {
            i += 1;
        }
        match stmt.get(i) {
            Some(Token::Punct('(')) => i = skip_parens(stmt, i)?,
            _ => return None,
        }
        if matches!(stmt.get(i), Some(Token::Punct(','))) {
            i += 1;
        } else {
            break;
        }
    }
    match stmt.get(i) {
        Some(Token::Word(verb)) => {
            let verb = verb.to_ascii_uppercase();
            Some((keyword_class(&verb), verb, i))
        }
        _ => None,
    }
}

/// True when `token` is the bare word `word` (ASCII case-insensitive).
fn is_word(token: Option<&Token>, word: &str) -> bool {
    matches!(token, Some(Token::Word(w)) if w.eq_ignore_ascii_case(word))
}

/// Skip a balanced `…` group starting at the `(` token `open`. Returns the
/// index after the matching `)`, or `None` when unbalanced (fail-closed).
fn skip_parens(stmt: &[Token], open: usize) -> Option<usize> {
    let mut depth: usize = 0;
    let mut i = open;
    while i < stmt.len() {
        match &stmt[i] {
            Token::Punct('(') => depth += 1,
            Token::Punct(')') => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn class_of(sql: &str) -> StatementClass {
        classify(sql).class
    }

    #[test]
    fn read_only_positive_corpus() {
        for sql in [
            "SELECT 1",
            "select * from t",
            "sElEcT 1",
            "\r\n\t SELECT 1",
            "-- lead\nSELECT 1",
            "/* lead */ SELECT 1",
            "/* lead */ /* second */ VALUES (1)",
            "-- lead\r\nEXPLAIN SELECT 1",
            "VALUES (1), (2)",
            "explain query plan select 1",
            "WITH x AS (SELECT 1) SELECT * FROM x",
            "  /* c */ ; SELECT 1",
        ] {
            assert_eq!(class_of(sql), StatementClass::ReadOnly, "sql: {sql:?}");
            assert!(!classify(sql).multi_statement, "sql: {sql:?}");
        }
    }

    #[test]
    fn explain_admits_supported_wrapped_reads() {
        for sql in [
            "EXPLAIN VALUES (1), (2)",
            "EXPLAIN QUERY PLAN VALUES (1)",
            "EXPLAIN /* wrapper */ QUERY -- plan\nPLAN SELECT ';'",
            "EXPLAIN QUERY PLAN WITH x AS (SELECT 1) SELECT * FROM x",
            "EXPLAIN WITH x AS (VALUES (1)) VALUES (2)",
            "\u{feff}EXPLAIN \u{feff}QUERY \u{feff}PLAN \u{feff}SELECT 1",
        ] {
            let classification = classify(sql);
            assert_eq!(classification.class, StatementClass::ReadOnly, "{sql}");
            assert_eq!(classification.primary_verb(), Some("EXPLAIN"), "{sql}");
            assert!(!classification.multi_statement, "{sql}");
            assert!(!classification.destructive, "{sql}");
        }
    }

    #[test]
    fn explain_rejects_non_reads_and_malformed_wrappers() {
        for sql in [
            "EXPLAIN",
            "EXPLAIN SELECT",
            "EXPLAIN QUERY",
            "EXPLAIN QUERY SELECT 1",
            "EXPLAIN QUERY PLAN",
            "EXPLAIN QUERY PLAN WITH x AS (SELECT 1) SELECT",
            "EXPLAIN QUERY PLAN WITH x AS SELECT 1",
            "EXPLAIN EXPLAIN SELECT 1",
            "EXPLAIN WITH x AS (SELECT 1) EXPLAIN SELECT * FROM x",
            "EXPLAIN \"SELECT\" 1",
            "EXPLAIN PRAGMA user_version",
            "EXPLAIN QUERY PLAN UPDATE t SET value = 2 WHERE id = 1",
            "EXPLAIN WITH x AS (SELECT 1) INSERT INTO t SELECT * FROM x",
            "EXPLAIN QUERY PLAN CREATE TABLE t (id INTEGER)",
            "EXPLAIN\u{feff}SELECT 1",
        ] {
            let classification = classify(sql);
            assert_eq!(classification.class, StatementClass::Unknown, "{sql}");
            assert_eq!(classification.primary_verb(), None, "{sql}");
            assert!(!classification.multi_statement, "{sql}");
        }
        let multi = classify("EXPLAIN QUERY PLAN SELECT 1; VALUES (2)");
        assert_eq!(multi.class, StatementClass::Unknown);
        assert!(multi.multi_statement);
    }

    #[test]
    fn data_write_positive_corpus() {
        for sql in [
            "INSERT INTO t VALUES (1)",
            "iNsErT INTO t VALUES (1)",
            "\r\n\t UPDATE t SET x = 1",
            "-- lead\nDELETE FROM t",
            "/* lead */ REPLACE INTO t VALUES (1)",
            "delete /* interleaved */ from t -- tail\n",
            "update -- c\nt set x = 1",
        ] {
            assert_eq!(class_of(sql), StatementClass::DataWrite, "sql: {sql:?}");
            assert!(!classify(sql).multi_statement, "sql: {sql:?}");
        }
    }

    #[test]
    fn schema_change_positive_corpus() {
        for sql in [
            "CREATE TABLE t (x INTEGER)",
            "cReAtE INDEX i ON t (x)",
            "/* c */ DROP TABLE t",
            "\r\n ALTER TABLE t ADD COLUMN c INTEGER",
            "DROP VIEW IF EXISTS v",
            "CREATE TEMP TRIGGER trg AFTER INSERT ON t BEGIN SELECT 1 END",
            "create temp trigger trg after insert on t begin select 1 end",
        ] {
            assert_eq!(class_of(sql), StatementClass::SchemaChange, "sql: {sql:?}");
        }
        // A trigger body with INNER semicolons is one statement to SQLite's
        // parser, but the classifier's statement boundary is lexical: it sees
        // a second significant token after the first `;` and fails closed
        // into Unknown+multi (rejected, never split). DDL is refused either
        // way this sprint, so the safer class wins.
        let c = classify("CREATE TEMP TRIGGER trg AFTER INSERT ON t BEGIN SELECT 1; END");
        assert_eq!(c.class, StatementClass::Unknown);
        assert!(c.multi_statement);
    }

    #[test]
    fn admin_positive_corpus() {
        for sql in [
            "PRAGMA user_version",
            "PRAGMA writable_schema=ON",
            "pragma writable_schema = ON",
            "ATTACH DATABASE 'x' AS y",
            "\r\n\t ATTACH 'x' AS y",
            "DETACH y",
            "/* lead */ VACUUM",
            "vacuum",
            "ANALYZE",
            "reindex t",
            "BEGIN TRANSACTION",
            "begin",
            "COMMIT",
            "ROLLBACK",
            "END",
            "SAVEPOINT sp",
            "-- lead\nRELEASE sp",
        ] {
            assert_eq!(class_of(sql), StatementClass::Admin, "sql: {sql:?}");
        }
    }

    #[test]
    fn literal_and_quoted_identifier_immunity() {
        for sql in [
            "SELECT 'DROP TABLE t'",
            "SELECT \"INSERT\"",
            "/* INSERT */ SELECT 1",
            "SELECT `DELETE`",
            "SELECT [delete]",
            "SELECT ';' AS semi",
            "SELECT 'it''s ; -- /* not a comment */ DROP' AS hostile",
        ] {
            let c = classify(sql);
            assert_eq!(c.class, StatementClass::ReadOnly, "sql: {sql:?}");
            assert!(!c.multi_statement, "sql: {sql:?}");
        }
        // Mutation keywords inside literals in a mutation statement never
        // soften the class either.
        assert_eq!(class_of("DROP TABLE \"t\""), StatementClass::SchemaChange);
        // A quoted identifier can never be a statement keyword: a statement
        // LEADING with one is not a recognized read form.
        assert_eq!(class_of("\"SELECT\" 1"), StatementClass::Unknown);
    }

    #[test]
    fn comment_hidden_mutations_still_classify() {
        assert_eq!(
            class_of("/* c */ DROP TABLE t"),
            StatementClass::SchemaChange
        );
        assert_eq!(class_of("-- n\nDELETE FROM t"), StatementClass::DataWrite);
        // SQLite block comments do NOT nest: the FIRST `*/` closes the
        // comment, so the trailing ` */` is leading punctuation (a syntax
        // error to the engine). The classifier fails closed to Unknown rather
        // than pretending the second `*/` continues the comment.
        let c = classify("/* /* */ */ DROP TABLE t");
        assert_eq!(c.class, StatementClass::Unknown);
        assert_eq!(c.first_keyword, None);
    }

    #[test]
    fn with_cte_mutation_resolves_to_mutation_class() {
        let c = classify("WITH x AS (SELECT 1) INSERT INTO t SELECT * FROM x");
        assert_eq!(c.class, StatementClass::DataWrite);
        assert_eq!(c.first_keyword.as_deref(), Some("INSERT"));
        assert!(!c.multi_statement);
    }

    #[test]
    fn with_cte_select_stays_read_only() {
        let c = classify("WITH x AS (SELECT 1) SELECT * FROM x");
        assert_eq!(c.class, StatementClass::ReadOnly);
        assert_eq!(c.first_keyword.as_deref(), Some("SELECT"));
        assert!(!c.multi_statement);
    }

    #[test]
    fn with_resolution_shapes() {
        // Recursive CTE with a column list, mutation verb.
        assert_eq!(
            class_of(
                "WITH RECURSIVE c(x) AS (VALUES (1) UNION ALL SELECT x+1 FROM c WHERE x < 5) \
                 DELETE FROM t"
            ),
            StatementClass::DataWrite
        );
        // Nested parens inside the CTE body.
        assert_eq!(
            class_of("WITH x AS (SELECT (SELECT 1) AS y) UPDATE t SET a = y"),
            StatementClass::DataWrite
        );
        // Semicolon-like text inside a literal in the CTE body is not a
        // statement separator.
        let c = classify("WITH x AS (SELECT ';' AS v) DELETE FROM t");
        assert_eq!(c.class, StatementClass::DataWrite);
        assert!(!c.multi_statement);
        // Multiple comma-separated CTEs.
        assert_eq!(
            class_of("WITH a AS (SELECT 1), b AS (SELECT 2) REPLACE INTO t SELECT * FROM a"),
            StatementClass::DataWrite
        );
        // AS MATERIALIZED / AS NOT MATERIALIZED (SQLite >= 3.35 grammar).
        assert_eq!(
            class_of("WITH t AS MATERIALIZED (SELECT 1) SELECT * FROM t"),
            StatementClass::ReadOnly
        );
        assert_eq!(
            class_of("WITH t AS NOT MATERIALIZED (SELECT 1) DELETE FROM t"),
            StatementClass::DataWrite
        );
        // Quoted CTE names are legal SQLite and stay resolvable.
        assert_eq!(
            class_of("WITH \"x\" AS (SELECT 1) SELECT * FROM \"x\""),
            StatementClass::ReadOnly
        );
        // A nested WITH inside the CTE body is skipped with the body.
        assert_eq!(
            class_of("WITH t AS (WITH u AS (SELECT 1) SELECT * FROM u) SELECT * FROM t"),
            StatementClass::ReadOnly
        );
    }

    #[test]
    fn with_malformed_shapes_fail_closed() {
        for sql in [
            "WITH",
            "WITH x",
            "WITH x AS",
            "WITH x AS SELECT 1",
            "WITH (SELECT 1) SELECT 1",
            "WITH x AS (SELECT 1",
            "WITH x AS (SELECT 1)) SELECT 1",
            "WITH x (a, AS (SELECT 1) SELECT 1",
        ] {
            let c = classify(sql);
            assert_eq!(c.class, StatementClass::Unknown, "sql: {sql:?}");
            assert_eq!(c.first_keyword.as_deref(), Some("WITH"), "sql: {sql:?}");
        }
    }

    #[test]
    fn multi_statement_matrix() {
        let c = classify("SELECT 1; DROP TABLE t");
        assert_eq!(c.class, StatementClass::Unknown);
        assert!(c.multi_statement);
        assert_eq!(c.first_keyword.as_deref(), Some("SELECT"));

        let c = classify("SELECT 1;");
        assert_eq!(c.class, StatementClass::ReadOnly);
        assert!(!c.multi_statement);

        let c = classify("SELECT 1 ; ;");
        assert_eq!(c.class, StatementClass::ReadOnly);
        assert!(!c.multi_statement);

        // A semicolon inside a literal is NOT a separator, and the second
        // statement IS detected without phantom splits.
        let c = classify("SELECT ';'; SELECT 1");
        assert_eq!(c.class, StatementClass::Unknown);
        assert!(c.multi_statement);

        let c = classify("SELECT ';'");
        assert_eq!(c.class, StatementClass::ReadOnly);
        assert!(!c.multi_statement);

        // Leading semicolons introduce empty statements and are ignored.
        let c = classify("; ; SELECT 1");
        assert_eq!(c.class, StatementClass::ReadOnly);
        assert!(!c.multi_statement);

        // A mutation followed by anything is also multi (and Unknown).
        let c = classify("DROP TABLE t; SELECT 1");
        assert_eq!(c.class, StatementClass::Unknown);
        assert!(c.multi_statement);

        // Only semicolons -> no statement at all.
        let c = classify(";;;");
        assert_eq!(c.class, StatementClass::Unknown);
        assert!(!c.multi_statement);
        assert_eq!(c.first_keyword, None);
    }

    #[test]
    fn empty_whitespace_and_comment_only_fail_closed() {
        for sql in [
            "",
            "   ",
            "\r\n\t ",
            "-- only a comment",
            "-- no newline at eof",
            "/* only a block */",
            "-- ; comment only",
            "/* unterminated block",
        ] {
            let c = classify(sql);
            assert_eq!(c.class, StatementClass::Unknown, "sql: {sql:?}");
            assert_eq!(c.first_keyword, None, "sql: {sql:?}");
            assert!(!c.multi_statement, "sql: {sql:?}");
        }
    }

    #[test]
    fn unknown_verbs_and_shapes_fail_closed() {
        for sql in [
            "FOO BAR",
            "SÉLECT 1",
            "ＳＥＬＥＣＴ 1",
            "123",
            "(SELECT 1)",
            "x'00ff'",
            "?1",
        ] {
            assert_eq!(class_of(sql), StatementClass::Unknown, "sql: {sql:?}");
        }
        assert_eq!(classify("(SELECT 1)").first_keyword, None);
        assert_eq!(classify("foo bar").first_keyword.as_deref(), Some("FOO"));
    }

    #[test]
    fn first_keyword_is_canonical_uppercase_evidence() {
        assert_eq!(
            classify("sElEcT 1").first_keyword.as_deref(),
            Some("SELECT")
        );
        assert_eq!(
            classify("dRoP TABLE t").first_keyword.as_deref(),
            Some("DROP")
        );
        assert_eq!(classify("").first_keyword, None);
    }

    #[test]
    fn substring_scan_discriminator() {
        // A keyword-substring scan would classify this SELECT as DataWrite
        // because it contains "DROP TABLE"; only real tokenization (the
        // literal is an opaque token) can keep it ReadOnly.
        let c = classify("SELECT 'DROP TABLE t'");
        assert_eq!(c.class, StatementClass::ReadOnly);
        assert!(!c.multi_statement);
    }

    // -----------------------------------------------------------------
    // SPRINT-023b: destructive detection + primary-verb whitelist.
    // -----------------------------------------------------------------

    #[test]
    fn destructive_corpus_contract_rows() {
        // DELETE without a top-level WHERE: destructive.
        assert!(classify("DELETE FROM t").destructive);
        // Qualified by a top-level WHERE: not destructive.
        assert!(!classify("DELETE FROM t WHERE id=1").destructive);
        // Top-level WHERE present AND a WHERE inside the subquery: the
        // statement stays qualified (non-destructive) either way; the row
        // proves the paren-depth-0 scan is not confused by the inner WHERE.
        assert!(!classify("DELETE FROM t WHERE id IN (SELECT x FROM y WHERE z)").destructive);
        // UPDATE without a top-level WHERE: destructive.
        assert!(classify("UPDATE t SET a=1").destructive);
        // INSERT never touches existing rows: not destructive.
        assert!(!classify("INSERT INTO t VALUES(1)").destructive);
        // REPLACE deletes-then-inserts: always destructive.
        assert!(classify("REPLACE INTO t VALUES(1)").destructive);
        // Every schema change is destructive.
        assert!(classify("DROP TABLE t").destructive);
        assert!(classify("CREATE TABLE t (x INTEGER)").destructive);
        assert!(classify("ALTER TABLE t ADD COLUMN c INTEGER").destructive);
        // Reads / admin / unknown are never flagged destructive by this rule.
        assert!(!classify("SELECT 'DELETE FROM t'").destructive);
        assert!(!classify("PRAGMA user_version").destructive);
        assert!(!classify("FOO BAR").destructive);
        assert!(!classify("").destructive);
    }

    #[test]
    fn destructive_subquery_where_never_qualifies() {
        // The discriminating rows: NO top-level WHERE, but a WHERE inside a
        // subquery/CTE/literal/quoted identifier. A naive any-WHERE scan
        // would call these non-destructive; the depth-0 scan does not.
        assert!(classify("UPDATE t SET a = (SELECT max(x) FROM u WHERE u.id = t.id)").destructive);
        // A bare trailing WHERE keyword (malformed SQL) is still a depth-0
        // WHERE word, so the lexical rule counts it as qualified — the engine
        // rejects the malformed statement at prepare time regardless.
        assert!(!classify("DELETE FROM t WHERE").destructive);
        assert!(classify("UPDATE t SET a = 'WHERE'").destructive);
        assert!(classify("UPDATE t SET \"a WHERE b\" = 1").destructive);
        assert!(classify("UPDATE t SET a = 1 FROM (SELECT 1 AS x WHERE 1)").destructive);
        // CTE-body WHEREs (before the primary verb / inside parens) never
        // qualify the mutation either.
        assert!(classify("WITH c AS (SELECT 1 WHERE 1) UPDATE t SET a=1").destructive);
        // A CTE whose NAME is the quoted word "where" is a Literal token.
        assert!(classify("WITH \"where\" AS (SELECT 1) UPDATE t SET a=1").destructive);
    }

    #[test]
    fn destructive_top_level_where_qualifies() {
        assert!(!classify("UPDATE t SET a=1 WHERE id=1").destructive);
        // UPDATE ... FROM with a real top-level WHERE.
        assert!(!classify("UPDATE t SET a=1 FROM u WHERE t.id = u.id").destructive);
        // RETURNING after a top-level WHERE keeps it qualified...
        assert!(!classify("DELETE FROM t WHERE id=1 RETURNING *").destructive);
        // ...but a WHERE inside a RETURNING subquery does not qualify.
        assert!(classify("UPDATE t SET a=1 RETURNING (SELECT 1 WHERE 1)").destructive);
        // Case-insensitive WHERE keyword.
        assert!(!classify("delete from t where id = 1").destructive);
        // Nested parens: the WHERE sits at depth >= 1 -> does NOT qualify.
        assert!(classify("UPDATE t SET a = ((SELECT 1 WHERE 1))").destructive);
    }

    #[test]
    fn destructive_with_resolved_verb_scans_past_ctes() {
        // The primary verb of a WITH statement is DELETE; the WHERE-scan
        // starts AT the verb, so CTE bodies (and their WHEREs) are never
        // scanned and a top-level WHERE after the verb qualifies.
        assert!(!classify("WITH c AS (SELECT 1 WHERE 1) DELETE FROM t WHERE id=1").destructive);
        assert!(classify("WITH c AS (SELECT 1 WHERE 1) DELETE FROM t").destructive);
        assert!(classify("WITH c AS (SELECT 1) REPLACE INTO t VALUES (1)").destructive);
        assert!(!classify("WITH c AS (SELECT 1) INSERT INTO t VALUES (1)").destructive);
    }

    #[test]
    fn destructive_upsert_corpus_contract_rows() {
        // SPRINT-024 M4: row-replacing inserts are destructive.
        assert!(classify("INSERT OR REPLACE INTO t (id) VALUES (1)").destructive);
        assert!(classify("insert or replace into t values (1)").destructive);
        // ON CONFLICT ... DO UPDATE (with and without a conflict target) is an
        // upsert that rewrites existing rows: destructive.
        assert!(
            classify("INSERT INTO t (id) VALUES (1) ON CONFLICT DO UPDATE SET id = 2").destructive
        );
        assert!(
            classify("INSERT INTO t (id) VALUES (1) ON CONFLICT (id) DO UPDATE SET id = 2")
                .destructive
        );
        // Nested parens inside the DO UPDATE assignments do not hide the DO.
        assert!(
            classify(
                "INSERT INTO t VALUES (1) ON CONFLICT DO UPDATE SET x = (SELECT max(x) FROM u)"
            )
            .destructive
        );
        // The non-replacing conflict actions stay non-destructive.
        assert!(!classify("INSERT OR ABORT INTO t VALUES (1)").destructive);
        assert!(!classify("INSERT OR FAIL INTO t VALUES (1)").destructive);
        assert!(!classify("INSERT OR IGNORE INTO t VALUES (1)").destructive);
        assert!(!classify("INSERT OR ROLLBACK INTO t VALUES (1)").destructive);
        assert!(!classify("INSERT INTO t VALUES (1) ON CONFLICT DO NOTHING").destructive);
        assert!(!classify("INSERT INTO t (id) VALUES (1) ON CONFLICT (id) DO NOTHING").destructive);
        // A plain INSERT is never destructive.
        assert!(!classify("INSERT INTO t VALUES (1)").destructive);
    }

    #[test]
    fn destructive_upsert_literal_and_cte_decoys_never_count() {
        // SPRINT-024 M4 discrimination: conflict-looking text inside a string
        // literal or quoted identifier is an opaque Literal token, and text
        // inside parens (value lists, subqueries, CTE bodies) sits at depth >= 1.
        assert!(!classify("INSERT INTO t VALUES ('ON CONFLICT DO UPDATE')").destructive);
        assert!(!classify("INSERT INTO t VALUES ('OR REPLACE')").destructive);
        assert!(!classify("INSERT INTO \"on conflict do update\" VALUES (1)").destructive);
        // The OR-action must sit IMMEDIATELY after the verb; an OR elsewhere at
        // depth 0 (a bare column alias shape) is not a conflict clause.
        assert!(!classify("INSERT INTO t SELECT 'x' OR REPLACE").destructive);
        // ON CONFLICT inside a VALUES list / subquery is at depth >= 1.
        assert!(
            !classify(
                "INSERT INTO t SELECT * FROM (SELECT 1 WHERE 'ON CONFLICT DO UPDATE' IS NOT NULL)"
            )
            .destructive
        );
        // A CTE body carrying decoy words never reaches the INSERT scan (the
        // destructive scan starts AT the resolved primary verb).
        assert!(
            !classify("WITH c AS (SELECT 'INSERT OR REPLACE' AS v) INSERT INTO t SELECT v FROM c")
                .destructive
        );
        // The resolved-verb upsert DOES flag: the conflict clause after the
        // CTE-resolved INSERT verb sits at depth 0.
        assert!(
            classify(
                "WITH c AS (SELECT 1) INSERT INTO t SELECT * FROM c ON CONFLICT DO UPDATE SET x = 1"
            )
            .destructive
        );
    }

    #[test]
    fn upsert_checks_each_conflict_arm() {
        let first = "INSERT INTO t (id, name, value) VALUES (1, 'sample', 2) \
                     ON CONFLICT (id) DO NOTHING ON CONFLICT (name) DO NOTHING";
        let update = format!("{first} ON CONFLICT DO \u{feff}UPDATE SET value = excluded.value");
        for (sql, destructive) in [(first, false), (&update, true)] {
            let classification = classify(sql);
            assert_eq!(classification.class, StatementClass::DataWrite, "{sql}");
            assert_eq!(classification.primary_verb(), Some("INSERT"), "{sql}");
            assert_eq!(classification.destructive, destructive, "{sql}");
        }
    }

    #[test]
    fn upsert_target_predicate_can_use_do_as_an_identifier() {
        let insert = "INSERT INTO t (id, value) VALUES (1, 2) ON CONFLICT (id) WHERE do = 1";
        let keep = format!("{insert} DO NOTHING");
        let update = format!("{insert} DO UPDATE SET value = excluded.value");
        assert!(!classify(&keep).destructive);
        assert!(classify(&update).destructive);
    }

    #[test]
    fn destructive_multi_statement_reports_first_statement() {
        // Class is forced Unknown + multi, but the destructive flag still
        // reports the first statement's analysis (fail-closed display).
        let c = classify("DROP TABLE t; SELECT 1");
        assert_eq!(c.class, StatementClass::Unknown);
        assert!(c.multi_statement);
        assert!(c.destructive);
        let c = classify("SELECT 1; DROP TABLE t");
        assert_eq!(c.class, StatementClass::Unknown);
        assert!(c.multi_statement);
        assert!(!c.destructive);
    }

    #[test]
    fn primary_verb_is_keyword_table_only() {
        // Non-Unknown classes: the determining keyword, canonical uppercase.
        assert_eq!(classify("sElEcT 1").primary_verb(), Some("SELECT"));
        assert_eq!(classify("dElete FROM t").primary_verb(), Some("DELETE"));
        assert_eq!(
            classify("WITH c AS (SELECT 1) dElete FROM t").primary_verb(),
            Some("DELETE")
        );
        assert_eq!(
            classify("create table t (x)").primary_verb(),
            Some("CREATE")
        );
        assert_eq!(
            classify("PRAGMA user_version").primary_verb(),
            Some("PRAGMA")
        );
        // Unknown: ALWAYS None — first_keyword may echo an arbitrary user
        // word and must never become confirmation/error evidence.
        assert_eq!(classify("FOO BAR").primary_verb(), None);
        assert_eq!(classify("").primary_verb(), None);
        assert_eq!(classify("(SELECT 1)").primary_verb(), None);
        assert_eq!(classify("WITH (").primary_verb(), None);
        // A resolved CTE shape whose primary verb is not in the keyword table:
        // class Unknown -> primary_verb None even though first_keyword is set.
        let c = classify("WITH x AS (SELECT 1) FOO 2");
        assert_eq!(c.class, StatementClass::Unknown);
        assert_eq!(c.first_keyword.as_deref(), Some("FOO"));
        assert_eq!(c.primary_verb(), None);
        // Multi-statement: Unknown -> None.
        assert_eq!(classify("SELECT 1; DROP TABLE t").primary_verb(), None);
    }

    #[test]
    fn hostile_inputs_never_panic() {
        let long_literal = format!("SELECT '{}'", "a".repeat(65_536));
        let long_word = format!("{} 1", "S".repeat(65_536));
        let long_unterminated = format!("DROP TABLE '{}", "b".repeat(65_536));
        let hostile = [
            "\0SELECT 1",
            "SELECT 1\0; DROP TABLE t",
            "\0",
            "SELECT 'abc",
            "SELECT \"abc",
            "SELECT `abc",
            "DROP TABLE [t",
            "/* unterminated DROP TABLE t",
            "'",
            "\"",
            "[",
            "';'\"`[",
            "SELECT '😄';DROP TABLE t",
            "WITH x AS (SELECT 1 DROP",
            "WITH x AS (((((SELECT 1) INSERT",
            "/* /* */ */ DROP TABLE t",
            "SÉLECT \0 'ПРИВЕТ' /*",
            long_literal.as_str(),
            long_word.as_str(),
            long_unterminated.as_str(),
        ];
        for sql in hostile {
            let _ = classify(sql);
        }
    }
}
