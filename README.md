<img src="assets/icon.svg" width="64" height="64" alt="">

# Whorl

A journal and notebook that shows which thought led to which. For macOS, Windows and Linux, built with [Rune](https://github.com/anomalyco/rune).

![A day in Whorl, with one thought open](assets/screenshot.png)

It starts as a plain page: one centred column, and Markdown that formats as you type. You can write a whole essay and never branch. Press Tab and the paragraph gets a box, and the writing moves over to make room for a thought beside it, two thirds to one. Branch again and it's a half and two quarters, and after that the page slides along.

A thought's line runs right, to whatever it led to, so three thoughts from one point are three blocks on the same line. Long thoughts fold, but only when there isn't room for them. Click one and it opens, with the chain it came from and what it led to lit up.

There's a page for every day, and notes for anything that isn't about a day. Notes link to one another with `[[wikilinks]]`, pictures sit in the writing, and a map shows where it all leads. The sidebar has both.

Download it from [ryanlatimer.dev/whorl](https://ryanlatimer.dev/whorl). The downloads aren't signed, so the first time you open one your system will ask.

Whorl updates itself. It looks for a new version when it opens and every few hours, and the next launch is the new one. Settings (Ctrl+,) can look right away, or turn that off.

## Build it

```sh
cargo run --release
linux/install.sh      # install it for your user
```

On Android there's a native app in [android/](android/), built for a Pixel 9
Pro first: the same vault and look, with thoughts nested under a rail instead
of beside the writing. `./gradlew :app:assembleDebug` there makes the APK.

It opens on home, with nothing open: the day, things to do and the notes last written in, centred where the page would be. The house button at the top of the sidebar — or Ctrl+K, then Home — comes back here any time, and so does deleting the note you have open. Click Today or a note to start writing. Everything saves itself as plain text in `~/Documents/Journal`, or `~/Journal` if you don't have a Documents folder. Notes go in `Notes` inside it, and deleted ones in `Deleted`. A day runs until 4am, so a late night still counts.

### Vaults and folders

That folder is a vault. Click its name at the bottom of the sidebar to open another or make a new one, say for work, each with its own days and notes. Notes can go in folders, which are ordinary folders inside `Notes`. Drag a note on to one, or right-click it. Rename lives in that menu too, and double-clicking a note in the sidebar renames it. The button beside Notes sorts them by name, or with the last one edited first.

### Pins, export and print

Right-click a day or a note and choose Pin, and it goes to a Pinned section at the top of the sidebar, in the order you pinned it. Pins belong to the vault they were made in.

Right-click the writing, or use Ctrl+K, to export the page as a PDF or as an HTML file, or to print it. Geist is embedded in both, so the page reads as it does in the app, and the text in the PDF can be selected and copied. Each thought sits under the one it came from.

## Keys

| Key | Does |
| --- | --- |
| Enter | New line |
| Tab | A thought this led to |
| Ctrl+Enter | Another thought below this one, or the next paragraph |
| Ctrl+Enter on an empty thought | Step back out |
| - or 1. and a space | A list. Tab at the start of an item nests it |
| [ ] and a space | A box to tick, in a list or a thought. Click it to tick it |
| Enter in a table | Another row. On an empty row, out of the table |
| Tab in a table | The next cell. Shift+Tab goes back |
| Arrow keys | Move through the page |
| Alt+arrow | Go from thought to thought |
| Shift+Tab | Back to what this came from |
| Alt+Shift+arrow | Move a block, with everything it led to |
| Ctrl+Shift+Backspace | Delete a block, with everything it led to |
| Ctrl+Z | Undo anything |
| Ctrl+B, Ctrl+I, Ctrl+U | Bold, italic, underline |
| Ctrl+Shift+H | Highlight |
| Ctrl+N | New note |
| Ctrl+K | Search, go to a day, or run a command |
| Home button, or Ctrl+K then Home | Nothing open: actions, recent notes and shortcuts |
| Ctrl+, | Settings: theme, text size, spell check, the vault and updates |
| Map button, or Ctrl+K then Map | A picture of where thoughts lead, for this page or the whole vault. Esc goes back |
| Ctrl+F | Find in this page |
| Ctrl+H | Find and replace |
| [[ | Link to a note or day, with a picker as you type. Ctrl+click a link to open it |
| Ctrl+L | Lock an encrypted vault |
| Ctrl+[ and Ctrl+] | Earlier or later day |
| Ctrl+T | Today |
| Ctrl+E | Hide or show thoughts, leaving just the entry |
| Ctrl+. | Fold or unfold long thoughts |
| Ctrl++, Ctrl+- or Ctrl and the wheel | Text size, with everything around it |
| Paste or drop a picture | Copied into `Attachments` and put in after this block |
| Ctrl+/ | All the shortcuts |

### Writing

Spell check runs as you write. Turn it off or on from Ctrl+K, or from the right-click menu in a field, and Whorl remembers. `==highlights==` and `[ ]` boxes are typed as you write, and a box ticks when it's clicked.

A `[[wikilink]]` goes to a note or a day. Type `[[` and a small list of pages opens beside the line, narrowing as you type: Enter takes the one picked, Escape leaves what you typed as it was. Links read as underlined words, and a page lists what links to it at the foot of its entry. Ctrl+K has “Turn this thought into a note”, which moves a thought and what it led to into a note of its own, indented under the page it came from.

Paste or drop a picture and it's kept in `Attachments`, at the top of the vault, and drawn in the page where it was put.

Ctrl+K also inserts a table or a footnote. Tables, footnotes and `$maths$` are drawn as they read when the caret is elsewhere, and written as they're typed when it isn't: see [FORMAT.md](FORMAT.md).

### Finding

Ctrl+F finds in the page, and Ctrl+H finds and replaces, through the entry and every thought. Every match is lit, and replacing can be undone. Ctrl+K searches the vault, ignoring case, accents and curly quotes, and forgiving a typo when nothing else matches. Put quotes round words to find exactly those. It remembers what you chose for a search, for three weeks, in Whorl's own settings.

### Looking back

The map draws a page as its entry and the thoughts that branch from it, left to right, and the vault as its pages, joined by their `[[wikilinks]]`. Where nothing links a page, it's joined to the day or the note before it. Click anything on it to go there.

Statistics, from Ctrl+K or the button at the foot of the sidebar, count words and days and show your current and longest streaks, with a year of days on a grid, each shaded by its words. Press a square to open that day.

Pages keep their earlier versions, in a hidden `.history` folder in the vault. A version is kept as you save, at most one every few minutes, and each time a page is opened. Ctrl+K and type "history" to look back through them. The list shows what bringing one back would add and take out, and it can be undone like any other change. Older versions are thinned out over time: all of the last two days, then one a day for a month, then one a month.

### Changes from outside

Whorl looks at the folder every couple of seconds, so a file changed by sync or another editor shows up without a restart. A page with nothing unsaved is read again, and the caret stays where it was. If you have writing there that isn't saved, Whorl asks which version to keep. The other one is saved as a note in `Notes`, so nothing is lost. A page deleted outside stays on screen until you write again.

### Encryption

Ctrl+K has *Encrypt the vault*, which seals every page with a passphrase. Ctrl+L locks it, and it locks itself after ten minutes without a key or the pointer. Search and the sidebar work as normal once it's open.

**A lost passphrase can't be recovered, and then nothing in the vault can be read.** Keep a copy somewhere safe. The format is in [FORMAT.md](FORMAT.md).

The files are Markdown: see [FORMAT.md](FORMAT.md).

## Working on it

`cargo test` drives the real interface without a window. `WHORL_DIR` points it at another folder, and `WHORL_PREFS` at other settings. The Build workflow makes the downloads. `tools/publish.sh` signs them and puts them on the website, which is what sends out an update.

Search is a port of [T3 Code](https://github.com/pingdotgg/t3code)'s, under the MIT License (`licences/t3code.txt`). Geist, Geist Mono and Geist Pixel are under the SIL Open Font License (`assets/fonts`).
