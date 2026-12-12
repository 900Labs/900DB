//! Generated browse compilation (adapter-owned identifiers + bound filters).
//!
//! adapter-contract §"Generated browsing": identifiers are selected from exact
//! metadata refs and quoted segment-by-segment; sort directions come from an
//! enum; scalar filter values are bound, never interpolated. Offset paging is
//! labeled unstable — this module does not emit keyset predicates.

use std::collections::VecDeque;

use db900db_connectors::{
    BatchResult, ColumnDescriptor, ContractError, DbValue, ErrorCategory, ExecuteRequest,
    LimitKind, Limits, RetryClassification,
};

use crate::quote::quote_qualified;
use crate::SqliteAdapter;

/// Maximum browse page size in this build (BUILD-SPEC browse: 100).
pub const BROWSE_PAGE_SIZE: usize = 100;

/// Wire label for offset paging (no usable keyset in this build).
pub const PAGING_UNSTABLE: &str = "unstable";

/// Sort direction. Only these two values exist; never interpolated from text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortDirection {
    Asc,
    Desc,
}

impl SortDirection {
    /// Parse a renderer-supplied direction token. Anything else is `None`.
    pub fn parse(raw: Option<&str>) -> Option<Self> {
        match raw {
            None | Some("") | Some("asc") | Some("ASC") => Some(Self::Asc),
            Some("desc") | Some("DESC") => Some(Self::Desc),
            _ => None,
        }
    }

    fn sql(self) -> &'static str {
        match self {
            Self::Asc => "ASC",
            Self::Desc => "DESC",
        }
    }
}

/// Inputs for one generated browse page. Names are untrusted and must match a
/// described column (or be omitted) before they are quoted.
#[derive(Debug, Clone)]
pub struct BrowseSpec {
    pub schema: Option<String>,
    pub object_name: String,
    pub filter_column: Option<String>,
    pub filter_value: Option<String>,
    pub sort_column: Option<String>,
    pub sort_direction: SortDirection,
    /// 0-based page index. A byte-limited page can contain fewer than 100 rows.
    pub page: u64,
}

/// A compiled, ready-to-execute browse read.
#[derive(Debug, Clone)]
pub struct CompiledBrowse {
    pub sql: String,
    pub params: Vec<DbValue>,
    pub page: u64,
    pub page_size: usize,
    pub paging: &'static str,
}

/// Recent page starts for one generated read on one connection. Bound memory
/// even for a long traversal. No rows or SQLite statements survive the read.
#[derive(Default)]
pub struct BrowseOffsets {
    view: Option<(String, Vec<DbValue>, Limits)>,
    starts: VecDeque<(u64, u64)>,
}

impl BrowseOffsets {
    const CAPACITY: usize = 64;

    pub fn read(
        &mut self,
        conn: &rusqlite::Connection,
        compiled: &CompiledBrowse,
        limits: &Limits,
        cancelled: impl Fn() -> bool,
    ) -> Result<BatchResult, ContractError> {
        let page = compiled.page;
        let same_view = self.view.as_ref().is_some_and(|(sql, params, budget)| {
            sql == &compiled.sql && params == &compiled.params && budget == limits
        });
        if !same_view || page == 0 {
            self.starts.clear();
            self.view = Some((compiled.sql.clone(), compiled.params.clone(), *limits));
        }
        // Rebuild an evicted or never-visited boundary from the closest
        // earlier one in a single pass, including the byte limit on each page.
        let (known_page, skip) = self
            .starts
            .iter()
            .rev()
            .find(|(index, _)| *index <= page)
            .copied()
            .unwrap_or((0, 0));
        let request = ExecuteRequest {
            sql: compiled.sql.clone(),
            params: compiled.params.clone(),
            skip,
        };
        // A rewind or refresh invalidates later starts. While rebuilding,
        // keep the preceding pages too, so another Previous stays cheap.
        while self
            .starts
            .back()
            .is_some_and(|(index, _)| *index >= known_page)
        {
            self.starts.pop_back();
        }
        let mut index = known_page;
        let mut start = skip;
        let batch = SqliteAdapter::read_window(
            conn,
            &request,
            limits,
            page - known_page,
            |next| {
                self.remember(index, start);
                index += 1;
                start = next;
            },
            cancelled,
        )?;
        let delivered = batch.envelope.rows.len() as u64;
        if batch.truncated && delivered == 0 {
            return Err(crate::error::resource_limit(
                "A row exceeds the Browse page size limit. Select fewer columns in Query.",
                LimitKind::BatchBytes.label(),
            ));
        }
        if delivered > 0 {
            self.remember(page, start);
            if batch.truncated {
                self.remember(page + 1, start + delivered);
            }
        }
        Ok(batch)
    }

    fn remember(&mut self, page: u64, offset: u64) {
        if self.starts.len() == Self::CAPACITY {
            self.starts.pop_front();
        }
        self.starts.push_back((page, offset));
    }
}

