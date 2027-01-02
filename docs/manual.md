# Halyard

A client for IBM i: 5250 terminals, SPOOL files, IFS files, source members and SQL in one window. Not affiliated with IBM.

## Getting started

### Add a system
Choose **Add system** in the sidebar and enter its host name or IP address. Leave **Encrypt with TLS** on unless your system doesn't offer it. If you already use IBM i Access Client Solutions, **Import existing sessions** on the first screen brings those in.

Click a system in the sidebar to see what you can open: **5250**, **SPOOL files**, **Files**, **Source** and **SQL**. Each one opens in its own tab. The toolbar buttons show their names when you point at them.

### Sign on
You sign on once per system. SSH, SPOOL files, Files, Source and SQL share it until you choose Sign off or close Halyard. A refused password is never tried again by itself.

Terminals show the system's own sign-on screen. To skip it, open the system's **Settings** and turn on **Sign on to terminals from Halyard**. The system decides whether to allow that, through its QRMTSIGN value. If it is set to \*REJECT the terminal is refused, so leave the option off there.

### Certificates
Many systems use a certificate they made themselves. The first time you connect, Halyard shows its fingerprint. Compare it with your administrator's before you trust it. Halyard then remembers it, and tells you if it ever changes.

### Tabs
Click a tool under a system to open it. If it's open already, Halyard asks whether to go to that tab, the one furthest right if there are several, or to open another. It doesn't ask with **Double-click to open** turned on in Preferences, and always opens another. Tabs opened by an AI tool or as someone else don't count.

The dot on a tab is coloured while it is connected or signed on, and grey when it isn't. Drag a tab by its name to move it. While a member or file is open in the editor, its tab is named after it; point at the name to see where it is. The **Manual** button at the top right opens this manual.

### When a connection is lost
A system closes its connections when it restarts, and may close those that sit idle. SPOOL files, Files, Source and SQL then connect again by themselves the next time you do something, usually without your noticing.

If the connection goes in the middle of something, Halyard tries once more if that only reads. It never repeats a change by itself, as that could do it twice. It says to check whether it worked instead. If the system can't be reached yet, choose **Reconnect** once it's back. What you were editing stays, and **Save** connects again too.

In SQL, a new connection doesn't have the SET options and QTEMP tables of the old one, and changes waiting for a commit are undone. When there were any, or may have been, Halyard says so and doesn't run your statement until you run it again. A script stops there.

5250 and SSH tabs show a **Reconnect** button, as their sessions end with the connection.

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
| Page Up / Page Down, or the mouse wheel | Roll Down / Roll Up |

The **Keys** button at the top right lists the less common ones.

With the pointer over the screen, each notch of the mouse wheel is one page. A page key also sends what you've typed, so unless the screen shows a list marker such as `More...`, the wheel does nothing once you've typed something: use the keys there. If the system says a screen has no more pages, Halyard shows that at the bottom and resets the keyboard for you.

### Macros
To record one, choose **Keys, Record macro**, do the work, then choose **Stop recording** and give it a name. Play it from the same menu. **Preferences, Macros** renames and deletes them.

A macro checks that each screen is the one it was recorded on, by its title, and stops if it isn't. Hidden input, such as a password, is never recorded: the macro waits while you type it and press Enter. Esc or Reset stops a macro.

### Characters
If characters such as @, # or [ come out as others, or programs don't recognise them when you type them, the terminal's characters don't match the system's. Open the system's **Settings** and choose **Terminal characters**. PUB400, for example, is German. It takes effect the next time a terminal connects.

To find out what a system uses, look at its system value QCHRID with DSPSYSVAL: the second number is the code page, such as 273 for German. Halyard has the Western European ones, without the euro sign.

### Colours, cursor and text size
Each system has its own. Open its **Settings** in the sidebar and choose **Terminal colours**. The colour of its tab dot is there too.

**Custom** begins with the colours of the theme the system uses, or of the set you had chosen, so you can change just one or two. **Start again from the theme** puts the theme's colours back.

## SSH
**SSH** under a system opens a shell there in a tab, for PASE commands, Git, Node.js and the like. The system must have its SSH server running (STRTCPSVR \*SSHD), and your user must be allowed to use it.

