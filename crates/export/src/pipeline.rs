//! Synchronous, cancellation-aware export driver.
//!
//! [`stream`] pulls one row at a time from a [`RowSource`]. The driver holds
//! one row, one encoder buffer and a bounded writer buffer. It streams to
//! completion without imposing a preview cap. See the million-row test below.
//!
//! The driver checks the shared cancellation token before the first row and
//! every [`CANCEL_CHECK_EVERY`] rows. [`StreamingWriter::finalize_with_cancel`]
//! checks again on end of input and after syncing the temporary file.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use db900db_connectors::Row;

use crate::result::{ExportError, ExportResult, RowEncoder};
use crate::writer::StreamingWriter;

/// Number of rows written between two cancel-token checks.
///
/// Cooperative cancel bounds cancel latency to one batch: even a source
/// producing rows in a tight loop responds to a set token within at most this
/// many additional rows. Kept modest so cancel is observably prompt while still
/// amortizing the atomic load to a negligible cost.
pub const CANCEL_CHECK_EVERY: u64 = 1024;

/// A pull-based source of rows for [`stream`].
///
/// Each call yields the next row, or `Ok(None)` at end of source. A source MUST
/// yield rows lazily (one at a time, e.g. a cursor/generator) and MUST NOT
/// internally buffer the full result set — doing so would defeat the streaming
/// memory bound proven by [`stream`] and the 1M-row proof test.
///
/// A blanket implementation covers any `Iterator<Item = Result<Row, ExportError>>`,
/// so an in-memory iterator, a cursor wrapper, or a hand-written generator can
/// be passed to [`stream`] directly.
pub trait RowSource {
    /// Yield the next row, or `Ok(None)` when the source is exhausted.
    fn next_row(&mut self) -> Result<Option<Row>, ExportError>;
}

impl<I> RowSource for I
where
    I: Iterator<Item = Result<Row, ExportError>>,
{
    fn next_row(&mut self) -> Result<Option<Row>, ExportError> {
        self.next().transpose()
    }
}

/// Drive `source` through `writer`, publishing only the complete output.
/// Observed cancellation returns [`ExportError::Cancelled`]. Cancellation,
/// source errors and write or encode failures all trigger best-effort cleanup.
pub fn stream<S, E>(
    mut source: S,
    mut writer: StreamingWriter<E>,
    cancel: &AtomicBool,
) -> Result<ExportResult, ExportError>
where
    S: RowSource,
    E: RowEncoder,
{
    // Counter since the last cancel check; a check runs whenever this is zero
    // (including before the first row).
    let mut since_check: u64 = 0;
    loop {
        if since_check == 0 && cancel.load(Ordering::Acquire) {
            writer.cancel_and_cleanup();
            return Err(ExportError::Cancelled);
        }
        match source.next_row() {
            Ok(Some(row)) => {
                writer.write_row(&row)?;
                // `row` is dropped at the end of this arm, BEFORE the next
                // `next_row()` pull: peak live memory stays O(1 row + buffers).
                since_check += 1;
                if since_check >= CANCEL_CHECK_EVERY {
                    since_check = 0;
                }
            }
            Ok(None) => return writer.finalize_with_cancel(cancel),
            Err(e) => {
                // Source failure: never produced a partial finalize. Clean up.
                writer.cancel_and_cleanup();
                return Err(e);
            }
        }
    }
}

