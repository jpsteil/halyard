# Halyard

A native client for IBM i: 5250 terminal, SPOOL files, IFS browser and SQL, written in Rust.

    cargo run --release            # normal use
    cargo run --release -- --demo  # built-in fictional host, nothing leaves this computer

## What it does
- **Terminal**: TN5250E over TCP or TLS, 24x80 and 27x132, code page 037, type-ahead, block copy and paste, clickable function keys. Keys, colours and text size can be changed, and macros recorded.
- **SPOOL files**: list, search, group, preview \*SCS output, save as text or PDF, print, hold, release, delete. Change the output queue, copies, form type or order, and answer printer messages.
- **Files**: browse the IFS, preview as UTF-8 or EBCDIC, download to `~/Downloads`, upload (or drop files on the window), make folders, rename and delete.
- **SQL**: run the statement at the cursor, the selection or a whole script, with paging, total counts and cancel. Sort, resize, search and copy results, view one row as a record, and save as Excel, CSV, JSON or PDF. Fields, Statistics (times, indexes) and Log tabs, plus saved queries. Sorting, searching and saving cover the rows loaded; tick Show all to load up to 100,000.

  Browse schemas, tables and columns, fill in `:name` or `?` when a query runs, and edit cells of a simple one-table query.
- **Everywhere**: nine themes, and session sets that open a group of tabs together, from the sidebar or when Halyard starts. The window reopens where you left it, at the same size.

Uploads send files byte for byte. The system is told the text is UTF-8 (CCSID 1208) if it is, and Windows-1252 otherwise. Only empty folders can be deleted. SPOOL changes and message replies run CL commands (CHGSPLFA, SNDRPY) through the database server, so they need its port as well. Replies to messages leave the message on its queue. The list of messages covers QSYSOPR and queues named like the printers concerned.

Editing a cell finds its row by the values it was read with. Halyard first checks that exactly one row matches, so a row that has changed since, or that has an identical twin, is refused.

Each SQL tab has an Auto-commit switch. It starts on, so every statement takes effect at once and can't be undone. On a system marked as production it starts off: changes wait, visible in that tab, until you choose Commit or Roll back, and a script stops at its first failure. Waiting changes keep their rows locked, need a journaled table, and are undone by the system if the connection ends; Halyard asks before you close a tab, sign off or quit with changes waiting. System commands run through QCMDEXC aren't part of the transaction. Other jobs reading without commitment control can see changes before you commit them.

Halyard asks before a DROP, a TRUNCATE, an UPDATE or DELETE without WHERE, or a CREATE OR REPLACE TABLE that deletes the rows, including inside a BEGIN … END block or a subquery. It also asks before QCMDEXC runs a command that deletes or ends something, and before SQL or commands it can't read in advance. On a system marked as production it asks before every UPDATE, DELETE, MERGE, ALTER and most QCMDEXC commands too. Other INSERT, CREATE and CALL statements don't ask, so what a procedure or trigger does isn't checked.

In CSV files and copied rows, text that a spreadsheet would run as a formula (such as `=A1`) gets an apostrophe in front. Excel, JSON and PDF files, and a single copied cell, keep the exact text.

## Keys
These are the usual ones. Preferences, Terminal keys changes them, and can tell the left Ctrl from the right.

| Key | Action |
| --- | --- |
| Ctrl (tap), Ctrl+R | Reset |
| Esc / Shift+Esc | Attention / System Request |
| Ctrl+Enter / Ctrl+- | Field Exit / Field Minus |
| Shift+F1 to F12 | F13 to F24 |
| Ctrl+Delete / Ctrl+D | Erase to end of field / Dup |
| Page Up / Page Down | Roll Down / Roll Up |

### Macros
In a 5250 tab, choose Keys, Record macro. A macro checks that each screen is the one it was recorded on, by its title, and stops if it isn't. Hidden input, such as a password, is never recorded: the macro waits while you type it and press Enter. Esc or Reset stops a macro.