The port is 22 unless you give another **SSH port** in the system's **Settings**. PUB400 uses 2222, which Halyard knows.

### Signing on
SSH needs your password itself, and Halyard normally keeps only a scrambled form of it. So the first SSH tab asks for it, even if you've signed on already. Leave **Keep my password in memory for SSH** ticked and later SSH tabs open without asking, with the same sign-on as everything else. The password is never saved, and is wiped when you sign off or close Halyard. You can turn this off in the system's **Settings**. Halyard can't use SSH key files.

The first time, Halyard shows the server's key and asks whether to trust it. After that it stops, before sending your password, if the key is ever different. That can mean something is posing as your system, or only that SSH was set up again there, so ask before you trust the new key.

### Using it
Keys work as in other terminals, and full-screen programs such as `vi` and Midnight Commander do too.

To start in a particular folder, choose **Open SSH here** in Files.

| To | Do this |
| --- | --- |
| Stop a program | Ctrl+C with nothing selected |
| Copy | Select with the mouse, then Ctrl+C |
| Paste | Ctrl+V |
| Look back | The mouse wheel, or Shift+Page Up and Shift+Page Down, up to 5,000 lines |

It uses the system's terminal colours and cursor, and its text size if you set one. Closing the tab ends the shell and what runs in it. Signing off leaves open shells open. AI tools can't see or use your SSH tabs.

If accented characters look wrong, the shell isn't using UTF-8. Put `export LANG=EN_US.UTF-8` in the `.profile` file in your home folder.

### Reaching a program on the system
If a program on the system has a web page or other service, such as a Node.js server on port 3000, SSH can bring its port to this computer. This also works when the network only lets SSH through.

1. In a connected SSH tab, click **Ports** at the top right.
2. Type the port the program uses on the system. **Port on this computer** can stay empty to use the same number, or 8000 more for ports below 1024. Then click **Add**.
3. Click **Open in browser**, or **Copy address** to use it in another program.

The list is kept with the system, so its ports open whenever an SSH tab for it connects. They work until that tab closes or the shell ends. If two tabs are open, one has the ports and the other takes over when it's gone. A port in red has a problem, and the list says what it is.

Only programs on this computer can connect, but that includes those of anyone else signed on to it. What passes through is encrypted between here and the system. The program must still be running there, and the system's SSH server must allow port forwarding.

## SPOOL files

![SPOOL files](spool.png)

Lists your SPOOL files, or another user's. Click one to read it. From there you can save it as text or PDF, print it, or hold, release and delete it. You can also change its output queue, copies, form type or order.

**Find in this file** (Ctrl+F) looks through every page of the file that's open, in capitals or not. Enter or F3 goes to the next match, Shift+F3 to the one before. The words stay when you open another file, so you can check several in turn.

To look for text inside all the files listed, type it in the search box above the list and choose **Search inside the files for** it from the suggestions. Only files that have it stay in the list, and each one opens at its first match. It becomes a tag in the box, so you can combine it with other filters. Remove the tag to see every file again. Where the system has the SQL service SYSTOOLS.SPOOLED_FILE_DATA (IBM i 7.3 TR6 or newer), it does the searching, which is quicker. Otherwise Halyard fetches each file and searches it here.

This can be slow, as the system has to send every file whole. Filter the list first, by job or queue for instance, to search fewer. Halyard asks before searching more than 100. You can read what's been found while it goes on, and **Stop searching** keeps what there is. If the list then shows files that weren't searched, a button offers to search those too. Files that aren't \*SCS text are skipped, and only the first 32 MB of a very large file is searched. Halyard says so when either happens.

The **Messages** button shows printer messages waiting for an answer, from QSYSOPR and from queues named like the printers concerned. A message you answer stays on its queue.

Changes and replies run CL commands (CHGSPLFA, SNDRPY) through the database server, so its port must be open too.

## Files

![Files](files.png)

Browses the IFS. Click a folder to open it or a file to preview it, as UTF-8 or EBCDIC. Right-click for everything else: edit, download, rename, delete and copy the path. Downloads go to your Downloads folder.

**Open SSH here**, the button with a prompt in a window, opens a new SSH tab that starts in the folder on show. Right-click a folder to start in that one instead. See SSH, above.

The **Recent** button, a clock, lists the last 20 files you previewed or edited and the last 20 folders. Choosing a file shows it in its folder.

