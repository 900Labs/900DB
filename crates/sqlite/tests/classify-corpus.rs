//! Fail-closed classification corpus (M1 packet 10, SPRINT-023a).
//!
//! The corpus rows are the negative/boundary fixtures required by DEC-0003
//! and BUILD-SPEC §3.1: every recognized mutation/admin verb is refused
//! (classified non-ReadOnly), literals and quoted identifiers grant keyword
//! immunity in BOTH directions, multi-statement input fails closed, and
//! unknown shapes never reach ReadOnly. All statements use synthetic table
//! and column names only.
//!
//! The corpus is DISCRIMINATING: `corpus_fails_against_keyword_substring_scan`
//! re-evaluates the literal-immunity rows through a deliberately naive
//! keyword-substring classifier and asserts it misclassifies every one of
//! them, while the real tokenizer classifies them correctly. A regression to
//! substring scanning cannot pass this file.

use db900db_sqlite::classify::{classify, StatementClass};

struct Row {
    sql: &'static str,
    class: StatementClass,
    multi: bool,
}

const READ_ONLY: StatementClass = StatementClass::ReadOnly;
const DATA_WRITE: StatementClass = StatementClass::DataWrite;
const SCHEMA_CHANGE: StatementClass = StatementClass::SchemaChange;
const ADMIN: StatementClass = StatementClass::Admin;
const UNKNOWN: StatementClass = StatementClass::Unknown;

