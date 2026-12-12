//! Streaming exports use an exclusively created, randomized sibling in the
//! chosen destination directory. Publication is a same-filesystem rename.
//!
//! The directory must remain trusted. Identity checks detect an entry replaced
//! during streaming, but cannot lock the directory across a later rename or
//! removal. Cleanup is best effort on error, cancellation or drop.
//!
//! See the file safety section of the export guide and AC-011.

use std::fs;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use db900db_connectors::Row;
use tempfile::NamedTempFile;

use crate::result::{ExportError, ExportResult, RowEncoder};

/// Streaming writer for a single export. Each writer owns a separate file,
/// including when multiple writers share a destination.
pub struct StreamingWriter<E: RowEncoder> {
    encoder: E,
    target: PathBuf,
    /// Aborting removes the writer immediately and prevents any further output.
    file: Option<BufWriter<NamedTempFile>>,
    bytes_written: u64,
    rows_written: u64,
}

impl<E: RowEncoder> StreamingWriter<E> {
    /// Create a new temporary file without opening the destination or touching
    /// any existing sibling. On Unix its initial permissions are at most 0600.
    pub fn open(target: impl AsRef<Path>, encoder: E) -> Result<Self, ExportError> {
        let target = std::path::absolute(target).map_err(io_error)?;
        let parent = target
            .parent()
            .ok_or_else(|| io_error(io::ErrorKind::InvalidInput.into()))?;
        let file = tempfile::Builder::new()
            .prefix(".900db-")
            .rand_bytes(16)
            .suffix(".part")
            .tempfile_in(parent)
            .map_err(io_error)?;
        Ok(Self {
            encoder,
            target,
            file: Some(BufWriter::new(file)),
            bytes_written: 0,
            rows_written: 0,
        })
    }

    /// The format this writer's encoder produces.
    pub fn format(&self) -> crate::result::ExportFormat {
        self.encoder.format()
    }

    /// Number of rows written so far.
    pub fn rows_written(&self) -> u64 {
        self.rows_written
    }

    /// Number of encoded payload bytes written so far (logical bytes).
    pub fn bytes_written(&self) -> u64 {
        self.bytes_written
    }

    /// Encode and buffer one row. An encoding or write failure aborts the export.
    pub fn write_row(&mut self, row: &Row) -> Result<(), ExportError> {
        let file = self.file.as_mut().ok_or(ExportError::Aborted)?;
        let mut buf = String::new();
        let write = self
            .encoder
            .encode_row(row, &mut buf)
            .and_then(|()| file.write_all(buf.as_bytes()).map_err(io_error));
        if let Err(error) = write {
            self.cleanup();
            return Err(error);
        }
        self.bytes_written += buf.len() as u64;
        self.rows_written += 1;
        Ok(())
    }

    /// Publish an export that has no cancellation token.
    pub fn finalize(self) -> Result<ExportResult, ExportError> {
        self.finalize_with_cancel(&AtomicBool::new(false))
    }

    /// Check for cancellation on end of input and after flushing and syncing
    /// the file. The final check precedes the rename. Once publication starts,
    /// the rename outcome determines the result, even if a late cancel arrives.
    pub fn finalize_with_cancel(self, cancel: &AtomicBool) -> Result<ExportResult, ExportError> {
        self.finalize_checked(cancel, |_| Ok(()))
    }

    /// Check the destination after syncing the export and hold the returned
    /// guard through publication. A failed check discards the temporary file.
    pub fn finalize_checked<G>(
        self,
        cancel: &AtomicBool,
        check: impl FnOnce(&Path) -> Result<G, ExportError>,
    ) -> Result<ExportResult, ExportError> {
        self.finalize_with_sync(cancel, fs::File::sync_all, check)
    }

