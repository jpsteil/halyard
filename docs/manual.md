# Halyard

A client for IBM i: 5250 terminals, SPOOL files, IFS files, source members and SQL in one window. Not affiliated with IBM.

## Getting started

### Add a system
Choose **Add system** in the sidebar and enter its host name or IP address. Leave **Encrypt with TLS** on unless your system doesn't offer it. If you already use IBM i Access Client Solutions, **Import existing sessions** on the first screen brings those in.

Click a system in the sidebar to see what you can open: **5250**, **SPOOL files**, **Files**, **Source** and **SQL**. Each one opens in its own tab. The toolbar buttons show their names when you point at them.

### Sign on
You sign on once per system. SPOOL files, Files, Source and SQL share it until you choose Sign off or close Halyard. A refused password is never tried again by itself.

Terminals show the system's own sign-on screen. To skip it, open the system's **Settings** and turn on **Sign on to terminals from Halyard**. The system decides whether to allow that, through its QRMTSIGN value. If it is set to \*REJECT the terminal is refused, so leave the option off there.

### Certificates
Many systems use a certificate they made themselves. The first time you connect, Halyard shows its fingerprint. Compare it with your administrator's before you trust it. Halyard then remembers it, and tells you if it ever changes.

### Tabs
The dot on a tab is coloured while it is connected or signed on, and grey when it isn't. Drag a tab by its name to move it. While a member or file is open in the editor, its tab is named after it; point at the name to see where it is. The **Manual** button at the top right opens this manual.

## 5250 terminal

![A terminal](terminal.png)

Type as you would on any 5250. The function keys the screen offers are also buttons along the bottom. Drag over the screen to select a block of text, then copy it.

The bar at the bottom shows whether the system is ready, the device name, the screen size and the cursor's place.

### Closing a session
Closing a 5250 tab, or Halyard itself, asks first if you look signed on. The system doesn't tell Halyard whether you are, so it goes by the screen: one with a password field, as a sign-on screen has, closes at once. **Preferences, Appearance** turns the question off.

### Keys
These are the usual ones. **Preferences, Terminal keys** changes them, and can tell the left Ctrl key from the right.

| Key | Action |
| --- | --- |
| Ctrl (tap), Ctrl+R | Reset |
| Esc / Shift+Esc | Attention / System Request |
| Ctrl+Enter / Ctrl+- | Field Exit / Field Minus |
| Shift+F1 to F12 | F13 to F24 |
| Ctrl+Delete / Ctrl+D | Erase to end of field / Dup |
| Page Up / Page Down | Roll Down / Roll Up |

The **Keys** button at the top right lists the less common ones.

### Macros
To record one, choose **Keys, Record macro**, do the work, then choose **Stop recording** and give it a name. Play it from the same menu. **Preferences, Macros** renames and deletes them.

A macro checks that each screen is the one it was recorded on, by its title, and stops if it isn't. Hidden input, such as a password, is never recorded: the macro waits while you type it and press Enter. Esc or Reset stops a macro.

### Colours, cursor and text size
Each system has its own. Open its **Settings** in the sidebar and choose **Terminal colours**. The colour of its tab dot is there too.

**Custom** begins with the colours of the theme the system uses, or of the set you had chosen, so you can change just one or two. **Start again from the theme** puts the theme's colours back.

## SPOOL files

![SPOOL files](spool.png)

Lists your SPOOL files, or another user's. Click one to read it. From there you can save it as text or PDF, print it, or hold, release and delete it. You can also change its output queue, copies, form type or order.

**Find in this file** (Ctrl+F) looks through every page of the file that's open, in capitals or not. Enter or F3 goes to the next match, Shift+F3 to the one before. The words stay when you open another file, so you can check several in turn.

The **Messages** button shows printer messages waiting for an answer, from QSYSOPR and from queues named like the printers concerned. A message you answer stays on its queue.

Changes and replies run CL commands (CHGSPLFA, SNDRPY) through the database server, so its port must be open too.

## Files

![Files](files.png)

Browses the IFS. Click a folder to open it or a file to preview it, as UTF-8 or EBCDIC. Right-click for everything else: edit, download, rename, delete and copy the path. Downloads go to your Downloads folder.

