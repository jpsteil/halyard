# Halyard

A native client for IBM i: 5250 terminal, SSH, SPOOL files, IFS browser, source editor and SQL, written in Rust.

    cargo run --release            # normal use
    cargo run --release -- --demo  # built-in fictional host, nothing leaves this computer

The user manual is `docs/manual.pdf`, which the Manual button at the top right opens. To change it, edit `docs/manual.md` and run `tools/build-manual.py`, which needs LibreOffice; `--pictures` takes its pictures again.

## What it does
- **Terminal**: TN5250E over TCP or TLS, 24x80 and 27x132, ten Western European code pages, type-ahead, block copy and paste, clickable function keys. Keys, text size, the cursor's shape and every colour can be changed for each system, and macros recorded. Closing a session that looks signed on asks first; Preferences turns that off.
- **SPOOL files**: list, search, group, preview \*SCS output and find text in it or in every file listed, save as text or PDF, print, hold, release, delete. Change the output queue, copies, form type or order, and answer printer messages.
- **SSH**: a shell in a tab, with the same sign-on as the rest. The server's key is checked before the password is sent, and a changed key stops the connection. Passwords only, no key files. **Ports** forwards ports of the system to 127.0.0.1 on this computer while the tab is connected, to reach a web server there, for example.
- **Files**: browse the IFS, preview as UTF-8 or EBCDIC, download to `~/Downloads`, upload (or drop files on the window), make folders, rename and delete. Create text files, and edit those up to 2 MB in place. The editor colours common languages by file type, RPG, CL, DDS, COBOL and SQL among them, here and in Source. RPG and DDS get an outline of what they declare, to jump to.
- **Source**: browse libraries, source files and members, create source files and members, and edit and compile a member, with its errors listed below it. Library sets, kept in `library-sets.json`, list the libraries you name instead of the library list, which they never change.
- **Recent**: in Source and Files, a button lists the last 20 members, source files, IFS files and folders opened on that system. They are kept in `recent.json` in the settings folder.
- **SQL**: run the statement at the cursor, the selection or a whole script, with paging, total counts and cancel. Sort, resize, search and copy results, view one row as a record, and save as Excel, CSV, JSON or PDF. Fields, Statistics (times, indexes) and Log tabs, plus saved queries. Sorting, searching and saving cover the rows loaded; tick Show all to load up to 100,000.

  Browse schemas, tables and columns, fill in `:name` or `?` when a query runs, and edit cells of a simple one-table query.
- **Web console**: pages in your browser to run the system from: jobs, messages, printing, libraries, security and more, 64 of them with live lists, and IBM's commands with the system's own prompts and defaults. Each system gets its own address on this computer. For IBM i only.
- **Everywhere**: nine themes, which Preferences can set for one system, a coloured dot on each tab that is connected, tabs you can drag into any order and that take the name of the member or file open in them, an option to open tabs, files and members with a double click, and session sets that open a group of tabs together, from the sidebar or when Halyard starts. The window reopens where you left it, at the same size.
- **New versions**: at the start, and daily while open, Halyard asks GitHub for the list of releases and offers a newer one with a button. It downloads the installer for this computer, checks it against the SHA-256 GitHub gives, and leaves installing to you. Preferences, Updates turns this off. `--demo` and `--headless` never ask.

Uploads send files byte for byte. The system is told the text is UTF-8 (CCSID 1208) if it is, and Windows-1252 otherwise. Only empty folders can be deleted. SPOOL changes and message replies run CL commands (CHGSPLFA, SNDRPY) through the database server, so they need its port as well. Replies to messages leave the message on its queue. The list of messages covers QSYSOPR and queues named like the printers concerned.

Editing a file keeps its encoding and line endings. Editing a member keeps the dates and sequence numbers of lines you didn't change, unless new lines don't fit between the numbers, when all of them are numbered again. Before saving, Halyard checks that nobody else has changed the file or member since you opened it, and reads it back afterwards. A new version of a member is built in QTEMP, then copied over the old one with CPYF, which fails without changing anything if someone has the member open. Members in double-byte code pages, or with fields besides the usual three, can't be edited. New files are UTF-8, and nothing already there is replaced by one. New source files and members are made with CRTSRCPF and ADDPFM. Right-click one to change its text or type (CHGSRCPF, CHGPFM), rename it (RNMOBJ, RNMM), delete it (DLTF, RMVM) or download a member as UTF-8 text. Only source files without members can be deleted. Compiling runs the usual CRT command for the member's type in a job of its own, with OPTION(*EVENTF) and a library set, if one is picked, ahead of the job's library list (RMVLIBLE, ADDLIBLE), and reads the problems from EVFEVENT. It asks before replacing an object and never replaces a PF or LF.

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

