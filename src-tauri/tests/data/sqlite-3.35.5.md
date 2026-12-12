# SQLite 3.35.5 test database

`sqlite-3.35.5.hex` encodes every byte of a 1,024-byte synthetic database created by the SQLite 3.35.5 command-line shell. The decoded SHA-256 is `ef628cef3083e5e1bf9f8388c876ef6be96764ca7d8edba694fd62fec7ed7420`. The test decodes and opens the stored bytes directly.

Generate it in an empty scratch directory on macOS or Linux with a C compiler and Python 3. Verify the archive and source checksums before building. [Release archive checksum](https://github.com/osquery/third-party-sqlite/releases/tag/3.35.5-1), [SQLite amalgamation checksum](https://www.sqlite.org/releaselog/3_35_5.html)

```sh
set -eu
curl --fail --location --proto '=https' -O https://www.sqlite.org/2021/sqlite-amalgamation-3350500.zip
printf '%s  %s\n' b49409ef123e193e719e2536f9b795482a69e61a9cc728933739b9024f035061 \
  sqlite-amalgamation-3350500.zip | shasum -a 256 -c -
unzip -q sqlite-amalgamation-3350500.zip
python3 - <<'PY'
from hashlib import sha3_256
from pathlib import Path

source = Path("sqlite-amalgamation-3350500/sqlite3.c").read_bytes()
assert sha3_256(source).hexdigest() == "e42291343e8f03940e57fffcf1631e7921013b94419c2f943e816d3edf4e1bbe"
PY
cc -O2 -DSQLITE_OMIT_LOAD_EXTENSION sqlite-amalgamation-3350500/shell.c \
  sqlite-amalgamation-3350500/sqlite3.c -o sqlite3-3350500 -lpthread -lm
./sqlite3-3350500 -version
./sqlite3-3350500 -batch -bail -init /dev/null sqlite-3.35.5.db <<'SQL'
PRAGMA page_size = 512;
PRAGMA user_version = 7;
CREATE TABLE legacy_items (id INTEGER PRIMARY KEY, label TEXT NOT NULL, weight REAL, payload BLOB);
INSERT INTO legacy_items VALUES (1, 'Ångström', 1.25, X'00FF10'), (9007199254740993, 'second', NULL, X'');
SQL
python3 - <<'PY'
from hashlib import sha256
from pathlib import Path

db = Path("sqlite-3.35.5.db").read_bytes()
assert len(db) == 1024
assert db.startswith(b"SQLite format 3\0")
assert db[24:28] == db[92:96]
assert int.from_bytes(db[96:100], "big") == 3035005
assert sha256(db).hexdigest() == "ef628cef3083e5e1bf9f8388c876ef6be96764ca7d8edba694fd62fec7ed7420"
Path("sqlite-3.35.5.hex").write_text("".join(
    db[offset:offset + 32].hex() + "\n" for offset in range(0, len(db), 32)
), encoding="ascii")
PY
```

The version command prints `3.35.5 2021-04-19 18:32:05 1b256d97b553a9611efca188a3d995a2fff712759044ba480f9a0c9e98fae886`. The database header independently records the version of the library that last wrote the file. [SQLite database file format](https://www.sqlite.org/fileformat2.html)