The **Recent** button, a clock, lists the last 20 files you previewed or edited and the last 20 folders. Choosing a file shows it in its folder.

To upload, use the upload button or drop files on the window. They are sent byte for byte. Halyard asks before replacing a file. Only empty folders can be deleted.

New files are UTF-8. Files up to 2 MB can be edited, and keep their encoding and line endings. See The editor, below.

## Source

![A member in the editor](source.png)

Starts with your library list. Type a library, or LIBRARY/FILE, in the box to go straight there. Click a source file to see its members, and a member to edit it.

The list at the top left chooses which libraries you start with: your library list, or a library set of your own, such as the libraries of one project. **New set…** makes one. So does right-clicking a library and choosing **Add to set**. **Edit this set…** renames, changes or deletes the set you're using. Each system has its own sets, and Source opens with the one you used last there. They only decide what's listed: your library list on the system never changes.

The **Recent** button, a clock, lists the last 20 members and the last 20 source files you opened on this system. Choosing a member opens it in the editor.

The buttons at the top make a new source file or member. Right-click one that's already there to:

- change its text, and a member's type
- rename it
- delete it, though a source file only once it has no members
- download a member as a text file

A deleted member can't be brought back. Halyard doesn't compile members.

### How members are saved
Lines you didn't change keep their dates and sequence numbers. If new lines don't fit between the numbers, all of them are numbered again.

Halyard first checks that nobody else has changed the member since you opened it. It builds the new version in QTEMP, then copies it over the old one. If someone has the member open, that fails and nothing changes.

Members in double-byte code pages, or with fields besides the usual three, can't be edited.

## The editor
Files and members open in the same editor. It colours common languages by file type or member type, RPG, CL, DDS, COBOL and SQL among them. The keyboard button lists its shortcuts.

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

Those from Tab down work in the SQL editor too.

## SQL

![SQL](sql.png)

Separate statements with semicolons. **Run** runs the one at the cursor, or the selection. **Run all** runs everything in order. **Schemas** browses schemas, tables and columns. A name such as :customer, or a ?, is asked for when the query runs.

| Key | Action |
| --- | --- |
| F5, Ctrl+Enter | Run the selection or the statement at the cursor |
| Ctrl+F5 | Run every statement |
| Esc | Cancel |
| Ctrl+F, F3 / Shift+F3 | Find in the editor, next / previous match |
| Ctrl+C, Ctrl+A | Copy or select rows, when the results have focus |
| Left / Right / Home / End | Move between records in the record view |

### Results
Sort, resize, search and copy the rows, view one as a record, or save them as Excel, CSV, JSON or PDF. This covers the rows loaded so far. Tick **Show all** to load up to 100,000.

In CSV files and copied rows, text that a spreadsheet would run as a formula, such as `=A1`, gets an apostrophe in front.

### Editing a cell
Right-click a cell in a simple query of one table. Halyard finds the row by the values it was read with, and refuses if it has changed since or has an identical twin.

### Auto-commit
While it is on, each statement takes effect at once and can't be undone. Turn it off to have changes wait until you choose **Commit** or **Roll back**. Waiting changes keep their rows locked, need a journaled table, and are undone if the connection ends. Halyard asks before you close a tab or quit with changes waiting.

### When Halyard asks first
Before a DROP or TRUNCATE, an UPDATE or DELETE without WHERE, and before QCMDEXC runs a command that deletes or ends something. What a procedure or trigger does isn't checked.

Mark a system as **Production system** in its Settings to have it ask before every UPDATE, DELETE, MERGE and ALTER too. SQL tabs there start with Auto-commit off.

## Preferences and session sets
**Preferences, Appearance** has nine themes, for every system or just one. If you open things by accident, turn on **Double-click to open** there. It covers tabs and session sets in the sidebar, SPOOL files, folders, files, libraries, source files and members. One click then only marks the row. Buttons and menus still take one click.

A session set remembers a group of tabs and their order. Open the tabs you want, then choose **New set** in the sidebar. A set can open when Halyard starts.