File and source editor (the line shortcuts, from Tab on, work in the SQL editor too):

| Key | Action |
| --- | --- |
| Ctrl+S / Ctrl+W | Save / close |
| Ctrl+F, F3 / Shift+F3 | Find, next / previous match |
| Ctrl+H | Replace |
| Ctrl+G | Go to a line |
| Tab / Shift+Tab | Indent / unindent |
| Ctrl+/ | Comment or uncomment |
| Ctrl+D / Ctrl+Shift+K | Duplicate / delete the line |
| Alt+Up / Alt+Down | Move the line |
| Ctrl+Z / Ctrl+Y | Undo / redo |

SQL tab:

| Key | Action |
| --- | --- |
| F5, Ctrl+Enter | Run the selection or the statement at the cursor |
| Ctrl+F5 | Run every statement |
| Esc | Cancel |
| Ctrl+F, F3 / Shift+F3 | Find in the editor, next / previous match |
| Ctrl+C, Ctrl+A | Copy or select rows, when the results have focus |
| Left / Right / Home / End | Move between records in the record view |

### Macros
In a 5250 tab, choose Keys, Record macro. A macro checks that each screen is the one it was recorded on, by its title, and stops if it isn't. Hidden input, such as a password, is never recorded: the macro waits while you type it and press Enter. Esc or Reset stops a macro.

### REST API
Preferences, API lets other programs on this computer open terminals, read and capture their screens, and run macros. It is off until you turn it on, only listens on 127.0.0.1 (port 8652 unless changed), and needs the token shown there with every request. Whoever has the token can work in your open terminals, so keep it like a password.

| Request | What it does |
| --- | --- |
| `GET /v1/systems`, `GET /v1/macros` | List what's saved |
| `GET /v1/sessions` | List open terminals |
| `POST /v1/sessions` with `{"system": "NAME"}` | Open a terminal; answers once it shows a screen |
| `GET /v1/sessions/ID/screen` | The screen as text |
| `GET /v1/sessions/ID/screenshot` | The screen as a PNG picture |
| `POST /v1/sessions/ID/macro` | Run a macro; answers with the last screen |
| `DELETE /v1/sessions/ID` | Close a terminal |

A macro is either saved, `{"name": "Show orders"}`, or sent as steps: `{"steps": [{"screen": "Sign On"}, {"type": "USER"}, {"key": "tab"}, "hidden", {"key": "enter"}]}`. A `screen` step waits for that title. Each `"hidden"` step takes the next value from a list sent beside it, `"hidden": ["…"]`, and only types it where the screen hides it. Key names are those `GET /v1/macros` shows, such as `enter`, `f3`, `page-down` and `field-exit`.

    curl -H "Authorization: Bearer $TOKEN" -d '{"system": "PROD"}' http://127.0.0.1:8652/v1/sessions
    curl -H "Authorization: Bearer $TOKEN" -o orders.png http://127.0.0.1:8652/v1/sessions/1/screenshot

### AI tools
Preferences, AI tools lets an AI tool on this computer write and compile source through Halyard, using the sign-on you have open. It is an MCP server at `http://127.0.0.1:8652/mcp` (streamable HTTP, MCP 2026-07-28 and earlier), off until you turn it on, with a token of its own. For Claude Code, Preferences copies the command that adds it.

A system is closed to AI tools until its settings name libraries they may change or IFS folders they may use, and always if it is marked as production. They write and compile only in those libraries, and read and write files only in those folders. SQL that changes something, CL and shell commands, copying files to or from this computer, compile commands of their own and 5250 sessions are shown to you first. Shell commands run through QSH and need no SSH. AI tools can read whatever source and data your profile can, and a program or command you allow to run can do whatever your profile can, so use a limited user profile for them.

### Web console
Web console, under a system in the sidebar, opens its pages in your browser once you're signed on. Each system has a port from 8660 up, on 127.0.0.1 only. Halyard opens the browser with a code that works once, and nothing about the system is given out without it. Access ends when you sign off or close Halyard.