SQL tab:

| Key | Action |
| --- | --- |
| F5, Ctrl+Enter | Run the selection or the statement at the cursor |
| Ctrl+F5 | Run every statement |
| Esc | Cancel |
| Ctrl+F | Find in the editor |
| Ctrl+C, Ctrl+A | Copy or select rows, when the results have focus |
| Left / Right / Home / End | Move between records in the record view |

## Ports
Terminal 992 (TLS) or 23. Host servers 9471 (SQL), 9473, 9474, 9476 (TLS) or 8471 (SQL), 8473, 8474, 8476.

## Security
Sign on once per system: SPOOL files, Files and SQL share it until you sign off or close Halyard, and a refused password is never retried. Terminals still ask, on the system's own sign-on screen. Passwords are held in memory only: once a system has said how it wants them scrambled, Halyard keeps just that scrambled form, and wipes it when the last tab using it is done. Someone who stole that form could still sign on with it. If a system later asks for a weaker password level, Halyard asks you before sending any form of your password. Macros hold the other text you typed while recording. Settings, with macros, live in `~/.config/halyard/config.json` (`%APPDATA%\Halyard` on Windows), the window's place in `window.ron`, saved queries in `queries.json` and the last 500 statements per system in `sql-log.json` beside it. The log holds the full SQL text, including any values typed in it. On Linux these files are readable only by you; on Windows they rely on your user profile being private. Self-signed certificates are refused until you accept their fingerprint.

## Not implemented
Data transfer to IBM i tables, printer sessions, Visual Explain, double-byte languages, code pages other than 037, enhanced 5250 windows, field resequencing, AFP preview, uploading or deleting whole folder trees.

## Provenance
Written from public documentation (RFC 1205, RFC 4777) and wire-format facts published in IBM's open-source JTOpen. It contains no code, artwork or fonts from IBM i Access Client Solutions. Not affiliated with IBM.

## Windows

Build from Linux with the `x86_64-pc-windows-gnu` Rust target and the `mingw-w64` package:

```
tools/build-windows.sh
```

The result is `dist/halyard.exe`, one file that needs nothing else installed. It draws with DirectX 12, falling back to OpenGL. `.cargo/config.toml` picks Rust's own linker, because the one in Ubuntu 22.04 makes programs that crash on real Windows; the script checks for that. Printing draws the pages straight on the printer, laid out as the PDF is, because Windows has no dependable way to print a PDF.

## Mac

The Mac version is built on a Mac, because Apple's SDK may only be used on one. GitHub does it, see Releases below, or run `tools/build-mac.sh` on a Mac of your own.

One app covers Apple Silicon and Intel, from macOS 11. It isn't signed by an Apple developer account, so macOS blocks it the first time: open it once, then choose Open Anyway in System Settings, Privacy & Security. In the SQL tab use Cmd where the keys above say Ctrl, and Shift+Cmd+Enter to run every statement. Terminal keys keep Ctrl. Cmd+Q asks about uncommitted changes, but Quit in the Dock's menu doesn't.

## Installers

```
tools/build-deb.sh
tools/build-setup.sh
```

The first makes `dist/halyard_VERSION_amd64.deb`, which needs this computer's version of Linux or newer. The second makes `dist/halyard-setup-VERSION.exe` and needs the `nsis` package. It installs for the current user without an administrator, and `/S` installs it silently. Removing Halyard on either system leaves settings, saved queries and the SQL log in place. The version comes from `Cargo.toml`.

## Releases

GitHub builds the installers for all three systems and checks that each one starts: see `.github/workflows/build.yml`. To release, set the version in `Cargo.toml`, push it, then push a matching tag such as `v0.1.4`. When everything passes, the installers are in a draft on the Releases page, ready for notes and publishing. Pushing a branch whose name starts with `build` does the same without a release.

## License
MIT, see `LICENSE`. The Fira fonts are under the SIL Open Font License, see `assets/README.md`.