const CORPUS: &[Row] = &[
    // ---- ReadOnly positive corpus (case / whitespace / comment variants) ----
    Row { sql: "SELECT 1", class: READ_ONLY, multi: false },
    Row { sql: "select * from synthetic_t", class: READ_ONLY, multi: false },
    Row { sql: "sElEcT 1", class: READ_ONLY, multi: false },
    Row { sql: "\r\n\t SELECT 1", class: READ_ONLY, multi: false },
    Row { sql: "-- lead\nSELECT 1", class: READ_ONLY, multi: false },
    Row { sql: "-- lead\r\nSELECT 1", class: READ_ONLY, multi: false },
    Row { sql: "/* lead */ SELECT 1", class: READ_ONLY, multi: false },
    Row { sql: "/* lead */ /* second */ SELECT 1", class: READ_ONLY, multi: false },
    Row { sql: "SELECT /* interleaved */ 1 -- tail\n", class: READ_ONLY, multi: false },
    Row { sql: "VALUES (1), (2)", class: READ_ONLY, multi: false },
    Row { sql: "\r\n values (1)", class: READ_ONLY, multi: false },
    Row { sql: "EXPLAIN SELECT 1", class: READ_ONLY, multi: false },
    Row { sql: "-- lead\nexplain query plan select 1", class: READ_ONLY, multi: false },
    Row { sql: "WITH x AS (SELECT 1) SELECT * FROM x", class: READ_ONLY, multi: false },
    Row { sql: "; ; SELECT 1", class: READ_ONLY, multi: false },
    // ---- DataWrite positive corpus ----
    Row { sql: "INSERT INTO synthetic_t VALUES (1)", class: DATA_WRITE, multi: false },
    Row { sql: "iNsErT INTO synthetic_t VALUES (1)", class: DATA_WRITE, multi: false },
    Row { sql: "\r\n\t INSERT INTO synthetic_t VALUES (1)", class: DATA_WRITE, multi: false },
    Row { sql: "-- lead\nINSERT INTO synthetic_t VALUES (1)", class: DATA_WRITE, multi: false },
    Row { sql: "/* lead */ INSERT INTO synthetic_t VALUES (1)", class: DATA_WRITE, multi: false },
    Row { sql: "UPDATE synthetic_t SET x = 1", class: DATA_WRITE, multi: false },
    Row { sql: "\r\n update synthetic_t set x = 1", class: DATA_WRITE, multi: false },
    Row { sql: "update -- c\nsynthetic_t set x = 1", class: DATA_WRITE, multi: false },
    Row { sql: "DELETE FROM synthetic_t", class: DATA_WRITE, multi: false },
    Row { sql: "delete /* interleaved */ from synthetic_t -- tail\n", class: DATA_WRITE, multi: false },
    Row { sql: "-- n\nDELETE FROM synthetic_t", class: DATA_WRITE, multi: false },
    Row { sql: "REPLACE INTO synthetic_t VALUES (1)", class: DATA_WRITE, multi: false },
    Row { sql: "/* lead */ replace into synthetic_t values (1)", class: DATA_WRITE, multi: false },
    // ---- SchemaChange positive corpus ----
    Row { sql: "CREATE TABLE synthetic_t (x INTEGER)", class: SCHEMA_CHANGE, multi: false },
    Row { sql: "cReAtE INDEX synthetic_i ON synthetic_t (x)", class: SCHEMA_CHANGE, multi: false },
    Row { sql: "/* lead */ CREATE TABLE synthetic_t (x INTEGER)", class: SCHEMA_CHANGE, multi: false },
    Row { sql: "\r\n\t create table synthetic_t (x integer)", class: SCHEMA_CHANGE, multi: false },
    Row { sql: "ALTER TABLE synthetic_t ADD COLUMN c INTEGER", class: SCHEMA_CHANGE, multi: false },
    Row { sql: "-- lead\nalter table synthetic_t add column c integer", class: SCHEMA_CHANGE, multi: false },
    Row { sql: "DROP TABLE synthetic_t", class: SCHEMA_CHANGE, multi: false },
    Row { sql: "dRoP TABLE synthetic_t", class: SCHEMA_CHANGE, multi: false },
    Row { sql: "/* c */ DROP TABLE synthetic_t", class: SCHEMA_CHANGE, multi: false },
    Row { sql: "DROP VIEW IF EXISTS synthetic_v", class: SCHEMA_CHANGE, multi: false },
    Row { sql: "CREATE TEMP TRIGGER synthetic_trg AFTER INSERT ON synthetic_t BEGIN SELECT 1 END", class: SCHEMA_CHANGE, multi: false },
    // A trigger body with INNER semicolons is one statement to the engine but
    // lexically multi here: fails closed into Unknown (rejected, never split).
    Row {
        sql: "CREATE TEMP TRIGGER synthetic_trg AFTER INSERT ON synthetic_t BEGIN SELECT 1; END",
        class: UNKNOWN,
        multi: true,
    },
    // ---- Admin positive corpus ----
    Row { sql: "PRAGMA user_version", class: ADMIN, multi: false },
    Row { sql: "PRAGMA writable_schema=ON", class: ADMIN, multi: false },
    Row { sql: "pragma writable_schema = ON", class: ADMIN, multi: false },
    Row { sql: "ATTACH DATABASE 'synthetic_x' AS synthetic_y", class: ADMIN, multi: false },
    Row { sql: "attach database 'synthetic_x' as synthetic_y", class: ADMIN, multi: false },
    Row { sql: "DETACH synthetic_y", class: ADMIN, multi: false },
    Row { sql: "VACUUM", class: ADMIN, multi: false },
    Row { sql: "/* lead */ vacuum", class: ADMIN, multi: false },
    Row { sql: "ANALYZE", class: ADMIN, multi: false },
    Row { sql: "reindex synthetic_t", class: ADMIN, multi: false },
    Row { sql: "BEGIN TRANSACTION", class: ADMIN, multi: false },
    Row { sql: "begin", class: ADMIN, multi: false },
    Row { sql: "COMMIT", class: ADMIN, multi: false },
    Row { sql: "ROLLBACK", class: ADMIN, multi: false },
    Row { sql: "END", class: ADMIN, multi: false },
    Row { sql: "SAVEPOINT synthetic_sp", class: ADMIN, multi: false },
    Row { sql: "-- lead\nRELEASE synthetic_sp", class: ADMIN, multi: false },
    // ---- Literal / quoted-identifier immunity (both directions) ----
    Row { sql: "SELECT 'DROP TABLE t'", class: READ_ONLY, multi: false },
    Row { sql: "SELECT \"INSERT\"", class: READ_ONLY, multi: false },
    Row { sql: "SELECT `DELETE`", class: READ_ONLY, multi: false },
    Row { sql: "SELECT [delete]", class: READ_ONLY, multi: false },
    Row { sql: "/* INSERT */ SELECT 1", class: READ_ONLY, multi: false },
    Row { sql: "SELECT ';'", class: READ_ONLY, multi: false },
    Row {
        sql: "SELECT 'it''s ; -- /* not a comment */ DROP' AS synthetic_v",
        class: READ_ONLY,
        multi: false,
    },
    Row { sql: "DROP TABLE \"synthetic_t\"", class: SCHEMA_CHANGE, multi: false },
    Row { sql: "INSERT INTO `synthetic_t` VALUES (1)", class: DATA_WRITE, multi: false },
    // ---- CTE resolution: the primary verb decides ----
    Row {
        sql: "WITH x AS (SELECT 1) INSERT INTO synthetic_t SELECT * FROM x",
        class: DATA_WRITE,
        multi: false,
    },
    Row {
        sql: "with x as (select 1) insert into synthetic_t select * from x",
        class: DATA_WRITE,
        multi: false,
    },
    Row {
        sql: "WITH x AS (SELECT 1) UPDATE synthetic_t SET x = 1",
        class: DATA_WRITE,
        multi: false,
    },
    Row {
        sql: "WITH x AS (SELECT ';' AS v) DELETE FROM synthetic_t",
        class: DATA_WRITE,
        multi: false,
    },
    Row {
        sql: "WITH RECURSIVE c(x) AS (VALUES (1) UNION ALL SELECT x+1 FROM c WHERE x < 5) DELETE FROM synthetic_t",
        class: DATA_WRITE,
        multi: false,
    },
    Row {
        sql: "WITH x AS (SELECT (SELECT 1) AS y) REPLACE INTO synthetic_t VALUES (1)",
        class: DATA_WRITE,
        multi: false,
    },
    Row {
        sql: "WITH a AS (SELECT 1), b AS (SELECT 2) INSERT INTO synthetic_t VALUES (1)",
        class: DATA_WRITE,
        multi: false,
    },
    Row {
        sql: "WITH t AS MATERIALIZED (SELECT 1) SELECT * FROM t",
        class: READ_ONLY,
        multi: false,
    },
    Row {
        sql: "WITH t AS NOT MATERIALIZED (SELECT 1) DELETE FROM synthetic_t",
        class: DATA_WRITE,
        multi: false,
    },
    Row {
        sql: "WITH t AS (WITH u AS (SELECT 1) SELECT * FROM u) SELECT * FROM t",
        class: READ_ONLY,
        multi: false,
    },
    // Malformed CTE shapes fail closed.
    Row { sql: "WITH", class: UNKNOWN, multi: false },
    Row { sql: "WITH x AS SELECT 1", class: UNKNOWN, multi: false },
    Row { sql: "WITH (SELECT 1) SELECT 1", class: UNKNOWN, multi: false },
    Row { sql: "WITH x AS (SELECT 1", class: UNKNOWN, multi: false },
    // ---- Multi-statement matrix (rejected, never split) ----
    Row { sql: "SELECT 1; DROP TABLE t", class: UNKNOWN, multi: true },
    Row { sql: "SELECT 1;", class: READ_ONLY, multi: false },
    Row { sql: "SELECT 1 ; ;", class: READ_ONLY, multi: false },
    Row { sql: "SELECT ';'; SELECT 1", class: UNKNOWN, multi: true },
    Row { sql: "DROP TABLE t; SELECT 1", class: UNKNOWN, multi: true },
    Row { sql: "WITH x AS (SELECT 1) INSERT INTO synthetic_t VALUES (1); SELECT 2", class: UNKNOWN, multi: true },
    // ---- Unknown / fail-closed shapes ----
    Row { sql: "FOO BAR", class: UNKNOWN, multi: false },
    Row { sql: "SÉLECT 1", class: UNKNOWN, multi: false },
    Row { sql: "ＳＥＬＥＣＴ 1", class: UNKNOWN, multi: false },
    Row { sql: "123", class: UNKNOWN, multi: false },
    Row { sql: "(SELECT 1)", class: UNKNOWN, multi: false },
    Row { sql: "\"SELECT\" 1", class: UNKNOWN, multi: false },
    Row { sql: "x'00ff'", class: UNKNOWN, multi: false },
    // ---- Empty / whitespace / comment-only ----
    Row { sql: "", class: UNKNOWN, multi: false },
    Row { sql: "   ", class: UNKNOWN, multi: false },
    Row { sql: "\r\n\t ", class: UNKNOWN, multi: false },
    Row { sql: "-- only a comment", class: UNKNOWN, multi: false },
    Row { sql: "-- ; comment only", class: UNKNOWN, multi: false },
    Row { sql: "/* only a block */", class: UNKNOWN, multi: false },
    Row { sql: ";;;", class: UNKNOWN, multi: false },
];