/// Compile a browse request. Rejects unknown filter/sort columns, empty object
/// names, and page values that overflow the skip counter. The returned SQL
/// never contains a bound scalar as text.
pub fn compile_browse(
    spec: &BrowseSpec,
    columns: &[ColumnDescriptor],
) -> Result<CompiledBrowse, ContractError> {
    if spec.object_name.is_empty() {
        return Err(browse_error(
            "browse refused: object name is empty",
            "sqlite.browse_empty_object",
        ));
    }
    // Even the end of a full page must fit the offset counter.
    spec.page
        .checked_add(1)
        .and_then(|end| end.checked_mul(BROWSE_PAGE_SIZE as u64))
        .ok_or_else(|| {
            browse_error(
                "browse refused: page index exceeds the offset ceiling",
                "sqlite.browse_page_overflow",
            )
        })?;

    let mut sql = format!(
        "SELECT * FROM {}",
        quote_qualified(spec.schema.as_deref(), &spec.object_name)
    );
    let mut params = Vec::new();

    if let Some(col) = nonempty(spec.filter_column.as_deref()) {
        let quoted = quote_known_column(col, columns, "sqlite.browse_unknown_filter")?;
        sql.push_str(" WHERE ");
        sql.push_str(&quoted);
        sql.push_str(" = ?");
        params.push(DbValue::Text(spec.filter_value.clone().unwrap_or_default()));
    }

    if let Some(col) = nonempty(spec.sort_column.as_deref()) {
        let quoted = quote_known_column(col, columns, "sqlite.browse_unknown_sort")?;
        sql.push_str(" ORDER BY ");
        sql.push_str(&quoted);
        sql.push(' ');
        sql.push_str(spec.sort_direction.sql());
    }

    Ok(CompiledBrowse {
        sql,
        params,
        page: spec.page,
        page_size: BROWSE_PAGE_SIZE,
        paging: PAGING_UNSTABLE,
    })
}

fn nonempty(value: Option<&str>) -> Option<&str> {
    value.and_then(|s| if s.is_empty() { None } else { Some(s) })
}

fn quote_known_column(
    name: &str,
    columns: &[ColumnDescriptor],
    label: &'static str,
) -> Result<String, ContractError> {
    if !columns.iter().any(|c| c.name == name) {
        return Err(browse_error(
            "browse refused: column is not in the described object",
            label,
        ));
    }
    Ok(crate::quote::quote_identifier(name))
}

