# Create a first connection

> **Pre-release.** Development builds open a SQLite file with one button. The numbered wizard below is planned for the first public release.

## Today: Open SQLite Database

1. Start the development build.
2. Choose **Open SQLite Database** on the start screen, or File → **Open SQLite database…** (`Mod+O`). The start screen says: "Open a SQLite file (Mod+O). New sessions start read-only."
3. Pick a local `.db` / `.sqlite` file in the operating-system dialog. Cancelling the dialog creates no session.
4. The session starts read-only. Use a synthetic or disposable file, not a production administrator copy.

Disconnect closes the native session. A reconnect never automatically re-runs a query.

## Planned: connection wizard

1. Open 900DB and choose **Open SQLite Database** or **New connection**.
2. Select PostgreSQL, MySQL, SQLite, or MongoDB.
3. Enter a profile label and the required endpoint/database fields.
4. Leave **Safe mode / read-only intent** enabled.
5. Choose whether to ask for the secret each session or save it in the operating-system credential store.
6. Review TLS settings for a remote connection. Verified hostname and certificate validation are the default.
7. Choose **Test connection**. Testing must not save a password or change the database.
8. Review the engine/version, authenticated principal where available, and any classified error.
9. Save the non-secret profile and connect.

The app will show the active profile, engine, database/schema context, and safety mode in every working tab.

For initial evaluation, use a local synthetic database or a least-privileged test role, not a production administrator account.