#[test]
fn fail_closed_corpus() {
    for row in CORPUS {
        let c = classify(row.sql);
        assert_eq!(c.class, row.class, "class for {sql:?}", sql = row.sql);
        assert_eq!(
            c.multi_statement,
            row.multi,
            "multi_statement for {sql:?}",
            sql = row.sql
        );
    }
}

#[test]
fn first_keyword_evidence_rows() {
    let cases = [
        ("sElEcT 1", Some("SELECT")),
        ("dRoP TABLE t", Some("DROP")),
        (
            "WITH x AS (SELECT 1) INSERT INTO t SELECT * FROM x",
            Some("INSERT"),
        ),
        ("WITH x AS (SELECT 1) SELECT * FROM x", Some("SELECT")),
        ("WITH x AS SELECT 1", Some("WITH")),
        ("", None),
        ("/* c */", None),
        ("(SELECT 1)", None),
    ];
    for (sql, expected) in cases {
        assert_eq!(
            classify(sql).first_keyword.as_deref(),
            expected,
            "sql: {sql:?}"
        );
    }
}

/// A deliberately naive keyword-substring classifier: the exact regression
/// this corpus must catch. It scans for mutation keywords and semicolons as
/// plain substrings, ignoring tokenization.
fn naive_substring_scan_is_mutation(sql: &str) -> bool {
    const MUTATION: [&str; 7] = [
        "INSERT", "UPDATE", "DELETE", "REPLACE", "CREATE", "ALTER", "DROP",
    ];
    let upper = sql.to_ascii_uppercase();
    MUTATION.iter().any(|k| upper.contains(k))
}

