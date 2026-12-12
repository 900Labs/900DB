"""Create a fresh SQLite inventory for the first connection walkthrough."""

from contextlib import closing
from pathlib import Path
import stat
import sys
import tempfile

try:
    import sqlite3
except ImportError:
    sys.exit("Use a Python installation with SQLite support.")


def create_sample() -> Path:
    exports = Path("exports")
    exports.mkdir(mode=0o700, exist_ok=True)
    metadata = exports.lstat()
    # Reject redirected output, including Windows directory junctions.
    if not stat.S_ISDIR(metadata.st_mode) or (
        getattr(metadata, "st_file_attributes", 0) & stat.FILE_ATTRIBUTE_REPARSE_POINT
    ):
        raise OSError("Invalid sample directory")

    folder = Path(tempfile.mkdtemp(prefix="sample-", dir=exports))
    database = exports / folder.name / "inventory.sqlite"
    database.touch(mode=0o600, exist_ok=False)
    with closing(sqlite3.connect(database)) as connection, connection:
        connection.execute(
            "CREATE TABLE items (id INTEGER PRIMARY KEY, name TEXT, quantity INTEGER)"
        )
        connection.executemany(
            "INSERT INTO items VALUES (?, ?, ?)",
            ((i, f"Item {i:03d}", i * 2) for i in range(1, 151)),
        )
    return database


if __name__ == "__main__":
    try:
        print(create_sample().as_posix())
    except (OSError, sqlite3.Error):
        sys.exit("Could not create the sample. Check disk space and use a writable exports directory without links.")
