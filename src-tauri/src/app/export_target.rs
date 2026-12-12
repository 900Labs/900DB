//! Native protection for the SQLite files used by open connections.

use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Weak};

use db900db_export::ExportError;

const COMPANION_SUFFIXES: [&str; 3] = ["-journal", "-wal", "-shm"];

pub(super) struct ExportProtection {
    workspace: Option<SqliteFileFamily>,
    live: Vec<Weak<SqliteFileFamily>>,
}

impl ExportProtection {
    pub(super) fn new(workspace: Option<&Path>) -> Self {
        Self {
            workspace: workspace.map(|path| SqliteFileFamily::new(path, None)),
            live: Vec::new(),
        }
    }

    /// The caller holds the publication lock from opening the connection
    /// through registration. The connection owns the strong reference.
    pub(super) fn register(
        &mut self,
        path: &str,
        sqlite_path: Option<&str>,
    ) -> Option<Arc<SqliteFileFamily>> {
        if path == ":memory:" || sqlite_path == Some("") {
            return None;
        }
        let family = Arc::new(SqliteFileFamily::new(
            Path::new(path),
            sqlite_path.map(Path::new),
        ));
        self.live.retain(|entry| entry.strong_count() != 0);
        self.live.push(Arc::downgrade(&family));
        Some(family)
    }

    pub(super) fn check(&self, target: &Path) -> Result<(), ExportError> {
        let target = Destination::read(target).map_err(redact_io)?;
        if let Some(workspace) = &self.workspace {
            workspace.check(&target)?;
        }
        for family in self.live.iter().filter_map(Weak::upgrade) {
            family.check(&target)?;
        }
        Ok(())
    }
}

pub(super) struct SqliteFileFamily {
    locations: Vec<Location>,
}

impl SqliteFileFamily {
    fn new(path: &Path, sqlite_path: Option<&Path>) -> Self {
        // Keep the selected name and SQLite's actual name. A symlink can have
        // a different basename and SQLite can derive companions from its
        // resolved name. Canonicalization also covers path spellings the VFS
        // can accept without expanding them (e.g. Windows short names).
        let canonical = path.canonicalize().ok();
        let mut locations = Vec::new();
        for path in [Some(path), sqlite_path, canonical.as_deref()]
            .into_iter()
            .flatten()
        {
            let path = std::path::absolute(path).unwrap_or_else(|_| path.to_owned());
            if !locations
                .iter()
                .any(|entry: &Location| entry.database == path)
            {
                locations.push(Location::new(path));
            }
        }
        Self { locations }
    }

    fn check(&self, target: &Destination) -> Result<(), ExportError> {
        for location in &self.locations {
            if location.protects(target).map_err(redact_io)? {
                return Err(ExportError::ProtectedDestination);
            }
        }
        Ok(())
    }
}

struct Location {
    database: PathBuf,
    companions: [PathBuf; 3],
    // The open connection keeps the main inode alive across a rename. Read
    // companion identities on demand because SQLite can remove and recreate
    // them while the connection stays open.
    #[cfg(unix)]
    opened_identity: Option<FileIdentity>,
}

impl Location {
    fn new(database: PathBuf) -> Self {
        let companions = COMPANION_SUFFIXES.map(|suffix| {
            let mut path = database.as_os_str().to_owned();
            path.push(suffix);
            path.into()
        });
        Self {
            #[cfg(unix)]
            opened_identity: file_identity(&database).ok().flatten(),
            database,
            companions,
        }
    }

    fn protects(&self, target: &Destination) -> io::Result<bool> {
        #[cfg(unix)]
        if self.opened_identity.as_ref().is_some_and(|identity| {
            target.existing.as_ref() == Some(identity)
                || target.companion_of.as_ref() == Some(identity)
        }) {
            return Ok(true);
        }
        let directory = self.database.parent().unwrap_or_else(|| Path::new("."));
        for protected in std::iter::once(&self.database).chain(&self.companions) {
            if protected == &target.path {
                return Ok(true);
            }
            if protected.file_name() == target.path.file_name()
                && matches_identity(directory, target.directory.as_ref())?
            {
                return Ok(true);
            }
            if matches_identity(protected, target.existing.as_ref())? {
                return Ok(true);
            }
        }
        // The companion may not have been created yet. Resolve the filename
        // with its suffix removed so the filesystem can recognize case,
        // normalization or other aliases of the database's basename.
        matches_identity(&self.database, target.companion_of.as_ref())
    }
}

struct Destination {
    path: PathBuf,
    directory: Option<FileIdentity>,
    existing: Option<FileIdentity>,
    companion_of: Option<FileIdentity>,
}

impl Destination {
    fn read(path: &Path) -> io::Result<Self> {
        let path = std::path::absolute(path)?;
        let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
        let companion_of = match companion_base(&path) {
            Some(base) => file_identity(&base)?,
            None => None,
        };
        Ok(Self {
            directory: file_identity(parent)?,
            existing: file_identity(&path)?,
            companion_of,
            path,
        })
    }
}

fn companion_base(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_str()?;
    COMPANION_SUFFIXES.iter().find_map(|suffix| {
        let (base, ending) = name.split_at_checked(name.len().checked_sub(suffix.len())?)?;
        (!base.is_empty() && ending.eq_ignore_ascii_case(suffix)).then(|| path.with_file_name(base))
    })
}

fn matches_identity(path: &Path, identity: Option<&FileIdentity>) -> io::Result<bool> {
    let Some(identity) = identity else {
        return Ok(false);
    };
    Ok(file_identity(path)?.as_ref() == Some(identity))
}

#[cfg(unix)]
type FileIdentity = (u64, u64);
#[cfg(not(unix))]
type FileIdentity = same_file::Handle;

fn file_identity(path: &Path) -> io::Result<Option<FileIdentity>> {
    // On POSIX, closing a separate descriptor to the same inode could
    // release SQLite's process-wide locks. Compare using stat alone.
    #[cfg(unix)]
    let result = {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(path).map(|metadata| (metadata.dev(), metadata.ino()))
    };
    #[cfg(not(unix))]
    let result = same_file::Handle::from_path(path);

    match result {
        Ok(identity) => Ok(Some(identity)),
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            ) =>
        {
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

fn redact_io(error: io::Error) -> ExportError {
    ExportError::Io(error.kind().into())
}