To upload, use the upload button or drop files on the window. They are sent byte for byte. Halyard asks before replacing a file. Only empty folders can be deleted.

New files are UTF-8. Files up to 2 MB can be edited, and keep their encoding and line endings. See The editor, below.

## Source

![A member in the editor](source.png)

Starts with your library list. Type a library, or LIBRARY/FILE, in the box to go straight there. Click a source file to see its members, and a member to edit it.

The list at the top left chooses which libraries you start with: your library list, or a library set of your own, such as the libraries of one project. **New set…** makes one. So does right-clicking a library and choosing **Add to set**. **Edit this set…** renames, changes or deletes the set you're using. Each system has its own sets, and Source opens with the one you used last there. A compile can use a set too. Your library list on the system never changes.

The **Recent** button, a clock, lists the last 20 members and the last 20 source files you opened on this system. Choosing a member opens it in the editor.

The buttons at the top make a new source file or member. Right-click one that's already there to:

- change its text, and a member's type
- rename it
- delete it, though a source file only once it has no members
- download a member as a text file

A deleted member can't be brought back.

### Compiling
**Compile** (Ctrl+E) in the editor, or on a member's right-click menu, makes a program or file from the member. Halyard picks the command from the member's type:

| Type | Command |
| --- | --- |
| RPGLE, SQLRPGLE | CRTBNDRPG, CRTSQLRPGI |
| CLLE, CLP | CRTBNDCL |
| CBLLE, SQLCBLLE | CRTBNDCBL, CRTSQLCBLI |
| C | CRTBNDC |
| DSPF, PRTF, PF, LF | CRTDSPF, CRTPRTF, CRTPF, CRTLF |
| CMD, PNLGRP | CRTCMD, CRTPNLGRP |

You can choose the library it goes into and change the command before it runs, such as to CRTRPGMOD for a module. Only commands that compile are accepted.

What the compiler said is listed below the text. Click an error or warning to go to its line. Notes are hidden until you tick the box above the list. After you add or remove lines, the numbers are those of the last compile.

If there's already an object with that name, Halyard asks before replacing it: once while the member is open, or every time on a system marked as production. It never replaces a PF or LF, which would mean deleting it and its data.

**Library list** chooses where the compile looks for files and copied members: your own library list, or one of your library sets. A set is searched first, in the order its libraries are written, and then your own list. If the set lacks the object's library or the member's, they go in front. The dialog shows the order before you compile. You can make or edit a set from there too, and each system remembers your choice.

An SQLRPGLE compile can leave a source file named EVFTEMPF01 or EVFTEMPF02 in the object's library, beside EVFEVENT, which holds the compiler's messages. The system makes them, and other development tools may use them, so Halyard leaves them alone.

Each compile runs in a job of its own, so the list applies only to that compile. If a library in it can't be used, nothing is compiled.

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
| Ctrl+E | Compile, for a member |
| Ctrl+H | Replace |
| Ctrl+G | Go to a line |
| Tab / Shift+Tab | Indent / unindent |
| Ctrl+/ | Comment or uncomment |
| Ctrl+D / Ctrl+Shift+K | Duplicate / delete the line |
| Alt+Up / Alt+Down | Move the line |
| Ctrl+Z / Ctrl+Y | Undo / redo |

Those from Tab down work in the SQL editor too.

### The outline
The outline is beside RPG and DDS source. For RPG it lists the files, constants, data structures, variables, prototypes, procedures and subroutines the source declares. Click one to go to its line. What belongs to a procedure has the procedure's name after it, and the one the cursor is in or just past is marked. It follows the text as you type, and reads free source, source in columns, a mix of both, and RPG III. It doesn't look inside /COPY members. For DDS it lists the record formats, their fields and any keys.

Click a heading to fold it away, drag the edge to make the outline wider, or use the Outline button to hide it.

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

## Web console

The web console runs the system from your browser: jobs, messages, printing, libraries, users, backups, the network and more. It's new and will grow.

It works with IBM i only. On other systems that Halyard can sign on to, it isn't offered.

### Opening it

Click **Web console** under a system in the sidebar. If you aren't signed on yet, sign on in the tab that opens, and the console follows by itself.

