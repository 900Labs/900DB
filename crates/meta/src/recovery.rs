//! File operations for preserving a SQLite database and its sidecars.

use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};

use crate::error::MetaError;
use crate::store::{DB_FILE_NAME, RECOVERY_DIR_NAME};

const SIDECAR_SUFFIXES: [&str; 3] = ["-journal", "-wal", "-shm"];
const MAX_NAME_ATTEMPTS: i64 = 10_000;

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    name.into()
}

fn entry_metadata(path: &Path) -> io::Result<Option<Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) => Ok(Some(metadata)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub(super) fn regular_file_exists(path: &Path) -> Result<bool, MetaError> {
    match entry_metadata(path).map_err(|_| MetaError::PreserveFailed)? {
        Some(metadata) if metadata.is_file() => Ok(true),
        None => Ok(false),
        Some(_) => Err(MetaError::PreserveFailed),
    }
}

pub(super) fn present_sidecars(db_path: &Path) -> Result<Vec<&'static str>, MetaError> {
    let mut present = Vec::new();
    for suffix in SIDECAR_SUFFIXES {
        if regular_file_exists(&with_suffix(db_path, suffix))? {
            present.push(suffix);
        }
    }
    Ok(present)
}

/// Keep an unchanged snapshot alongside the disposable copy SQLite probes.
pub(super) fn probe_copy<T>(
    dir: &Path,
    db_path: &Path,
    sidecars: &[&str],
    probe: impl FnOnce(&Path, &Path) -> Result<T, MetaError>,
) -> Result<T, MetaError> {
    let scratch = create_probe_directory(dir).map_err(|_| MetaError::PreserveFailed)?;
    let result = (|| {
        let snapshot = scratch.join(DB_FILE_NAME);
        clone_family(db_path, &snapshot, sidecars).map_err(|_| MetaError::PreserveFailed)?;
        let probe_dir = scratch.join("probe");
        fs::create_dir(&probe_dir).map_err(|_| MetaError::PreserveFailed)?;
        let copied = probe_dir.join(DB_FILE_NAME);
        clone_family(&snapshot, &copied, sidecars).map_err(|_| MetaError::PreserveFailed)?;
        probe(&copied, &snapshot)
    })();
    // The probe owns its connection and closes it before returning.
    let cleanup = fs::remove_dir_all(scratch).map_err(|_| MetaError::PreserveFailed);
    let state = result?;
    cleanup?;
    Ok(state)
}

fn clone_family(source: &Path, destination: &Path, sidecars: &[&str]) -> io::Result<()> {
    for suffix in family_suffixes(sidecars) {
        fs::copy(
            with_suffix(source, suffix),
            with_suffix(destination, suffix),
        )?;
    }
    Ok(())
}

