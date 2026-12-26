# Browse data and documents

> **Pre-release.** Development builds for SQLite open a dedicated Browse tab (up to 100 rows per page, bound equality filter, column sort). Offset paging is labeled unstable. Keyset paging is not in this build.

The browser is a bounded window into a database result, not a local copy of the whole table or collection.

## SQL tables and views

- Expand a tree branch to load its columns. If that fails, the other branches stay available. Collapse and expand the branch to retry, or press Right Arrow on the failed branch.
- **Refresh metadata** reloads the object list and collapses branches on success. A failed refresh keeps the previous tree available. You can switch objects during a column lookup. Once a page read starts, wait for it to finish or cancel it before opening another object. Then open the new object again.
- **Open object** (`Enter`) or Data → **Browse** opens a Browse tab for the selected table or view. Selecting a name in the tree does not by itself load rows.
- To stop a slow page, keep Browse visible and press `Mod+.`. During column lookup this prevents the read from starting. During a page read, **Browse cancellation requested.** appears in the status bar until the result arrives. If the read finishes first, the page still appears. A late Cancel cannot interrupt the next page. To retry, choose Data → **Refresh page** once the session is idle.
- A page holds up to 100 rows or an estimated 512 KiB. Wide rows can fill a page sooner. The [size estimate](../reference/capability-matrix.md#sqlite-result-limits) includes the overhead of grouping rows. **Next** continues after the last row shown. **Previous** returns to the preceding page. If a single row exceeds the page budget, use Query to select fewer columns.
- Each successful page starts at the top left of the grid. When history is available, the app records its generated `SELECT` in [Activity](activity-history.md) unless you cleared Activity during the read. No automatic `COUNT(*)` runs. The total is unknown.
- Filter and sort columns are limited to names of up to 256 UTF-8 bytes. Generated filters bind a scalar equality value and quote identifiers through the engine adapter. Sort direction is an enum (`asc` / `desc`), not free text.
- For repeatable navigation, sort by a unique column and keep the data unchanged. Each page runs a new read. If the rows or their order change, offset paging can repeat or omit rows. Choose **Apply** to start again at page 1.
- `NULL`, empty text, binary, truncated values, and timestamp types remain distinct.
- The grid renders the visible rows and columns plus a small margin. In a short window, scroll down past the filter and pager to reach the grid.
- A long cell preview shows the first 160 Unicode code points followed by an ellipsis (…). Hover keeps the row height fixed. Use **Inspect value** or a copy command to access the underlying value.

**Previous** is unavailable on the first page. **Next** is unavailable when there are no more rows. Wait for the current operation to finish before changing pages, applying settings, refreshing or resetting.

## When a name is missing

The **Schema** panel warns when it leaves out tables, views or column details. An empty list with this warning can still mean the database contains objects. The [SQLite navigator limits](../reference/capability-matrix.md#sqlite-schema-discovery) count names in UTF-8 bytes, so a name with accented letters can reach the limit sooner.

**Filter** and **Sort** use the available column names. A blank type can mean a column has no declared type or its type was too long to show. The column can still be selected. To read a missing column whose name you know, use a quoted identifier in Query. Use **Refresh metadata** and reopen the object after a schema change.

## Filter rows

In **Browse**, choose a column under **Filter**, enter a value in the `equals…` field and choose **Apply**. Browse shows page 1 of the rows where the column equals that value.

For example, in the [sample inventory](../getting-started/first-connection.md#open-the-sample), choose **name**, enter `Item 010` and choose **Apply**. Only item 10 appears.

- To clear the filter and keep the current sort, choose **(none)** under **Filter**, then choose **Apply**.
- To clear both the filter and the sort, choose **Reset**.

Both actions return to page 1. Leaving the value empty with a column selected filters for an empty string.

## Copy and inspect on Browse cells

A focused Browse cell uses the same copy forms and **Inspect value** modal as Query results. See [Query workbench](query-workbench.md#copying-values). Inspect value is a development-build feature in this tree, not a packaged release.

## Export from Browse

**Export query SQL** is disabled on the Browse tab. The reason is "Export from Browse is not available." File, Data, `Mod+Shift+E`, and the grid item all use that gate. They do not export the Browse page, the current selection, or the current filter.

Switch to Query to export the editor SQL. Page, selection, and filter export are planned. See [Exports](exports.md).

## MongoDB collections

MongoDB documents will use a document list and structured inspector rather than being forced into a relational grid. Missing fields, `null`, nested objects, arrays, ObjectIds, dates, decimals, binary values, and other BSON types remain distinct. Any inferred field view is labeled with the sample size and time; it is not called a schema. There is no MongoDB adapter in this repository.

## Safety

Browsing never runs stored code, downloads remote content embedded in values, or executes a link. Database content and metadata are rendered as untrusted text. Exact row counts and full-value loading are explicit operations because they may be expensive.