Always open it from Halyard. An address you saved or typed doesn't let a new browser in. When you sign off or close Halyard, its pages stop working.

### Finding your way

Areas are on the left, and each has pages. Some pages show a live list, and every page has a **Commands** tab with the commands for that subject. **Pin** keeps a page at the top of the sidebar.

Type a command at the top, such as `WRKACTJOB`, or words for what you want to do, such as "delete library". Press Enter to open what you chose.

In a list, click a row to see its details and what you can do with it. Tick several rows to run one command for all of them. Lists show what was there when you opened them: **Refresh** asks again. A few need to know something first, such as a library.

### Running a command

Every command opens with the system's own prompts and defaults. F10 shows the additional parameters and F11 the keywords. The command itself is shown below as you fill it in, so you can copy it.

Prompts with an arrow have a list to choose from: libraries, programs, files, subsystems, queues, users, members, jobs and more. Press F4 or click the arrow to open it, or start typing and matches show. Choose one with the arrow keys and Enter, or click it. An object you choose also fills in its library. With \*LIBL, programs and files are listed from your own libraries until you type something to look for. You can always type a name that isn't in the list.

Many change commands open with what's set now, such as a user profile's status or a job's output queue. Change what you want, and only that is sent. Under each one you change, the page says what it's set to now. Where a prompt shows \*SAME, Halyard can't read the present value, and leaving it there changes nothing.

- **Run** runs it now. Its messages and anything it prints show in the page.
- **Submit as a job** runs it in batch.
- **Stop** asks the system to end a command that's still running.

What a display command prints is deleted from the system after you've seen it, unless you choose OUTPUT(\*PRINT).

Commands that need a 5250 screen don't run here. Copy them and use a terminal.

### Before it does harm

Halyard asks first when a command deletes or ends something. If the object belongs to someone else, it says whose it is.

An action you aren't authorized to is greyed out. Halyard can't always tell beforehand, for example when your authority comes from a group. Then the system decides when the command runs.

If your user profile has limited capability, only the commands that allow it will run.

### What it doesn't do yet

There's no help for each field: **IBM manual** opens IBM's page for the command. Some change commands show \*SAME rather than the present value. Lists that need a newer release than yours show the system's error.

## Preferences and session sets
**Preferences, Appearance** has nine themes, for every system or just one. If you open things by accident, turn on **Double-click to open** there. It covers tabs and session sets in the sidebar, SPOOL files, folders, files, libraries, source files and members. One click then only marks the row. Buttons and menus still take one click.

A session set remembers a group of tabs and their order. Open the tabs you want, then choose **New set** in the sidebar. A set can open when Halyard starts.

## New versions
When Halyard starts, and once a day while it's open, it asks GitHub whether there is a newer version. If there is, a button at the top right says so. Choose it, then **Download**, and the right file for your computer is saved in your Downloads folder. Halyard checks that the file is complete, then tells you how to install it. It never installs anything itself.

### Windows without installing
Each version also comes as a zip for Windows, `halyard-VERSION-windows.zip` on the Releases page, for computers that won't run the installer. Unzip it into a folder of your own and open `halyard.exe`. If Windows says it protected your PC, choose **More info**, then **Run anyway**.

A copy from the zip is offered the new zip when there is a newer version: close Halyard, then replace the old `halyard.exe` with the new one. To remove it, delete the folder. Settings are kept in the same place as an installed copy's, so they stay when you update, and a computer with both shares them.

### Checking for new versions
**Preferences, Updates** has **Check now**, and turns the daily check off. The check sends nothing about you or your systems. It needs a direct connection to `api.github.com` and `github.com`: it doesn't use a proxy server, and says nothing if it can't get through, unless you chose **Check now**.

Versions before 0.1.6 don't have this, so install a newer one over them by hand.

## What it doesn't do
Data transfer to IBM i tables, printer sessions, Visual Explain, double-byte languages, terminals in code pages outside Western Europe, enhanced 5250 windows, field resequencing, AFP preview, and uploading or deleting whole folder trees.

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

## AI tools
An AI tool on this computer, such as Claude Code, can write and compile programs through Halyard. It uses MCP, the usual way for such tools to reach other programs. It works with the sign-on you have open, and never sees your password.