fn family_suffixes<'a>(sidecars: &'a [&'a str]) -> impl Iterator<Item = &'a str> {
    std::iter::once("").chain(sidecars.iter().copied())
}

fn create_probe_directory(dir: &Path) -> io::Result<PathBuf> {
    for index in 0..MAX_NAME_ATTEMPTS {
        let scratch = dir.join(format!(".900db-meta-probe-{}-{index}", std::process::id()));
        #[cfg(unix)]
        let result = {
            use std::os::unix::fs::DirBuilderExt;
            fs::DirBuilder::new().mode(0o700).create(&scratch)
        };
        #[cfg(not(unix))]
        let result = fs::create_dir(&scratch);
        match result {
            Ok(()) => return Ok(scratch),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

pub(super) fn archive_corrupt(
    dir: &Path,
    source: &Path,
    sidecars: &[&str],
    stamp: i64,
) -> Result<PathBuf, MetaError> {
    archive_family(dir, source, sidecars, stamp).map_err(|_| MetaError::PreserveFailed)
}

pub(super) fn retire_live_family(
    db_path: &Path,
    archived: &Path,
    sidecars: &[&str],
) -> Result<(), MetaError> {
    if present_sidecars(db_path)? != sidecars || !regular_file_exists(db_path)? {
        return Err(MetaError::PreserveFailed);
    }
    for suffix in family_suffixes(sidecars) {
        let unchanged = same_bytes(
            &with_suffix(db_path, suffix),
            &with_suffix(archived, suffix),
        )
        .map_err(|_| MetaError::PreserveFailed)?;
        if !unchanged {
            return Err(MetaError::PreserveFailed);
        }
    }

    // The complete archive exists before any live file is removed. Remove
    // the main name first, so that a failed or interrupted removal leaves
    // orphan sidecars that prevent startup from opening a replacement.
    for suffix in family_suffixes(sidecars) {
        fs::remove_file(with_suffix(db_path, suffix)).map_err(|_| MetaError::PreserveFailed)?;
    }
    Ok(())
}

fn same_bytes(one: &Path, other: &Path) -> io::Result<bool> {
    let mut one = BufReader::new(File::open(one)?);
    let mut other = BufReader::new(File::open(other)?);
    loop {
        let left = one.fill_buf()?;
        let right = other.fill_buf()?;
        let len = left.len().min(right.len());
        if len == 0 {
            return Ok(left.is_empty() && right.is_empty());
        }
        if left[..len] != right[..len] {
            return Ok(false);
        }
        one.consume(len);
        other.consume(len);
    }
}

fn archive_family(
    dir: &Path,
    db_path: &Path,
    sidecars: &[&str],
    stamp: i64,
) -> io::Result<PathBuf> {
    let recovery_dir = dir.join(RECOVERY_DIR_NAME);
    fs::create_dir_all(&recovery_dir)?;
    if !fs::symlink_metadata(&recovery_dir)?.is_dir() {
        return Err(io::Error::from(io::ErrorKind::NotADirectory));
    }
    for index in 0..MAX_NAME_ATTEMPTS {
        let archived = recovery_dir.join(format!("900db-meta-corrupt-{}.db", stamp + index));
        if archive_name_taken(&archived)? {
            continue;
        }
        // Reserve every output exclusively even if another process claimed
        // the name after the directory check.
        match copy_archive(db_path, &archived, sidecars) {
            Ok(()) => {
                // Sync directory entries as well as file contents before
                // the caller can remove any live names.
                sync_directory(&recovery_dir)?;
                sync_directory(dir)?;
                return Ok(archived);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

fn archive_name_taken(db_path: &Path) -> io::Result<bool> {
    for suffix in family_suffixes(&SIDECAR_SUFFIXES) {
        if entry_metadata(&with_suffix(db_path, suffix))?.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

fn copy_archive(source: &Path, archived: &Path, sidecars: &[&str]) -> io::Result<()> {
    let mut main = create_private_file(archived)?;
    let mut created = Vec::new();
    let result = (|| {
        for suffix in sidecars {
            let output = with_suffix(archived, suffix);
            let mut file = create_private_file(&output)?;
            created.push(output);
            copy_and_sync(&with_suffix(source, suffix), &mut file)?;
        }
        copy_and_sync(source, &mut main)
    })();
    drop(main);
    if result.is_err() {
        for path in created {
            // These are only files reserved and written by this attempt.
            let _ = fs::remove_file(path);
        }
        let _ = fs::remove_file(archived);
    }
    result
}

pub(super) fn create_private_file(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

#[cfg(unix)]
pub(super) fn sync_directory(dir: &Path) -> io::Result<()> {
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    File::open(dir)?.sync_all()
}

#[cfg(not(unix))]
pub(super) fn sync_directory(_dir: &Path) -> io::Result<()> {
    // Rust's portable filesystem API has no directory sync on Windows.
    // The individual archive files are synced by copy_and_sync.
    Ok(())
}

fn copy_and_sync(source: &Path, output: &mut File) -> io::Result<()> {
    io::copy(&mut File::open(source)?, output)?;
    output.sync_all()
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            Self(create_probe_directory(&std::env::temp_dir()).unwrap())
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn archive_names_skip_main_and_orphan_sidecar_collisions() {
        let dir = TempDir::new();
        let live_db = dir.0.join(DB_FILE_NAME);
        let live_wal = with_suffix(&live_db, "-wal");
        fs::write(&live_db, b"new damaged database").unwrap();
        fs::write(&live_wal, b"new damaged WAL").unwrap();
        let recovery = dir.0.join(RECOVERY_DIR_NAME);
        fs::create_dir(&recovery).unwrap();
        let prior_db = recovery.join("900db-meta-corrupt-10.db");
        let orphan_shm = recovery.join("900db-meta-corrupt-11.db-shm");
        fs::write(&prior_db, b"prior preserved database").unwrap();
        fs::write(&orphan_shm, b"prior preserved SHM").unwrap();

        let archived = archive_corrupt(&dir.0, &live_db, &["-wal"], 10).unwrap();
        assert_eq!(archived, recovery.join("900db-meta-corrupt-12.db"));
        assert_eq!(fs::read(prior_db).unwrap(), b"prior preserved database");
        assert_eq!(fs::read(orphan_shm).unwrap(), b"prior preserved SHM");
        assert_eq!(fs::read(&archived).unwrap(), b"new damaged database");
        assert_eq!(
            fs::read(with_suffix(&archived, "-wal")).unwrap(),
            b"new damaged WAL"
        );
    }

    #[test]
    fn incomplete_archive_never_removes_live_files() {
        let dir = TempDir::new();
        let live_db = dir.0.join(DB_FILE_NAME);
        let journal = with_suffix(&live_db, "-journal");
        fs::write(&live_db, b"damaged database").unwrap();
        fs::write(&journal, b"journal data").unwrap();

        // The WAL listed for archiving is absent when copying starts.
        let result = archive_corrupt(&dir.0, &live_db, &["-journal", "-wal"], 10);
        assert_eq!(result, Err(MetaError::PreserveFailed));
        assert_eq!(
            fs::read_dir(dir.0.join(RECOVERY_DIR_NAME)).unwrap().count(),
            0
        );
        assert_eq!(fs::read(&live_db).unwrap(), b"damaged database");
        assert_eq!(fs::read(&journal).unwrap(), b"journal data");
    }

    #[test]
    fn a_changed_live_family_cannot_be_removed() {
        let dir = TempDir::new();
        let live_db = dir.0.join(DB_FILE_NAME);
        let live_wal = with_suffix(&live_db, "-wal");
        fs::write(&live_db, b"damaged database").unwrap();
        fs::write(&live_wal, b"wal data").unwrap();
        let archived = archive_corrupt(&dir.0, &live_db, &["-wal"], 10).unwrap();
        fs::write(&live_wal, b"new data").unwrap();

        assert_eq!(
            retire_live_family(&live_db, &archived, &["-wal"]),
            Err(MetaError::PreserveFailed)
        );
        assert_eq!(fs::read(&live_db).unwrap(), b"damaged database");
        assert_eq!(fs::read(&live_wal).unwrap(), b"new data");
        assert_eq!(
            fs::read(with_suffix(&archived, "-wal")).unwrap(),
            b"wal data"
        );

        fs::write(&live_wal, b"wal data").unwrap();
        let appeared = with_suffix(&live_db, "-shm");
        fs::write(&appeared, b"new file").unwrap();
        assert_eq!(
            retire_live_family(&live_db, &archived, &["-wal"]),
            Err(MetaError::PreserveFailed)
        );
        assert!(live_db.exists() && live_wal.exists() && appeared.exists());
    }
}