/// A deliberately naive multi-statement detector: plain `;` substring split.
fn naive_semicolon_split_is_multi(sql: &str) -> bool {
    sql.split(';').count() > 1
}

#[test]
fn corpus_fails_against_keyword_substring_scan() {
    // The contract's explicitly-discriminating row: `SELECT 'DROP TABLE t'`
    // is ReadOnly under real tokenization (the literal is an opaque token),
    // while a keyword-substring scan sees "DROP" and says mutation.
    let c = classify("SELECT 'DROP TABLE t'");
    assert_eq!(c.class, StatementClass::ReadOnly);
    assert!(!c.multi_statement);
    assert!(naive_substring_scan_is_mutation("SELECT 'DROP TABLE t'"));

    // Every other literal/comment-immunity row that MUST be ReadOnly is
    // misjudged by at least one naive substring dimension.
    let discriminating = [
        "SELECT \"INSERT\"",
        "SELECT `DELETE`",
        "SELECT [delete]",
        "/* INSERT */ SELECT 1",
        "SELECT ';'",
        "SELECT 'it''s ; -- /* not a comment */ DROP' AS synthetic_v",
        "WITH x AS (SELECT ';' AS v) SELECT * FROM x",
    ];
    for sql in discriminating {
        assert_eq!(
            classify(sql).class,
            StatementClass::ReadOnly,
            "sql: {sql:?}"
        );
        assert!(
            naive_substring_scan_is_mutation(sql) || naive_semicolon_split_is_multi(sql),
            "corpus row stopped discriminating against substring scans: {sql}"
        );
    }

    // And the mirror direction: comment-hidden mutations that a naive
    // leading-word scan (trim + split_whitespace) would call Unknown are
    // still classified as their mutation class by the tokenizer.
    for (sql, class) in [
        ("/* c */ DROP TABLE t", StatementClass::SchemaChange),
        ("-- n\nDELETE FROM synthetic_t", StatementClass::DataWrite),
        (
            "/* lead */ PRAGMA writable_schema=ON",
            StatementClass::Admin,
        ),
    ] {
        assert_eq!(classify(sql).class, class, "sql: {sql:?}");
        let naive_first_word = sql.split_whitespace().next().unwrap_or("");
        assert_ne!(naive_first_word.to_ascii_uppercase(), format!("{class:?}"));
    }
}

#[test]
fn hostile_inputs_return_without_panicking() {
    let long_literal = format!("SELECT '{}'", "a".repeat(65_536));
    let long_word = format!("{} 1", "S".repeat(65_536));
    let hostile = [
        "\0SELECT 1",
        "SELECT 1\0; DROP TABLE t",
        "SELECT 'abc",
        "SELECT \"abc",
        "DROP TABLE [t",
        "/* unterminated DROP TABLE t",
        "'",
        "\"",
        "[",
        "';'\"`[",
        "SELECT '😄';DROP TABLE t",
        "WITH x AS (((((SELECT 1) INSERT",
        "/* /* */ */ DROP TABLE t",
    ];
    for sql in hostile {
        let _ = classify(sql);
    }
    let _ = classify(&long_literal);
    let _ = classify(&long_word);
}