### Setting it up
1. In the system's **Settings**, name the **Libraries AI tools may change**, the **IFS folders AI tools may use**, or both. Put commas between folders. With neither, AI tools can't use the system at all.
2. In **Preferences, AI tools**, turn on **Let AI tools use Halyard**.
3. Press **Copy command for Claude Code** and run it once in a terminal. Other tools need the address and token shown there.
4. Sign on to the system, by opening **Source** for example, and leave Halyard open while the tool works.

Then ask for what you want: "Using Halyard, write an RPG program in MYLIB that lists the open orders, and compile it."

### What it can do
| | |
| --- | --- |
| Without asking | List and read source, run queries that only read, write and compile source in the libraries you named, and read and write files in the folders you named |
| Only if you allow it | Change data with SQL, run CL and shell commands and programs, copy files to or from this computer, use a compile command of its own, and open a 5250 session |
| Never | Use a production system, see your own 5250 sessions, or type on a screen that asks for a password |

When it needs you to allow something, Halyard shows exactly what it wants to run. You can allow it once, or allow everything of that kind on that system until Halyard closes. A 5250 session it opens has **(AI)** on its tab, so you can watch. **Preferences, AI tools** lists its recent requests.

### Files and shell commands
In the folders you named, an AI tool can list, read and write files. A link in them isn't followed, since it could lead anywhere, and libraries can't be reached this way.

It can also copy files there from this computer, such as a web application it has written. Halyard lists them first, so check that nothing private is among them, such as an .env file. It leaves out .git, node_modules and links.

Shell commands run in bash if the system has it, using the sign-on you have open. They need Qshell and PASE on the system, but not SSH. The folders you named don't limit them: like a CL command, a shell command can do anything your profile can. Once started, one can't be stopped from Halyard.

### Copying to this computer
An AI tool can copy source and IFS files to a folder on this computer, for git or as a backup. It can take a member, a source file or all of a library's source, as text files such as QRPGLESRC/ORDERS.rpgle, or in lower case. IFS files come only from the folders you named, byte for byte, without hidden files, node_modules and links.

Halyard shows you the list, the folder and which files would be replaced before it copies anything. You can allow all copying from that system to that folder, and the folders in it, until Halyard closes. It then replaces files there without asking, so a folder kept in git suits it best.

Nothing on this computer is deleted, and files that haven't changed are left as they are. Hidden folders such as .ssh, and the folders where Windows and Mac programs keep their settings, can't be used.

### Staying safe
Reading isn't limited to the libraries you named: it can read any source or table your user profile can, and what it reads goes to the AI service you use. Once you allow a program or a 5250 session, that can do anything your profile can. So the real protection is a separate user profile with authority only to what it needs: add the system to Halyard a second time under another name, sign on there with that profile, and name libraries and folders only on that one.

The token is like a password. AI tools have their own, which doesn't work for the REST API. A tool that can read the files on this computer could find the REST API's token in Halyard's settings, so leave the REST API off if you don't use it. Also check that the system's owner allows AI tools.

## Without a window
For scheduled jobs and servers with no screen. This serves the same API without a window:

```
halyard --headless
```

It uses the saved settings without changing them. AI tools can't use it, as nobody is there to ask. `HALYARD_TOKEN` and `--port` replace the token and port. This plays one macro, saves a picture of the last screen and stops:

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
| SSH | 22, or the system's own | |

## Security and your settings
Passwords are held in memory only, in scrambled form, and wiped when the last tab using them is done. For SSH the password itself is held too, if you choose so, until you sign off or close Halyard. The keys of SSH servers you trust are saved with the settings. A password typed on the system's own screen is never picked up. If a system later asks for a weaker password level, Halyard asks you before sending anything.

Settings are kept in `~/.config/halyard`, or `%APPDATA%\Halyard` on Windows. The macros there hold the other text you typed while recording. The last 500 SQL statements for each system are there too, with any values typed in them. So are the names in the Recent lists, until you choose **Clear** there, and your library sets.

## On a Mac
In the editors and SQL, use Cmd where this manual says Ctrl, and Shift+Cmd+Enter to run every statement. Terminal keys keep Ctrl.

The first time, macOS blocks Halyard because it isn't signed by an Apple developer account. Open it once, then choose **Open Anyway** in System Settings, Privacy & Security.
