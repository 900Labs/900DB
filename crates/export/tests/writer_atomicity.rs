//! File safety and atomicity tests using isolated, synthetic export directories.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use db900db_connectors::{DbValue, Row};
use db900db_export::{
    stream, CsvEncoder, CsvMode, ExportError, ExportFormat, NdjsonEncoder, RowEncoder,
    StreamingWriter,
};
use tempfile::tempdir;

fn entries(dir: &Path) -> BTreeSet<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect()
}

fn row(cells: &[DbValue]) -> Row {
    Row {
        values: cells.to_vec(),
    }
}

struct FailingEncoder;

impl RowEncoder for FailingEncoder {
    fn format(&self) -> ExportFormat {
        ExportFormat::Ndjson
    }

    fn encode_row(&self, r: &Row, out: &mut String) -> Result<(), ExportError> {
        if r.values
            .iter()
            .any(|v| matches!(v, DbValue::Text(t) if t == "BOOM"))
        {
            return Err(ExportError::Encode("boom".to_string()));
        }
        out.push_str("{}\n");
        Ok(())
    }
}

#[test]
fn finalize_success_renames_and_leaves_no_part() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("export.csv");
    let mut writer = StreamingWriter::open(&target, CsvEncoder::new()).unwrap();
    writer
        .write_row(&row(&[DbValue::Integer {
            digits: "1".to_string(),
            bits: 8,
            signed: false,
        }]))
        .unwrap();
    let files = entries(dir.path());
    assert_eq!(files.len(), 1);
    let temp = files.first().unwrap();
    assert_ne!(temp, &dir.path().join("export.csv.part"));
    assert!(!target.exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(temp).unwrap().permissions().mode() & 0o077, 0);
    }
    writer.write_row(&row(&[DbValue::Boolean(true)])).unwrap();
    assert_eq!(writer.rows_written(), 2);

    let result = writer.finalize().unwrap();
    assert_eq!(entries(dir.path()), BTreeSet::from([target.clone()]));
    assert_eq!(result.rows_written, 2);
    assert_eq!(result.format, ExportFormat::Csv);
    assert!(!result.truncated);
    let written = fs::read(&target).unwrap();
    assert_eq!(written, b"1\r\ntrue\r\n");
    assert_eq!(result.bytes_written, written.len() as u64);
}

#[test]
fn error_deletes_part_and_never_creates_target() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("export.ndjson");
    let mut writer = StreamingWriter::open(&target, FailingEncoder).unwrap();
    writer.write_row(&row(&[DbValue::Null])).unwrap();
    assert_eq!(entries(dir.path()).len(), 1);

    let err = writer
        .write_row(&row(&[DbValue::Text("BOOM".into())]))
        .unwrap_err();
    assert!(matches!(err, ExportError::Encode(_)));
    assert!(entries(dir.path()).is_empty());
    assert!(matches!(
        writer.write_row(&row(&[])),
        Err(ExportError::Aborted)
    ));
    assert!(matches!(writer.finalize(), Err(ExportError::Aborted)));
    assert!(entries(dir.path()).is_empty());
}

#[test]
fn cancel_and_cleanup_deletes_part() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("export.csv");
    let mut writer = StreamingWriter::open(&target, CsvEncoder::new()).unwrap();
    writer.write_row(&row(&[DbValue::Boolean(false)])).unwrap();
    assert_eq!(entries(dir.path()).len(), 1);
    writer.cancel_and_cleanup();
    assert!(entries(dir.path()).is_empty());
}

#[test]
fn drop_without_finalize_deletes_part() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("export.ndjson");
    fs::write(&target, b"original").unwrap();
    fs::write(dir.path().join("export.ndjson.part"), b"unrelated").unwrap();
    let original = entries(dir.path());
    {
        let mut writer = StreamingWriter::open(&target, NdjsonEncoder::new()).unwrap();
        writer.write_row(&row(&[DbValue::Null])).unwrap();
        assert_eq!(entries(dir.path()).len(), original.len() + 1);
    }
    assert_eq!(entries(dir.path()), original);
    assert_eq!(fs::read(&target).unwrap(), b"original");
    assert_eq!(
        fs::read(dir.path().join("export.ndjson.part")).unwrap(),
        b"unrelated"
    );
}

