# Roadmap

What Whorl was missing next to other note and writing apps, and what's been decided about each.

## Done

- **Watch for outside changes.** The vault is looked at every couple of seconds, so a page changed by sync or another editor reloads instead of being overwritten on the next save. Writing that isn't saved first asks which version to keep, and keeps the other as a note, so neither is lost.
- **Links between pages.** `[[wikilinks]]` from one note or day to another, with what links to a page listed at the foot of it, and a picker when `[[` is typed. Renaming a note rewrites the links to it.
- **Find and replace** in the open page, through the entry and every thought, with the matches lit and replacing undoable.
- **Images.** Pasted or dropped in, kept in `Attachments` beside the pages, written as `![]()` and drawn in the page.
- **Checkboxes.** `[ ]` and `[x]` typed at the start of a list item or a thought, drawn as a box and ticked by clicking it.
- **Spell check.** Rune has it. It's on for the writing, with a toggle in Ctrl+K and in the field's own menu, remembered in settings.
- **Statistics.** Word counts, days written, current and longest streaks, and a year of days as a grid shaded by how much was written. Each square opens its day.
- **Tables, footnotes and maths.** Pipe tables, `[^notes]`, and `$inline$` or `$$display$$` TeX, drawn as they read when the caret is elsewhere.
- **Highlighting** with `==text==`, and Ctrl+Shift+H on a selection.
- **Version history.** Earlier versions of a page, kept in a hidden `.history` folder and thinned out over time, with a view of what bringing one back would change.
- **Encryption and a lock.** A vault sealed with a passphrase, a lock screen, Ctrl+L, and locking itself after ten minutes away. Versions and links are sealed with the pages.
- **A map.** The entry and the thoughts that branch from it as a picture for a page, and the vault as pages joined by their links.
- **A thought into its own note.** The thought becomes a link, and the note keeps a link back to where it came from and sits indented under that page in the sidebar.
- **Pinned notes** at the top of the sidebar, per vault.
- **Export and print.** PDF, HTML and printing, with the thoughts nested under what they came from.
- **A mobile app.** Kotlin and Jetpack Compose in `android/`, built for a Pixel 9 Pro first: the same vault format and look, with thoughts nested under a rail instead of in columns beside the writing. Encryption, the map, pins, export and history are still desktop-only (see `android/README.md`).
- **A home page.** Whorl opens with nothing open: the day, actions to press and recent notes, centred where the page would be. The house button in the sidebar, Ctrl+K, or deleting the note you have open brings it back. Double-clicking a note in the sidebar renames it.

## Maybe
- **Sync.** Plain files in a synced folder may be enough now that outside changes are watched.
- **A calendar.** A month you can see, with the days that have writing marked.
- **Becoming a Notion replacement**, with calendar and planning alongside notes. Not sold on growing that much.
