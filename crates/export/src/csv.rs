//! CSV encoder, spreadsheet-SAFE by default.
//!
//! Implements AC-012 / SRC-012 (see the task record and
//! `docs/user-guide/exports.md`):
//!
//! - **RFC-4180-ish quoting** — a field containing `,`, `"`, `\r`, or `\n` is
//!   wrapped in double quotes and any embedded `"` is doubled.
//! - **Formula neutralization** (the default [`CsvMode::Safe`]) — for cells
//!   rendered as text, check for `=`, `+`, `-`, `@`, `\t`, or `\r` after any
//!   leading Unicode whitespace or BOMs. Tabs and carriage returns are triggers
//!   themselves. A single `'` is prepended to the original rendered text.
//!   [`CsvMode::Raw`] is an explicit opt-out that performs NO neutralization and
//!   must be gated behind a user warning by the caller.
//! - **Row terminator** is CRLF, the RFC-4180 canonical record separator.
//!
//! ## Type-loss notes
//!
//! CSV is a presentation format and is type-lossy by design (see
//! `docs/user-guide/exports.md`). Rendering rules:
//!
//! | `DbValue` variant | CSV rendering |
//! |---|---|
//! | [`Null`][DbValue::Null] | empty field |
//! | [`Boolean`][DbValue::Boolean] | `true` / `false` |
//! | [`Integer`][DbValue::Integer] | decimal string (carries full precision) |
//! | [`Decimal`][DbValue::Decimal] | decimal string |
//! | [`Float`][DbValue::Float] | finite decimal text, or `NaN` / `+Inf` / `-Inf` tags |
//! | [`Text`][DbValue::Text] | the string (neutralized in safe mode) |
//! | [`Binary`][DbValue::Binary] | inline base64 text; streamed binaries emit the bounded handle (no raw bytes inline) |
//! | [`Date`][DbValue::Date] | ISO `YYYY-MM-DD` |
//! | [`Time`][DbValue::Time] | `HH:MM:SS` or `HH:MM:SS.nnnnnnnnn` |
//! | [`Timestamp`][DbValue::Timestamp] | `YYYY-MM-DDTHH:MM:SS[.frac]` |
//! | [`TimestampTz`][DbValue::TimestampTz] | `YYYY-MM-DDTHH:MM:SS[.frac]±HH:MM` |
//! | [`Json`][DbValue::Json] | compact JSON text (numbers stay as the M0-04 decimal strings) |
//! | [`Bson`][DbValue::Bson] | the canonical Extended JSON text |
//! | [`Opaque`][DbValue::Opaque] | the bounded display text (neutralized in safe mode) |
//!
//! Null-vs-empty and native typing are NOT recoverable from CSV; use NDJSON for
//! a lossless round-trip.

use std::fmt::Write as _;

use db900db_connectors::{
    BinaryContent, DateValue, DbValue, FloatRepr, JsonValue, OffsetTimestamp, Row, TimeValue,
};

use crate::result::{ExportError, ExportFormat, RowEncoder};

/// CSV formula-neutralization mode.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum CsvMode {
    /// Spreadsheet-safe DEFAULT: apply formula neutralization to textual cells
    /// in addition to RFC-4180 quoting.
    #[default]
    Safe,
    /// Raw: RFC-4180 quoting only, NO formula neutralization. The caller MUST
    /// present an explicit warning before producing raw CSV (AC-012).
    Raw,
}

/// The CSV encoder. Cheap to construct; holds only its [`CsvMode`].
#[derive(Debug, Clone, Copy)]
pub struct CsvEncoder {
    mode: CsvMode,
}

impl CsvEncoder {
    /// Create a safe-mode encoder (the default).
    pub fn new() -> Self {
        CsvEncoder {
            mode: CsvMode::Safe,
        }
    }

    /// Create an encoder with an explicit mode.
    pub fn with_mode(mode: CsvMode) -> Self {
        CsvEncoder { mode }
    }

    /// The configured neutralization mode.
    pub fn mode(&self) -> CsvMode {
        self.mode
    }
}

impl Default for CsvEncoder {
    fn default() -> Self {
        CsvEncoder::new()
    }
}

impl RowEncoder for CsvEncoder {
    fn format(&self) -> ExportFormat {
        ExportFormat::Csv
    }

    fn encode_row(&self, row: &Row, out: &mut String) -> Result<(), ExportError> {
        for (i, cell) in row.values.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            let cell_text = render_cell(cell, self.mode);
            quote_field(&cell_text, out);
        }
        out.push_str("\r\n");
        Ok(())
    }
}

