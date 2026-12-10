# Roadmap

## Done

- **Sync.** One self-hosted server holds the vaults; desktop, Android and a web app (served by the same server) sync with it. See [SYNC.md](SYNC.md).
- **Outside changes watched.** A page changed by sync or another editor reloads instead of being overwritten; unsaved writing asks first and the other version is kept as a note.
- **Links between pages.** `[[wikilinks]]` with a picker as you type, backlinks at the foot of a page, and links rewritten on rename.
- **Find and replace** in the open page, through the entry and every thought, undoable.
- **Pictures, checkboxes, tables, footnotes, maths, highlighting.** Pasted pictures in `Attachments/`; `[ ]` boxes; pipe tables, `[^notes]`, `$maths$`, `==highlight==` — all written as in [FORMAT.md](FORMAT.md).
- **Spell check**, remembered in settings.
- **Statistics.** Word counts, days written, streaks, and a year of days on a grid.
- **Version history** in `.history/`, thinned over time, with a preview of what restoring changes.
- **Encryption and a lock.** A vault sealed with a passphrase (a lost one can't be recovered), `Ctrl+L`, and auto-lock after ten minutes away.
- **A map** of a page's thoughts, and of the vault's pages joined by their links.
- **A thought into its own note**, linked back to where it came from.
- **Pinned notes** at the top of the sidebar, per vault.
- **Export and print.** PDF, HTML and printing, thoughts nested under what they came from.
- **Android app** in `android/`: the same vault and look, thoughts nested under a rail. Encryption, the map, pins, export and history are still desktop-only (see [android/README.md](android/README.md)).
- **A home page.** Whorl opens with nothing open: the day, actions and recent notes.

## Maybe

- **A calendar.** A month view, with days that have writing marked.
- **Planning alongside notes** — a calendar and tasks next to the journal. Not sold on growing that much.
