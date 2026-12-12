//! Generated browse compilation (adapter-owned identifiers + bound filters).
//!
//! adapter-contract §"Generated browsing": identifiers are selected from exact
//! metadata refs and quoted segment-by-segment; sort directions come from an
//! enum; scalar filter values are bound, never interpolated. Offset paging is
//! labeled unstable — this module does not emit keyset predicates.

use db900db_connectors::{
    ColumnDescriptor, ContractError, DbValue, ErrorCategory, RetryClassification,
};

use crate::quote::quote_qualified;

/// Default / only browse page size in this build (BUILD-SPEC browse: 100).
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
    /// 0-based page index. `skip = page * BROWSE_PAGE_SIZE`.
    pub page: u64,
}

/// A compiled, ready-to-execute browse read.
#[derive(Debug, Clone)]
pub struct CompiledBrowse {
    pub sql: String,
    pub params: Vec<DbValue>,
    pub skip: u64,
    pub page_size: usize,
    pub paging: &'static str,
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
    let skip = spec
        .page
        .checked_mul(BROWSE_PAGE_SIZE as u64)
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
        skip,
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
    fn quotes_schema_and_object() {
        let compiled = compile_browse(&spec("widgets"), &cols(&["id"])).expect("compile");
        assert_eq!(compiled.sql, "SELECT * FROM \"main\".\"widgets\"");
        assert!(compiled.params.is_empty());
        assert_eq!(compiled.skip, 0);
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
    fn page_offset_is_page_times_size() {
        let mut s = spec("t");
        s.page = 3;
        let compiled = compile_browse(&s, &cols(&["id"])).expect("compile");
        assert_eq!(compiled.skip, 300);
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