/// Render one cell to its (possibly neutralized) raw field text. Quoting is
/// applied separately by [`quote_field`] so this returns exactly the field's
/// logical value.
fn render_cell(value: &DbValue, mode: CsvMode) -> String {
    let mut s = String::new();
    let text_bearing = matches!(
        value,
        DbValue::Text(_)
            | DbValue::Opaque { .. }
            | DbValue::Binary(_)
            | DbValue::Json(_)
            | DbValue::Bson(_)
    );
    match value {
        DbValue::Null => {}
        DbValue::Boolean(b) => out_bool(*b, &mut s),
        DbValue::Integer { digits, .. } => s.push_str(digits),
        DbValue::Decimal { digits, .. } => s.push_str(digits),
        DbValue::Float(repr) => out_float(repr, &mut s),
        DbValue::Text(t) => s.push_str(t),
        DbValue::Binary(bin) => match &bin.content {
            BinaryContent::InlineBase64(b64) => s.push_str(b64),
            BinaryContent::Streamed(stream_ref) => s.push_str(&stream_ref.handle),
        },
        DbValue::Date(d) => out_date(d, &mut s),
        DbValue::Time(t) => out_time(t, &mut s),
        DbValue::Timestamp(ts) => {
            out_date(&ts.date, &mut s);
            s.push('T');
            out_time(&ts.time, &mut s);
        }
        DbValue::TimestampTz(tz) => out_offset_timestamp(tz, &mut s),
        DbValue::Json(v) => render_json_compact(v, &mut s),
        DbValue::Bson(b) => s.push_str(&b.canonical_extended_json),
        DbValue::Opaque { display, .. } => s.push_str(display),
    }
    if matches!(mode, CsvMode::Safe) && text_bearing && starts_formula_trigger(&s) {
        s.insert(0, '\'');
    }
    s
}

fn out_bool(b: bool, out: &mut String) {
    out.push_str(if b { "true" } else { "false" });
}

fn out_float(repr: &FloatRepr, out: &mut String) {
    match repr {
        FloatRepr::Finite(s) => out.push_str(s),
        FloatRepr::Nan => out.push_str("NaN"),
        FloatRepr::PositiveInfinity => out.push_str("+Inf"),
        FloatRepr::NegativeInfinity => out.push_str("-Inf"),
    }
}

fn out_date(d: &DateValue, out: &mut String) {
    let _ = write!(out, "{:04}-{:02}-{:02}", d.year, d.month, d.day);
}

fn out_time(t: &TimeValue, out: &mut String) {
    if t.nano == 0 {
        let _ = write!(out, "{:02}:{:02}:{:02}", t.hour, t.minute, t.second);
    } else {
        let _ = write!(
            out,
            "{:02}:{:02}:{:02}.{:09}",
            t.hour, t.minute, t.second, t.nano
        );
    }
}

fn out_offset_timestamp(tz: &OffsetTimestamp, out: &mut String) {
    out_date(&tz.date, out);
    out.push('T');
    out_time(&tz.time, out);
    let sign = if tz.offset_minutes < 0 { '-' } else { '+' };
    let m = tz.offset_minutes.unsigned_abs();
    let _ = write!(out, "{sign}{:02}:{:02}", m / 60, m % 60);
}

/// Render a [`JsonValue`] as compact JSON text without depending on serde_json
/// (keeps the CSV encoder serde-free and infallible).
fn render_json_compact(v: &JsonValue, out: &mut String) {
    match v {
        JsonValue::Null => out.push_str("null"),
        JsonValue::Bool(b) => out_bool(*b, out),
        JsonValue::Int(s) | JsonValue::Float(s) => out.push_str(s),
        JsonValue::String(s) => push_json_string(s, out),
        JsonValue::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                render_json_compact(item, out);
            }
            out.push(']');
        }
        JsonValue::Object(map) => {
            out.push('{');
            for (i, (k, val)) in map.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                push_json_string(k, out);
                out.push(':');
                render_json_compact(val, out);
            }
            out.push('}');
        }
    }
}