A command's prompts come from the system (QCDRCMDD) and its lists from IBM's SQL services, so older releases may lack some. Commands run through QCMDEXC in a job with no display: what they print is shown in the page, and ones that need a 5250 screen don't run there. Ones that delete or end something are asked about first. Actions you aren't authorized to are greyed out where Halyard can tell, and it says so when something belongs to another user. Users with limited capability (LMTCPB) can run only the commands that allow them.

Prompts for libraries, objects, users, members, jobs, devices and system values have a list to choose from (F4), filled from the system.

Change commands open with what's set now, and send only what you change. Halyard reads it with SQL, as IBM's own programs for this can't be called from outside the system. That covers 28 commands, such as CHGUSRPRF, CHGJOB, CHGJOBD, CHGPF and CHGSYSVAL. The others show \*SAME.

Not there yet: help for each field, and 5250 screens in the page.

### Without a window
`halyard --headless` serves the same API with no window or display. It uses the saved settings without changing them; `HALYARD_TOKEN` and `--port` replace the token and port. To play one macro and stop:

    halyard --headless --system PROD --macro "Show orders" --hidden --screenshot orders.png < password.txt

`--hidden` reads what the macro's hidden steps type, one value to a line. The exit code is 0 only if the macro finished.

## Ports
On this computer: the web console from 8660, the REST API and AI tools on theirs. On the system: terminal 992 (TLS) or 23. SSH 22 or the port in the system's settings. Host servers 9471 (SQL), 9473, 9474, 9476 (TLS) or 8471 (SQL), 8473, 8474, 8476.

## Security
Sign on once per system: SPOOL files, Files, Source and SQL share it until you sign off or close Halyard. So does SSH, if you let Halyard keep the password itself in memory, which SSH needs. A refused password is never retried. Terminals still ask, on the system's own sign-on screen, unless you choose Sign on to terminals from Halyard in the system's settings. The system decides whether to allow that (QRMTSIGN); one set to \*REJECT refuses the terminal, so leave it off there. A password typed on the system's own screen is never picked up. Passwords are held in memory only: once a system has said how it wants them scrambled, Halyard keeps just that scrambled form, and wipes it when the last tab using it is done. Someone who stole that form could still sign on with it. If a system later asks for a weaker password level, Halyard asks you before sending any form of your password. Macros hold the other text you typed while recording. Settings, with macros and the tokens for the API and AI tools, live in `~/.config/halyard/config.json` (`%APPDATA%\Halyard` on Windows), the window's place in `window.ron`, saved queries in `queries.json` and the last 500 statements per system in `sql-log.json` beside it. The log holds the full SQL text, including any values typed in it. On Linux these files are readable only by you; on Windows they rely on your user profile being private. Self-signed certificates are refused until you accept their fingerprint.

## Not implemented
Data transfer to IBM i tables, printer sessions, Visual Explain, double-byte languages, terminals in code pages outside Western Europe, enhanced 5250 windows, field resequencing, AFP preview, uploading or deleting whole folder trees.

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
tools/build-zip.sh
```

The first makes `dist/halyard_VERSION_amd64.deb`, which needs this computer's version of Linux or newer. The second makes `dist/halyard-setup-VERSION.exe` and needs the `nsis` package. It installs for the current user without an administrator, and `/S` installs it silently. The third makes `dist/halyard-VERSION-windows.zip`, a copy of Halyard for Windows to run from any folder without installing it. Removing Halyard on either system leaves settings, saved queries and the SQL log in place. The version comes from `Cargo.toml`.

## Releases

GitHub builds the installers for all three systems and the Windows zip, and checks that each one starts: see `.github/workflows/build.yml`. To release, set the version in `Cargo.toml`, push it, then push a matching tag such as `v0.1.18`. When everything passes, the installers are in a draft on the Releases page, ready for notes and publishing. Pushing a branch whose name starts with `build` does the same without a release.

Halyard's own update check finds a release once it's published, pre-releases included. It goes by the tag and the names of the installers and the zip, so keep them in the form they have now. On Windows it offers the zip to a copy without the installer's `uninstall.exe` beside it. `cargo test --lib asks_github -- --ignored` tries the check for real.

## License
MIT, see `LICENSE`. The Fira fonts are under the SIL Open Font License, see `assets/README.md`.