#[test]
fn writers_for_the_same_target_do_not_share_or_remove_each_others_files() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("export.csv");
    let unrelated = dir.path().join("export.csv.part");
    fs::write(&target, b"old export").unwrap();
    fs::write(&unrelated, b"unrelated").unwrap();
    let original = entries(dir.path());

    let mut first = StreamingWriter::open(&target, CsvEncoder::new()).unwrap();
    first
        .write_row(&row(&[DbValue::Text("complete".into())]))
        .unwrap();
    assert_eq!(fs::read(&unrelated).unwrap(), b"unrelated");
    let one_active = entries(dir.path());
    assert_eq!(one_active.len(), original.len() + 1);
    let mut second = StreamingWriter::open(&target, CsvEncoder::new()).unwrap();
    second
        .write_row(&row(&[DbValue::Text("discard".into())]))
        .unwrap();
    assert_eq!(entries(dir.path()).len(), original.len() + 2);

    second.cancel_and_cleanup();
    assert_eq!(entries(dir.path()), one_active);
    assert_eq!(fs::read(&target).unwrap(), b"old export");
    let result = first.finalize().unwrap();
    assert_eq!(result.rows_written, 1);
    assert_eq!(fs::read(&target).unwrap(), b"complete\r\n");
    assert_eq!(fs::read(&unrelated).unwrap(), b"unrelated");
    assert_eq!(entries(dir.path()), original);
}

#[cfg(unix)]
#[test]
fn legacy_sibling_symlink_and_referent_are_untouched() {
    use std::os::unix::fs::symlink;
    let dir = tempdir().unwrap();
    let target = dir.path().join("export.csv");
    let unrelated = dir.path().join("unrelated");
    let legacy = dir.path().join("export.csv.part");
    fs::write(&unrelated, b"keep me").unwrap();
    symlink(&unrelated, &legacy).unwrap();
    let mut writer = StreamingWriter::open(&target, CsvEncoder::new()).unwrap();
    writer.write_row(&row(&[DbValue::Boolean(true)])).unwrap();
    writer.finalize().unwrap();
    assert_eq!(fs::read_link(&legacy).unwrap(), unrelated);
    assert_eq!(fs::read(&unrelated).unwrap(), b"keep me");
    assert_eq!(fs::read(&target).unwrap(), b"true\r\n");
    assert_eq!(entries(dir.path()).len(), 3);
}

#[test]
fn replaced_temporary_is_neither_published_nor_deleted() {
    for finalize in [false, true] {
        let dir = tempdir().unwrap();
        let target = dir.path().join("export.csv");
        let mut writer = StreamingWriter::open(&target, CsvEncoder::new()).unwrap();
        writer.write_row(&row(&[DbValue::Boolean(true)])).unwrap();
        let temp = entries(dir.path()).pop_first().unwrap();
        fs::rename(&temp, dir.path().join("moved")).unwrap();
        fs::write(&temp, b"another writer").unwrap();
        fs::write(&target, b"original").unwrap();
        if finalize {
            assert!(matches!(writer.finalize(), Err(ExportError::Io(_))));
        } else {
            writer.cancel_and_cleanup();
        }
        assert_eq!(fs::read(&temp).unwrap(), b"another writer");
        assert_eq!(fs::read(&target).unwrap(), b"original");
    }
}

#[test]
fn failed_publish_leaves_the_destination_and_unrelated_entries_intact() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("existing-directory");
    fs::create_dir(&target).unwrap();
    fs::write(target.join("child"), b"intact").unwrap();
    let before = entries(dir.path());
    let mut writer = StreamingWriter::open(&target, CsvEncoder::new()).unwrap();
    writer.write_row(&row(&[DbValue::Null])).unwrap();
    let err = writer.finalize().unwrap_err();
    assert_eq!(err.label(), "export_io");
    assert!(!format!("{err:?} {err}").contains("existing-directory"));
    assert_eq!(fs::read(target.join("child")).unwrap(), b"intact");
    assert_eq!(entries(dir.path()), before);
}

#[cfg(unix)]
#[test]
fn temporary_replaced_with_a_symlink_is_left_alone_even_if_it_points_to_the_open_file() {
    use std::os::unix::fs::symlink;
    for dangling in [true, false] {
        let dir = tempdir().unwrap();
        let target = dir.path().join("export.csv");
        let writer = StreamingWriter::open(&target, CsvEncoder::new()).unwrap();
        let temp = entries(dir.path()).pop_first().unwrap();
        let moved = dir.path().join("moved");
        if dangling {
            fs::remove_file(&temp).unwrap();
        } else {
            fs::rename(&temp, &moved).unwrap();
        }
        symlink(&moved, &temp).unwrap();
        assert!(matches!(writer.finalize(), Err(ExportError::Io(_))));
        assert_eq!(fs::read_link(&temp).unwrap(), moved);
        assert!(!target.try_exists().unwrap());
        assert!(!target.is_symlink());
    }
}