fn push_json_string(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Check the first character after leading whitespace and BOMs. Keep tabs and
/// carriage returns in the candidate prefix because they are triggers too.
fn starts_formula_trigger(s: &str) -> bool {
    let trimmed = s.trim_start_matches(|c: char| {
        c == '\u{feff}' || (c.is_whitespace() && !matches!(c, '\t' | '\r'))
    });
    matches!(
        trimmed.as_bytes().first(),
        Some(b'=' | b'+' | b'-' | b'@' | b'\t' | b'\r')
    )
}

/// Append the RFC-4180-quoted form of `field` to `out`. A field needs quoting
/// iff it contains `,`, `"`, `\r`, or `\n`; embedded quotes are doubled.
fn quote_field(field: &str, out: &mut String) {
    let needs_quote = field
        .as_bytes()
        .iter()
        .any(|&b| matches!(b, b',' | b'"' | b'\r' | b'\n'));
    if !needs_quote {
        out.push_str(field);
        return;
    }
    out.push('"');
    for c in field.chars() {
        if c == '"' {
            out.push('"');
            out.push('"');
        } else {
            out.push(c);
        }
    }
    out.push('"');
}

#[cfg(test)]
mod tests {
    use super::*;
    use db900db_connectors::{BinaryContent, BinaryValue, StreamRef, TypeIdentity};

    fn row(cells: &[DbValue]) -> Row {
        Row {
            values: cells.to_vec(),
        }
    }

    fn enc(mode: CsvMode, cells: &[DbValue]) -> String {
        let encoder = CsvEncoder::with_mode(mode);
        let mut out = String::new();
        encoder.encode_row(&row(cells), &mut out).unwrap();
        out
    }

    /// Strip the RFC-4180 CRLF terminator and, if the field was quoted, remove
    /// one quoting layer (un-doubling `""`), returning the logical field value.
    fn field_value(out: &str) -> String {
        let line = out.strip_suffix("\r\n").unwrap_or(out);
        if line.len() >= 2 && line.starts_with('"') && line.ends_with('"') {
            line[1..line.len() - 1].replace("\"\"", "\"")
        } else {
            line.to_string()
        }
    }

    #[test]
    fn default_is_safe_mode() {
        assert_eq!(CsvEncoder::new().mode(), CsvMode::Safe);
        assert_eq!(CsvEncoder::default().mode(), CsvMode::Safe);
    }

    #[test]
    fn safe_mode_neutralizes_leading_whitespace_formulas() {
        let payloads = [
            " =1+1",
            "\u{feff}=1+1",
            "\u{00a0}+1+1",
            "\n=1+1",
            "\u{000b}+1+1",
            "\u{000c}-1+1",
            "\u{feff}\u{2003}\u{feff}\u{202f}@SUM(A1:A2)",
            "\u{000b}\u{feff}\tplain text",
            "\n\u{feff}\rplain text",
        ];
        for raw in payloads {
            let cells = [DbValue::Text(raw.to_string())];
            assert_eq!(field_value(&enc(CsvMode::Safe, &cells)), format!("'{raw}"));
            assert_eq!(field_value(&enc(CsvMode::Raw, &cells)), raw);
        }
    }

    #[test]
    fn safe_mode_preserves_benign_leading_whitespace() {
        for raw in [
            "",
            "\n\u{feff}\u{2003}",
            "\u{000c}\n label = 1+1",
            "\u{2003}\u{feff}'=1+1",
        ] {
            let cells = [DbValue::Text(raw.to_string())];
            assert_eq!(field_value(&enc(CsvMode::Safe, &cells)), raw);
        }
    }

    #[test]
    fn safe_mode_neutralizes_formula_cells() {
        // Classic CSV-injection payloads across all trigger bytes
        // (`=`, `+`, `-`, `@`, `\t`, `\r`). None embed a `,`/`"`/LF so only the
        // `\r` payload itself triggers RFC-4180 quoting — field_value handles
        // both cases uniformly.
        let payloads = [
            "=cmd|'/c calc'!A1",
            "+1+1",
            "-1+1",
            "@SUM(A1:A2)",
            "\tfoo",
            "\rfoo",
        ];
        for raw in payloads {
            let cells = [DbValue::Text(raw.to_string())];
            // Safe mode prepends exactly one apostrophe (discriminating).
            let safe_field = field_value(&enc(CsvMode::Safe, &cells));
            assert_eq!(
                safe_field,
                format!("'{raw}"),
                "safe mode did not neutralize {raw:?}: field={safe_field:?}"
            );
            // Raw mode MUST NOT neutralize.
            let raw_field = field_value(&enc(CsvMode::Raw, &cells));
            assert_eq!(
                raw_field, raw,
                "raw mode must not prefix an apostrophe for {raw:?}: field={raw_field:?}"
            );
        }
    }

    #[test]
    fn safe_mode_neutralizes_opaque_display_too() {
        let display = "=HYPERLINK(http://x.invalid)";
        let cell = DbValue::Opaque {
            display: display.to_string(),
            type_identity: TypeIdentity {
                engine: db900db_connectors::EngineId::Postgres,
                native_type: "xml".to_string(),
            },
        };
        let out = enc(CsvMode::Safe, &[cell]);
        assert_eq!(
            field_value(&out),
            format!("'{display}"),
            "opaque display not neutralized: {out:?}"
        );
    }

    #[test]
    fn numeric_renderings_are_not_neutralized() {
        // A leading '-' on a number must not gain an apostrophe.
        let cells = [
            DbValue::Integer {
                digits: "-42".to_string(),
                bits: 32,
                signed: true,
            },
            DbValue::Float(FloatRepr::NegativeInfinity),
            DbValue::Decimal {
                digits: "-3.14".to_string(),
                precision: 3,
                scale: 2,
            },
        ];
        for c in cells {
            let out = enc(CsvMode::Safe, &[c]);
            assert!(
                !out.starts_with('\''),
                "numeric rendering wrongly neutralized: {out:?}"
            );
        }
    }

    #[test]
    fn rfc4180_quoting() {
        let cases: &[(&str, &str)] = &[
            ("plain", "plain"),
            ("has,comma", "\"has,comma\""),
            ("has\"quote", "\"has\"\"quote\""),
            ("has\nnewline", "\"has\nnewline\""),
            ("has\rreturn", "\"has\rreturn\""),
            ("a\"b,c", "\"a\"\"b,c\""),
        ];
        for (input, expected_field) in cases {
            let out = enc(CsvMode::Raw, &[DbValue::Text((*input).to_string())]);
            let line = out.strip_suffix("\r\n").unwrap_or(&out);
            assert_eq!(line, *expected_field, "quoting mismatch for {input:?}");
        }
    }

    #[test]
    fn null_renders_empty() {
        let out = enc(CsvMode::Safe, &[DbValue::Null, DbValue::Null]);
        assert_eq!(out, ",\r\n");
    }

    #[test]
    fn type_rendering_basic() {
        let cells = [
            DbValue::Boolean(true),
            DbValue::Integer {
                digits: "9007199254740993".to_string(),
                bits: 64,
                signed: true,
            },
            DbValue::Float(FloatRepr::Nan),
            DbValue::Float(FloatRepr::PositiveInfinity),
            DbValue::Float(FloatRepr::NegativeInfinity),
        ];
        let out = enc(CsvMode::Safe, &cells);
        assert_eq!(out, "true,9007199254740993,NaN,+Inf,-Inf\r\n");
    }

    #[test]
    fn binary_uses_inline_base64() {
        let bin = DbValue::Binary(BinaryValue {
            byte_length: 3,
            content: BinaryContent::InlineBase64("YWJj".to_string()),
        });
        let out = enc(CsvMode::Safe, &[bin]);
        assert_eq!(out, "YWJj\r\n");
    }

    #[test]
    fn safe_mode_neutralizes_binary_base64_formula_prefix() {
        // Base64 can start with `+` (spreadsheet formula trigger). Safe mode
        // must prefix an apostrophe; raw mode must not.
        let plus_b64 = || {
            DbValue::Binary(BinaryValue {
                byte_length: 1,
                content: BinaryContent::InlineBase64("+w==".to_string()),
            })
        };
        let safe_field = field_value(&enc(CsvMode::Safe, &[plus_b64()]));
        assert_eq!(safe_field, "'+w==");
        let raw_field = field_value(&enc(CsvMode::Raw, &[plus_b64()]));
        assert_eq!(raw_field, "+w==");
    }

    #[test]
    fn binary_streamed_emits_handle() {
        let bin = DbValue::Binary(BinaryValue {
            byte_length: 1_000_000,
            content: BinaryContent::Streamed(StreamRef {
                handle: "stream-handle-1".to_string(),
                mime: None,
            }),
        });
        let out = enc(CsvMode::Safe, &[bin]);
        assert_eq!(out, "stream-handle-1\r\n");
    }

    #[test]
    fn date_time_rendering() {
        let d = DbValue::Date(DateValue {
            year: 2026,
            month: 8,
            day: 12,
        });
        let t = DbValue::Time(TimeValue {
            hour: 15,
            minute: 4,
            second: 30,
            nano: 0,
        });
        let tfrac = DbValue::Time(TimeValue {
            hour: 15,
            minute: 4,
            second: 30,
            nano: 500_000_000,
        });
        assert_eq!(enc(CsvMode::Safe, &[d]), "2026-08-12\r\n");
        assert_eq!(enc(CsvMode::Safe, &[t]), "15:04:30\r\n");
        assert_eq!(enc(CsvMode::Safe, &[tfrac]), "15:04:30.500000000\r\n");
    }

    #[test]
    fn multi_cell_row_uses_comma_separator() {
        let out = enc(
            CsvMode::Safe,
            &[
                DbValue::Integer {
                    digits: "1".to_string(),
                    bits: 8,
                    signed: false,
                },
                DbValue::Text("two".to_string()),
            ],
        );
        assert_eq!(out, "1,two\r\n");
    }

    #[test]
    fn json_rendered_compact() {
        // A JSON array renders compactly; integers stay as decimal strings.
        // The array's comma triggers RFC-4180 quoting of the whole field.
        let j = DbValue::Json(JsonValue::Array(vec![
            JsonValue::Int("1".to_string()),
            JsonValue::Int("2".to_string()),
        ]));
        let out = enc(CsvMode::Raw, &[j]);
        assert_eq!(out, "\"[1,2]\"\r\n");
    }
}