    fn finalize_with_sync<G>(
        mut self,
        cancel: &AtomicBool,
        sync: impl FnOnce(&fs::File) -> io::Result<()>,
        check: impl FnOnce(&Path) -> Result<G, ExportError>,
    ) -> Result<ExportResult, ExportError> {
        let writer = self.file.as_mut().ok_or(ExportError::Aborted)?;
        if cancel.load(Ordering::Acquire) {
            return Err(ExportError::Cancelled);
        }
        writer.flush().map_err(io_error)?;
        sync(writer.get_ref().as_file()).map_err(io_error)?;
        if cancel.load(Ordering::Acquire) {
            return Err(ExportError::Cancelled);
        }
        let approval = check(&self.target);
        if cancel.load(Ordering::Acquire) {
            return Err(ExportError::Cancelled);
        }
        let _publication_guard = approval?;
        let file = self.take_owned_file()?;
        if cancel.load(Ordering::Acquire) {
            return Err(ExportError::Cancelled);
        }
        if let Err(failure) = file.persist(&self.target) {
            // Check again before cleaning up a failed rename.
            drop(check_identity(failure.file));
            return Err(io_error(failure.error));
        }
        Ok(ExportResult {
            rows_written: self.rows_written,
            bytes_written: self.bytes_written,
            format: self.encoder.format(),
            truncated: false,
        })
    }

    /// Consume the writer and discard any buffered output.
    pub fn cancel_and_cleanup(self) {
        drop(self);
    }

    fn take_owned_file(&mut self) -> Result<NamedTempFile, ExportError> {
        let writer = self.file.take().ok_or(ExportError::Aborted)?;
        // Unlike dropping BufWriter, into_parts never tries to flush on abort.
        let (file, _) = writer.into_parts();
        check_identity(file)
    }

    fn cleanup(&mut self) {
        // NamedTempFile removes the entry only if ownership was confirmed.
        drop(self.take_owned_file());
    }
}

impl<E: RowEncoder> Drop for StreamingWriter<E> {
    fn drop(&mut self) {
        self.cleanup();
    }
}

/// Some file APIs include paths in their errors. Retain the category only.
fn io_error(error: io::Error) -> ExportError {
    ExportError::Io(error.kind().into())
}

fn check_identity(mut file: NamedTempFile) -> Result<NamedTempFile, ExportError> {
    let error = match still_owned(&file) {
        Ok(true) => return Ok(file),
        Ok(false) => io::ErrorKind::InvalidData.into(),
        Err(error) => error,
    };
    // The path could now name someone else's file. Never publish or unlink an
    // entry whose identity we cannot establish.
    file.disable_cleanup(true);
    Err(io_error(error))
}

fn still_owned(file: &NamedTempFile) -> io::Result<bool> {
    let entry = fs::symlink_metadata(file.path())?;
    if !entry.is_file() {
        return Ok(false);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let opened = file.as_file().metadata()?;
        Ok(entry.dev() == opened.dev() && entry.ino() == opened.ino())
    }
    #[cfg(not(unix))]
    {
        use same_file::Handle;
        let opened = Handle::from_file(file.as_file().try_clone()?)?;
        Ok(opened == Handle::from_path(file.path())?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::CsvEncoder;
    use db900db_connectors::DbValue;

    #[test]
    fn failed_sync_and_cancellation_during_sync_leave_existing_output_unchanged() {
        for fail_sync in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("export.csv");
            fs::write(&target, b"old export").unwrap();
            let mut writer = StreamingWriter::open(&target, CsvEncoder::new()).unwrap();
            writer
                .write_row(&Row {
                    values: vec![DbValue::Boolean(true)],
                })
                .unwrap();
            let cancel = AtomicBool::new(false);
            let result = writer.finalize_with_sync(
                &cancel,
                |file| {
                    assert_eq!(
                        file.metadata()?.len(),
                        b"true\r\n".len() as u64,
                        "flush precedes sync"
                    );
                    if fail_sync {
                        return Err(io::Error::new(io::ErrorKind::StorageFull, "private path"));
                    }
                    file.sync_all()?;
                    cancel.store(true, Ordering::Release);
                    Ok(())
                },
                |_| -> Result<(), ExportError> { panic!("stopped before the destination check") },
            );
            let error = result.unwrap_err();
            if fail_sync {
                assert!(!format!("{error} {error:?}").contains("private path"));
                assert!(
                    matches!(error, ExportError::Io(e) if e.kind() == io::ErrorKind::StorageFull)
                );
            } else {
                assert!(matches!(error, ExportError::Cancelled));
            }
            assert_eq!(fs::read(&target).unwrap(), b"old export");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        }
    }
}