#[test]
fn failed_open_does_not_disclose_the_directory() {
    let dir = tempdir().unwrap();
    let missing = dir.path().join("sensitive-name").join("export.csv");
    let err = StreamingWriter::open(&missing, CsvEncoder::new())
        .err()
        .unwrap();
    assert_eq!(err.label(), "export_io");
    assert!(!format!("{err:?} {err}").contains("sensitive-name"));
    assert!(entries(dir.path()).is_empty());
}

#[test]
fn cancellation_at_end_of_input_preserves_original_even_for_empty_or_short_exports() {
    for rows in [0, 1, 23, 1024] {
        let dir = tempdir().unwrap();
        let target = dir.path().join("export.csv");
        fs::write(&target, b"original").unwrap();
        let before = entries(dir.path());
        let writer = StreamingWriter::open(&target, CsvEncoder::new()).unwrap();
        let cancel = AtomicBool::new(false);
        let source = (0..=rows).map_while(|i| {
            if i == rows {
                cancel.store(true, Ordering::Release);
                None
            } else {
                Some(Ok(row(&[DbValue::Boolean(true)])))
            }
        });
        let err = stream(source, writer, &cancel).unwrap_err();
        assert!(matches!(err, ExportError::Cancelled));
        assert_eq!(fs::read(&target).unwrap(), b"original");
        assert_eq!(entries(dir.path()), before);
    }
}

#[test]
fn source_error_preserves_original_and_discards_only_its_temporary() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("export.ndjson");
    fs::write(&target, b"existing").unwrap();
    let before = entries(dir.path());
    let writer = StreamingWriter::open(&target, NdjsonEncoder).unwrap();
    let source = [
        Ok(row(&[DbValue::Null])),
        Err(ExportError::Encode("source failed".into())),
    ];
    let err = stream(source.into_iter(), writer, &AtomicBool::new(false)).unwrap_err();
    assert!(matches!(err, ExportError::Encode(_)));
    assert_eq!(fs::read(&target).unwrap(), b"existing");
    assert_eq!(entries(dir.path()), before);
}

#[test]
fn ndjson_through_writer_is_lossless() {
    let dir = tempdir().unwrap();
    let target = dir.path().join("export.ndjson");
    let mut writer = StreamingWriter::open(&target, NdjsonEncoder::new()).unwrap();
    let original = vec![
        DbValue::Integer {
            digits: "9007199254740993".to_string(),
            bits: 64,
            signed: true,
        },
        DbValue::Null,
    ];
    writer.write_row(&row(&original)).unwrap();
    let result = writer.finalize().unwrap();
    assert_eq!(result.rows_written, 1);
    let content = fs::read_to_string(&target).unwrap();
    let line = content.strip_suffix('\n').unwrap();
    let decoded: Vec<DbValue> = serde_json::from_str(line).unwrap();
    assert_eq!(decoded, original);
}

#[test]
fn csv_through_writer_neutralizes_formula_after_whitespace_in_safe_mode() {
    let dir = tempdir().unwrap();
    let data = row(&[DbValue::Text("\n\u{feff}\u{000c}=LEN(\"a,b\")".into())]);
    for (name, encoder, expected) in [
        (
            "safe.csv",
            CsvEncoder::new(),
            "\"'\n\u{feff}\u{000c}=LEN(\"\"a,b\"\")\"\r\n",
        ),
        (
            "raw.csv",
            CsvEncoder::with_mode(CsvMode::Raw),
            "\"\n\u{feff}\u{000c}=LEN(\"\"a,b\"\")\"\r\n",
        ),
    ] {
        let target = dir.path().join(name);
        let mut writer = StreamingWriter::open(&target, encoder).unwrap();
        writer.write_row(&data).unwrap();
        writer.finalize().unwrap();
        assert_eq!(fs::read(&target).unwrap(), expected.as_bytes(), "{name}");
    }
    assert_eq!(
        entries(dir.path()),
        BTreeSet::from([dir.path().join("safe.csv"), dir.path().join("raw.csv")])
    );
}