fn browse_error(message: &str, label: &'static str) -> ContractError {
    ContractError::new(
        ErrorCategory::QuerySyntax,
        RetryClassification::Never,
        message,
        None,
        None,
        label,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use db900db_connectors::ObjectKind;
    use db900db_connectors::{DatabaseObject, ObjectDescriptor};

    fn cols(names: &[&str]) -> Vec<ColumnDescriptor> {
        names
            .iter()
            .map(|n| ColumnDescriptor {
                name: (*n).to_string(),
                declared_type: "TEXT".to_string(),
                nullable: true,
                primary_key: false,
            })
            .collect()
    }

    fn spec(name: &str) -> BrowseSpec {
        BrowseSpec {
            schema: Some("main".to_string()),
            object_name: name.to_string(),
            filter_column: None,
            filter_value: None,
            sort_column: None,
            sort_direction: SortDirection::Asc,
            page: 0,
        }
    }

    #[test]
    fn bounded_bookmarks_recover_evicted_pages_and_follow_bound_values() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch(
            "CREATE TABLE t(id INTEGER PRIMARY KEY, category TEXT, payload TEXT);
             WITH RECURSIVE seq(id) AS (VALUES(1) UNION ALL SELECT id+1 FROM seq WHERE id < 150)
             INSERT INTO t SELECT id, 'a', printf('%0100d', id) FROM seq;
             INSERT INTO t SELECT id+150, 'b', 'x' FROM t WHERE category='a';",
        )
        .unwrap();
        let mut offsets = BrowseOffsets::default();
        let mut limits = db900db_connectors::DEFAULT_LIMITS;
        // One 'a' or two 'b' rows per page, well below the row ceiling.
        limits.batch_byte_absolute = 260;
        let mut request = spec("t");
        request.sort_column = Some("id".into());
        request.filter_column = Some("category".into());
        let mut read = |offsets: &mut BrowseOffsets, category: &str, page: u64| {
            request.page = page;
            request.filter_value = Some(category.into());
            let compiled = compile_browse(&request, &cols(&["id", "category", "payload"])).unwrap();
            let batch = offsets.read(&conn, &compiled, &limits, || false).unwrap();
            assert!(offsets.starts.len() <= BrowseOffsets::CAPACITY);
            batch
                .envelope
                .rows
                .into_iter()
                .map(|row| match &row.values[0] {
                    DbValue::Integer { digits, .. } => digits.parse::<u64>().unwrap(),
                    _ => panic!("expected integer"),
                })
                .collect::<Vec<_>>()
        };
        for page in 0..150 {
            assert_eq!(read(&mut offsets, "a", page), [page + 1]);
        }
        // A backward jump beyond the cache refills earlier page starts.
        assert_eq!(read(&mut offsets, "a", 72), [73]);
        assert!(offsets.starts.contains(&(71, 71)));
        for page in (0..72).rev() {
            assert_eq!(read(&mut offsets, "a", page), [page + 1]);
        }
        assert_eq!(read(&mut offsets, "b", 1), [153, 154]);
        assert_eq!(read(&mut offsets, "a", 1), [2]);
    }

    #[test]
    fn quotes_schema_and_object() {
        let compiled = compile_browse(&spec("widgets"), &cols(&["id"])).expect("compile");
        assert_eq!(compiled.sql, "SELECT * FROM \"main\".\"widgets\"");
        assert!(compiled.params.is_empty());
        assert_eq!(compiled.page, 0);
        assert_eq!(compiled.page_size, 100);
        assert_eq!(compiled.paging, PAGING_UNSTABLE);
    }

    #[test]
    fn quotes_embedded_quote_in_object_name() {
        let compiled = compile_browse(&spec("a\"b"), &cols(&["id"])).expect("compile");
        assert_eq!(compiled.sql, "SELECT * FROM \"main\".\"a\"\"b\"");
    }

    #[test]
    fn binds_filter_value_and_quotes_column() {
        let mut s = spec("t");
        s.filter_column = Some("label".to_string());
        s.filter_value = Some("x\"; DROP TABLE t; --".to_string());
        let compiled = compile_browse(&s, &cols(&["id", "label"])).expect("compile");
        assert_eq!(
            compiled.sql,
            "SELECT * FROM \"main\".\"t\" WHERE \"label\" = ?"
        );
        assert_eq!(
            compiled.params,
            vec![DbValue::Text("x\"; DROP TABLE t; --".to_string())]
        );
    }

    #[test]
    fn sort_uses_enum_keyword() {
        let mut s = spec("t");
        s.sort_column = Some("id".to_string());
        s.sort_direction = SortDirection::Desc;
        let compiled = compile_browse(&s, &cols(&["id"])).expect("compile");
        assert_eq!(
            compiled.sql,
            "SELECT * FROM \"main\".\"t\" ORDER BY \"id\" DESC"
        );
    }

    #[test]
    fn page_index_is_preserved_and_overflow_is_refused() {
        let mut s = spec("t");
        s.page = 3;
        let compiled = compile_browse(&s, &cols(&["id"])).expect("compile");
        assert_eq!(compiled.page, 3);
        s.page = u64::MAX;
        assert_eq!(
            compile_browse(&s, &cols(&["id"]))
                .unwrap_err()
                .label
                .as_str(),
            "sqlite.browse_page_overflow"
        );
    }

    #[test]
    fn unknown_filter_column_is_refused() {
        let mut s = spec("t");
        s.filter_column = Some("nope".to_string());
        let err = compile_browse(&s, &cols(&["id"])).expect_err("unknown filter");
        assert_eq!(err.label.as_str(), "sqlite.browse_unknown_filter");
        assert!(!err.redacted_message.as_str().contains("nope"));
    }

    #[test]
    fn unknown_sort_column_is_refused() {
        let mut s = spec("t");
        s.sort_column = Some("nope".to_string());
        let err = compile_browse(&s, &cols(&["id"])).expect_err("unknown sort");
        assert_eq!(err.label.as_str(), "sqlite.browse_unknown_sort");
    }

    #[test]
    fn empty_object_is_refused() {
        let err = compile_browse(&spec(""), &cols(&["id"])).expect_err("empty");
        assert_eq!(err.label.as_str(), "sqlite.browse_empty_object");
    }

    #[test]
    fn injection_in_object_name_stays_one_identifier() {
        let evil = "x\"; DROP TABLE y; --";
        let compiled = compile_browse(&spec(evil), &cols(&["id"])).expect("compile");
        assert_eq!(
            compiled.sql,
            "SELECT * FROM \"main\".\"x\"\"; DROP TABLE y; --\""
        );
    }

    #[test]
    fn sort_direction_parse_is_closed() {
        assert_eq!(SortDirection::parse(None), Some(SortDirection::Asc));
        assert_eq!(
            SortDirection::parse(Some("desc")),
            Some(SortDirection::Desc)
        );
        assert_eq!(SortDirection::parse(Some("sideways")), None);
    }

    #[test]
    fn descriptor_round_trip_smoke() {
        // Keep ObjectDescriptor construction in the crate so browse stays
        // compatible with describe output.
        let desc = ObjectDescriptor {
            object: DatabaseObject {
                name: "t".to_string(),
                kind: ObjectKind::Table,
                schema: Some("main".to_string()),
            },
            columns: cols(&["id"]),
        };
        let compiled = compile_browse(&spec("t"), &desc.columns).expect("compile");
        assert!(compiled.sql.contains("\"t\""));
    }
}
