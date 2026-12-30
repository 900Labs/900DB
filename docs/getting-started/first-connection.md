# Create a first connection

Use the SQLite preview to browse a sample inventory, run one query and save a CSV. New sessions start read-only.

## Open the sample

With the installed Mac app, choose **Open SQLite Database** to try a disposable copy of a `.db`, `.sqlite` or `.sqlite3` file directly. The steps below use the sample inventory.

- **Installed Mac app**  Extract the [verified source archive](install-and-verify.md) into a new empty folder. In Terminal, run `python3 scripts/create-sample.py` from that folder. You only need Python 3.10 or later with SQLite for this step. You can skip npm and Rust.
- **Source build**  Follow [Run from source](../development/local-setup.md#run-from-source). If you skipped the sample, run `python3 scripts/create-sample.py` from the project root in another terminal.

1. Find the path to `inventory.sqlite` in the terminal output. Each run creates a new folder under `exports/` in the source folder.
2. In the desktop window, choose **Open SQLite Database**. In the source folder, open **exports**, then the sample folder named in the terminal. Select **inventory.sqlite**. Cancelling leaves the start screen unchanged.
3. Check that the session says **read-only** and the navigator lists **items**. Leave the session in this mode for the entire walkthrough.

## Browse two pages

Select **items** in the navigator and press Enter to open **Browse**. Set **Sort** to **id**, leave **Ascending** selected and choose **Apply**. The first page contains 100 rows starting at ID 1. Choose **Next** to see the last 50 starting at ID 101. Browse reads one page at a time.

To find a specific item, see [Filter rows](../user-guide/browse-data.md#filter-rows).

## Run a SQLite query

Choose the **Query** tab. Replace the editor contents with this statement and choose **Run**.

```sql
SELECT id, name, quantity FROM items ORDER BY id LIMIT 3;
```

You should see these results.

| id | name | quantity |
|---:|---|---:|
| 1 | Item 001 | 2 |
| 2 | Item 002 | 4 |
| 3 | Item 003 | 6 |

## Save the results

Keep the SQL in the editor. Choose **CSV** and **Export query SQL**. Save as `inventory.csv` in the same sample folder. The app should report **Exported 3 rows (42 bytes)**. Open the file in a text editor. It contains three lines with no header row.

```csv
1,Item 001,2
2,Item 002,4
3,Item 003,6
```

[Export](../user-guide/exports.md) runs the editor SQL again. The `LIMIT 3` controls the size of this export. The Browse page and any grid selection do not limit it.

Choose **Disconnect** when finished. You can delete the generated sample folder after closing the file. The [draft and Activity history](../user-guide/activity-history.md) are stored separately. See [troubleshooting](../reference/troubleshooting.md) for startup, file and query errors.