/// `Arc<AtomicBool>`-friendly entry retained for ergonomic call sites that
/// already hold the shared token by handle. Equivalent to [`stream`] with one
/// extra deref; provided so callers can write `stream_arc(src, w, &arc)`.
pub fn stream_arc<S, E>(
    source: S,
    writer: StreamingWriter<E>,
    cancel: &Arc<AtomicBool>,
) -> Result<ExportResult, ExportError>
where
    S: RowSource,
    E: RowEncoder,
{
    stream(source, writer, cancel)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::csv::{CsvEncoder, CsvMode};
    use crate::ndjson::NdjsonEncoder;
    use crate::result::ExportFormat;
    use db900db_connectors::DbValue;

    use std::alloc::{GlobalAlloc, Layout, System};
    use std::cell::Cell;
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering as AOrdering};
    use std::thread;

    // ---- boundedness observability: a counting global allocator ----------------
    //
    // The 1M-row test uses this to record the peak live allocation (logical
    // bytes: alloc minus dealloc) observed during the streaming call, proving
    // empirically that peak RSS is `O(batch)`, NOT `O(total rows)`. It wraps the
    // system allocator (no recursion) and is the ONLY global allocator in this
    // test binary. All allocator traffic in the binary flows through it, so the
    // 1M test snapshots the peak tightly around `stream()` (before the file
    // read-back) and the heavy export tests are mutually exclusive via
    // `HEAVY_LOCK` so their (also small, streaming) peaks do not overlap.

    static CURRENT: AtomicU64 = AtomicU64::new(0);
    static PEAK: AtomicU64 = AtomicU64::new(0);

    struct TrackingAlloc;

    unsafe impl GlobalAlloc for TrackingAlloc {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let ptr = System.alloc(layout);
            if !ptr.is_null() {
                bump(layout.size());
            }
            ptr
        }
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            CURRENT.fetch_sub(layout.size() as u64, AOrdering::Relaxed);
            System.dealloc(ptr, layout);
        }
    }

    fn bump(size: usize) {
        let after = CURRENT.fetch_add(size as u64, AOrdering::Relaxed) + size as u64;
        // Monotonic max.
        let mut seen = PEAK.load(AOrdering::Relaxed);
        while after > seen {
            match PEAK.compare_exchange_weak(seen, after, AOrdering::Relaxed, AOrdering::Relaxed) {
                Ok(_) => break,
                Err(actual) => seen = actual,
            }
        }
    }

    #[global_allocator]
    static A: TrackingAlloc = TrackingAlloc;

    /// Serialize the memory-heavy export tests so their measured peaks never
    /// overlap (each export test is itself streaming, so its peak is small, but
    /// isolating them keeps the 1M bound assertion crisp).
    static HEAVY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    // ---- test helpers ----------------------------------------------------------

    /// A lazy synthetic row generator. Holds O(1) state only (two counters and
    /// an optional shared progress counter) — it CANNOT buffer the row set, which
    /// is the structural half of the boundedness proof.
    ///
    /// Each row is `[Integer(n), Text("row-<n>-<payload>"), Boolean(n even)]`.
    /// With `payload_len` ~96 the NDJSON encoding is ~150 bytes/row, so 1M rows
    /// is ~150 MB if ever collected — far above the streaming peak asserted in
    /// the 1M test.
    struct SyntheticRows {
        remaining: u64,
        n: u64,
        payload_len: usize,
        /// If set, bumped once per yielded row so a test can synchronize with the
        /// worker without sleeping (used by the cancel test).
        progress: Option<Arc<AtomicU64>>,
    }

    impl SyntheticRows {
        /// Finite generator of `total` rows with a ~96-byte text payload.
        fn finite(total: u64) -> Self {
            SyntheticRows {
                remaining: total,
                n: 0,
                payload_len: 96,
                progress: None,
            }
        }
        /// Effectively endless generator that bumps `progress` per row.
        fn endless_counting(progress: Arc<AtomicU64>) -> Self {
            SyntheticRows {
                remaining: u64::MAX,
                n: 0,
                payload_len: 96,
                progress: Some(progress),
            }
        }
    }

    impl Iterator for SyntheticRows {
        type Item = Result<Row, ExportError>;

        fn next(&mut self) -> Option<Self::Item> {
            if self.remaining == 0 {
                return None;
            }
            self.remaining -= 1;
            self.n += 1;
            if let Some(p) = &self.progress {
                p.store(self.n, AOrdering::Release);
            }
            let payload = "x".repeat(self.payload_len);
            let row = Row {
                values: vec![
                    DbValue::Integer {
                        digits: self.n.to_string(),
                        bits: 64,
                        signed: true,
                    },
                    DbValue::Text(format!("row-{}-{}", self.n, payload)),
                    DbValue::Boolean(self.n.is_multiple_of(2)),
                ],
            };
            Some(Ok(row))
        }
    }

    /// Test-only `RowEncoder` that delegates to an inner encoder and injects a
    /// synthetic disk-full failure once the inner encoder has produced more than
    /// `byte_budget` bytes in total.
    ///
    /// The writer takes the same cleanup path after an encoding error or
    /// a failed write. This injection exercises it without a tiny filesystem.
    struct FailingEncoder<E> {
        inner: E,
        byte_budget: u64,
        produced: Cell<u64>,
    }

    impl<E: RowEncoder> RowEncoder for FailingEncoder<E> {
        fn format(&self) -> ExportFormat {
            self.inner.format()
        }

        fn encode_row(&self, row: &Row, out: &mut String) -> Result<(), ExportError> {
            let before = out.len();
            self.inner.encode_row(row, out)?;
            let appended = (out.len() - before) as u64;
            let total = self.produced.get() + appended;
            self.produced.set(total);
            if total > self.byte_budget {
                return Err(ExportError::Io(std::io::Error::new(
                    std::io::ErrorKind::StorageFull,
                    "simulated disk full (injected by FailingEncoder)",
                )));
            }
            Ok(())
        }
    }

    /// Count `\n`-terminated lines by streaming the file (O(buffer) memory), so
    /// the read-back itself never threatens the boundedness assertion.
    fn count_lines(path: &Path) -> u64 {
        let f = fs::File::open(path).expect("open finalized file");
        let mut r = BufReader::new(f);
        let mut buf: Vec<u8> = Vec::with_capacity(8 * 1024);
        let mut lines: u64 = 0;
        loop {
            let n = r.read_until(b'\n', &mut buf).expect("read line");
            if n == 0 {
                break;
            }
            if buf.last() == Some(&b'\n') {
                lines += 1;
            }
            buf.clear();
        }
        lines
    }

    // ---- tests -----------------------------------------------------------------

    #[test]
    fn stream_to_completion_finalizes_target_with_exact_count() {
        let _g = HEAVY_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("happy.ndjson");

        let writer = StreamingWriter::open(&target, NdjsonEncoder::new()).unwrap();
        let cancel = AtomicBool::new(false);
        let result = stream(SyntheticRows::finite(5000), writer, &cancel).expect("finalize");

        assert_eq!(result.rows_written, 5000);
        assert_eq!(result.format, ExportFormat::Ndjson);
        assert!(!result.truncated, "no cap in this slice");
        assert!(target.exists(), "target exists after finalize");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        assert_eq!(count_lines(&target), 5000, "one NDJSON line per row");
    }

    #[test]
    fn cancel_before_start_aborts_with_no_target() {
        let _g = HEAVY_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("cancelpre.csv");

        let writer = StreamingWriter::open(&target, CsvEncoder::new()).unwrap();
        let cancel = AtomicBool::new(true); // already set
        let err = stream(SyntheticRows::finite(1000), writer, &cancel).unwrap_err();

        assert!(matches!(err, ExportError::Cancelled), "got {err:?}");
        assert_eq!(err.label(), "export_cancelled");
        assert!(!target.exists(), "no target on pre-cancel");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn cancel_mid_stream_aborts_and_cleans_up() {
        let _g = HEAVY_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("cancelmid.csv");

        // Shared cancel token + progress counter across the two threads.
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU64::new(0));

        let cancel_worker = Arc::clone(&cancel);
        let progress_worker = Arc::clone(&progress);
        let target_worker = target.clone();

        // Spawn the export on a plain std::thread (NO tokio). The source is
        // effectively endless so only the cancel token stops it.
        let handle = thread::spawn(move || {
            let writer = StreamingWriter::open(&target_worker, CsvEncoder::new()).unwrap();
            stream(
                SyntheticRows::endless_counting(progress_worker),
                writer,
                &cancel_worker,
            )
        });

        // Wait until the worker has written past the first batch, THEN request
        // cancel — deterministically, without sleeping.
        while progress.load(AOrdering::Acquire) < 2048 {
            thread::yield_now();
        }
        cancel.store(true, AOrdering::Release);

        let err = handle.join().expect("worker panicked").unwrap_err();
        assert!(matches!(err, ExportError::Cancelled), "got {err:?}");
        assert_eq!(err.label(), "export_cancelled");

        // Abort + temp cleanup + NO target (no partial finalize).
        assert!(!target.exists(), "target MUST NOT exist after cancel");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

        // Sanity: the worker got far enough to have written real rows.
        let written = progress.load(AOrdering::Acquire);
        assert!(
            written >= CANCEL_CHECK_EVERY,
            "worker should have written at least one batch before cancel; got {written}"
        );
    }

    #[test]
    fn write_failure_cleans_up_and_never_finalizes() {
        let _g = HEAVY_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("diskfull.ndjson");

        // Fail once more than ~1 KiB has been encoded: several rows succeed and
        // land in the `.part`, then the next row trips the simulated disk-full.
        let failing = FailingEncoder {
            inner: NdjsonEncoder::new(),
            byte_budget: 1024,
            produced: Cell::new(0),
        };
        let writer = StreamingWriter::open(&target, failing).unwrap();
        let cancel = AtomicBool::new(false);
        let err = stream(SyntheticRows::finite(100_000), writer, &cancel).unwrap_err();

        // Disk-full surfaces in the io category.
        assert!(matches!(err, ExportError::Io(_)), "got {err:?}");
        assert_eq!(err.label(), "export_io");

        // Cleanup + no partial finalize.
        assert!(
            !target.exists(),
            "target MUST NOT exist after write failure"
        );
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    /// 1M-row bounded-RSS proof.
    ///
    /// Completes, exact row count, and peak live memory during the streaming
    /// call is bounded far below the full-dataset size — proving the streaming
    /// property (O(batch), not O(total rows)).
    ///
    /// How boundedness is proven (two independent arguments):
    ///
    /// 1. **Structural (primary, compiler-enforced):**
    ///    - The generator `SyntheticRows` holds exactly `{ remaining, n,
    ///      payload_len, progress }` — `O(1)`. It cannot retain the row set; it
    ///      is constructed with `finite(1_000_000)` and yields rows on demand.
    ///    - The `stream` loop binds each row in a local `row` dropped at the end
    ///      of the arm BEFORE the next pull, and there is no `Vec<Row>` anywhere
    ///      in the driver. Peak live memory is therefore O(1 row + the writer's
    ///      8 KiB BufWriter + the per-row encode buffer).
    ///
    /// 2. **Empirical (corroborating):** the counting global allocator records
    ///    peak live bytes during the `stream()` call. The full 1M-row dataset
    ///    encodes to ~150 MB; a non-streaming (collect-all) path would need to
    ///    hold that in memory. We assert the observed peak is at least an order
    ///    of magnitude below the dataset size.
    #[test]
    fn one_million_rows_stream_to_completion_bounded() {
        let _g = HEAVY_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("onem.ndjson");

        const ROWS: u64 = 1_000_000;
        // ~96-byte payload => ~150 bytes/NDJSON-line => ~150 MB if collected.
        const DATASET_BYTES_APPROX: u64 = ROWS * 150;
        // Empirical peak ceiling: 12 MB is ~12x below the dataset size and far
        // above any plausible streaming peak (writer 8 KiB + per-row encode
        // buffer + test harness baseline). Loosened deliberately so the
        // assertion is robust across hosts while still falsifying O(total rows).
        const STREAMING_PEAK_CEIL: u64 = 12 * 1024 * 1024;

        let writer = StreamingWriter::open(&target, NdjsonEncoder::new()).unwrap();
        let cancel = AtomicBool::new(false);

        let peak_before = PEAK.load(AOrdering::Relaxed);
        let source = SyntheticRows::finite(ROWS);
        let result = stream(source, writer, &cancel).expect("1M finalize");
        let peak_after = PEAK.load(AOrdering::Relaxed);

        // Completes with an exact row count.
        assert_eq!(result.rows_written, ROWS);
        assert_eq!(result.format, ExportFormat::Ndjson);
        assert!(target.exists());

        // Read back via streaming (O(buffer) memory) and confirm exact lines.
        assert_eq!(
            count_lines(&target),
            ROWS,
            "one line per row, no more no less"
        );

        // Empirical boundedness: peak observed during streaming.
        let observed = peak_after;
        let baseline_drift = peak_before; // peak is monotonic; before <= after
        let _ = baseline_drift;
        assert!(
            observed < STREAMING_PEAK_CEIL,
            "streaming peak {observed} bytes >= ceil {STREAMING_PEAK_CEIL}; \
             dataset is ~{DATASET_BYTES_APPROX} bytes, so this is NOT bounded",
        );
        // The dataset is far larger than the observed peak => O(batch), not O(n).
        assert!(
            DATASET_BYTES_APPROX > 10 * observed,
            "dataset {DATASET_BYTES_APPROX} not at least 10x the observed peak {observed}",
        );
    }

    /// CSV path also streams to completion (format-agnostic driver check).
    #[test]
    fn csv_stream_to_completion() {
        let _g = HEAVY_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("csvstream.csv");

        let writer = StreamingWriter::open(&target, CsvEncoder::with_mode(CsvMode::Safe)).unwrap();
        let cancel = AtomicBool::new(false);
        let result = stream(SyntheticRows::finite(1000), writer, &cancel).expect("csv finalize");

        assert_eq!(result.rows_written, 1000);
        assert_eq!(result.format, ExportFormat::Csv);
        assert!(target.exists());
    }
}