## New versions
When Halyard starts, and once a day while it's open, it asks GitHub whether there is a newer version. If there is, a button at the top right says so. Choose it, then **Download**, and the right installer for your computer is saved in your Downloads folder. Halyard checks that the file is complete, then tells you how to install it. It never installs anything itself.

**Preferences, Updates** has **Check now**, and turns the daily check off. The check sends nothing about you or your systems. It needs a direct connection to `api.github.com` and `github.com`: it doesn't use a proxy server, and says nothing if it can't get through, unless you chose **Check now**.

Versions before 0.1.6 don't have this, so install a newer one over them by hand.

## What it doesn't do
Data transfer to IBM i tables, printer sessions, Visual Explain, double-byte languages, code pages other than 037, enhanced 5250 windows, field resequencing, AFP preview, and uploading or deleting whole folder trees.

## Other programs: the REST API
The API lets other programs on this computer open terminals, read and capture their screens, and run macros. Turn it on in **Preferences, API**. It only answers this computer, on port 8652 unless you change it, and every request needs the token shown there. Whoever has the token can work in your open terminals, so keep it like a password.

| Request | What it does |
| --- | --- |
| `GET /v1/systems` | List the systems saved |
| `GET /v1/macros` | List the macros saved |
| `GET /v1/sessions` | List open terminals |
| `POST /v1/sessions` | Open a terminal, given `{"system": "NAME"}` |
| `GET /v1/sessions/ID/screen` | The screen as text |
| `GET /v1/sessions/ID/screenshot` | The screen as a PNG picture |
| `POST /v1/sessions/ID/macro` | Run a macro; answers with the last screen |
| `DELETE /v1/sessions/ID` | Close a terminal |

Open a terminal, then save a picture of it:

```
curl -H "Authorization: Bearer $TOKEN" \
     -d '{"system": "PROD"}' http://127.0.0.1:8652/v1/sessions
curl -H "Authorization: Bearer $TOKEN" \
     -o orders.png http://127.0.0.1:8652/v1/sessions/1/screenshot
```

A macro is either a saved one, `{"name": "Show orders"}`, or sent as steps:

```
{"steps": [{"screen": "Sign On"}, {"type": "USER"}, {"key": "tab"},
           "hidden", {"key": "enter"}], "hidden": ["…"]}
```

A screen step waits for that title. Each hidden step takes the next value from the hidden list, and only types it where the screen hides it. The key names are those `GET /v1/macros` shows, such as `enter`, `f3`, `page-down` and `field-exit`.

## Without a window
For scheduled jobs and servers with no screen. This serves the same API without a window:

```
halyard --headless
```

It uses the saved settings without changing them. `HALYARD_TOKEN` and `--port` replace the token and port. This plays one macro, saves a picture of the last screen and stops:

```
halyard --headless --system PROD --macro "Show orders" \
        --hidden --screenshot orders.png < password.txt
```

`--hidden` reads what the macro's hidden steps type, one value to a line. The exit code is 0 only if the macro finished.

## Ports
Your network must let these through to the system.

| Used for | With TLS | Without |
| --- | --- | --- |
| Terminal | 992 | 23 |
| SQL and Source | 9471 | 8471 |
| Files | 9473 | 8473 |
| SPOOL files | 9474 | 8474 |
| Sign-on | 9476 | 8476 |

## Security and your settings
Passwords are held in memory only, in scrambled form, and wiped when the last tab using them is done. A password typed on the system's own screen is never picked up. If a system later asks for a weaker password level, Halyard asks you before sending anything.

Settings are kept in `~/.config/halyard`, or `%APPDATA%\Halyard` on Windows. The macros there hold the other text you typed while recording. The last 500 SQL statements for each system are there too, with any values typed in them. So are the names in the Recent lists, until you choose **Clear** there, and your library sets.

## On a Mac
In the editors and SQL, use Cmd where this manual says Ctrl, and Shift+Cmd+Enter to run every statement. Terminal keys keep Ctrl.

The first time, macOS blocks Halyard because it isn't signed by an Apple developer account. Open it once, then choose **Open Anyway** in System Settings, Privacy & Security.
