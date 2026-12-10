# The .whorl format

A day is `YYYY-MM-DD.whorl` at the top of the vault; a note is the same, named after its title, in `Notes/` (or a folder inside it). Each folder in `Notes/` holds an empty `.folder` file, which stands for the folder when syncing (an empty folder syncs too). Both are UTF-8 Markdown, unless the vault is encrypted (see the end). A note starts with its title as a `# ` heading.

```
Walked to work the long way today.

- I stopped in winter, which was fair enough.
  - What else am I still not doing?
    - Cooking on Sundays.
- Twenty minutes is nothing.

The bakery on the corner has gone.
```

- A paragraph is part of the entry.
- A list with `* ` is a bullet list in the writing itself; a list with `- ` is thoughts.
- A `* ` or `1. ` list with no blank line above it belongs to the paragraph before it.
- The `- ` list under a paragraph is the thoughts it set off. Nested under a thought, it's what that thought led to, as deep as you like.
- A thought can have more paragraphs, indented under it.
- `[ ]` or `[x]` at the start of a list item, or of a thought's first line, is a checkbox. Anything else in brackets is text.
- A line that's only `![alt](path)` is a picture, not text: it's written back as it is, without escaping.

Blocks can hold `**bold**`, `*italic*`, `~~strikethrough~~`, `<u>underline</u>`, `==highlight==`, `` `code` ``, links, `> ` quotes, `1. ` lists and fenced code. The entry can have `#` headings. A backslash at the end of a line breaks the line without ending the paragraph. A backslash on its own is an empty block that something came from. Anything else is kept as plain text.

A `[[wikilink]]` is written as it looks: `[[Note title]]`, or `[[2026-12-07]]` for a day. Its words are the link, so the link is never escaped. Inside code it's plain text.

A note made from a thought starts with a paragraph `Came from [[2026-12-07]].` (or the title of the note it came from).

A table is a GitHub-style pipe table: a header row, a `| --- |` row, then the rows, with no blank line between them. Its rows are kept as written. A footnote is `[^name]` where it's referred to, and `[^name]: text` on a paragraph of its own. Maths is `$inline$` or `$$display$$` TeX, kept as written, with `$` closing on the same line and not before a digit, so prices stay text.

When Whorl saves a page it rewrites the whole file in this style. The language after a code fence isn't kept.

A picture is `![](Attachments/2026-12-09-143210.png)` on a line of its own, in the entry or in a thought, with any alt text between the brackets. Pictures live in `Attachments/` at the top of the vault; the path is from the page's own folder (`../Attachments/…` for a note in `Notes`). PNG, JPEG, GIF or WebP. A picture moved with its page still shows; its link is put right at the next save.

Files from before 0.2, with `~~ id` headers, open with their tangents as thoughts. They're never changed: writes go to a copy beside them.

## Versions

Earlier versions of a page are in `.history/`, at the page's own path: `.history/2026-12-07.whorl/` for a day, `.history/Notes/Bread.whorl/` for a note. Each is a whole `.whorl` file named for when it was kept, such as `2026-12-07 14.03.22.whorl` (two in one second: `… 2.whorl`). Nothing in `.history` is read as a page. A deleted note's versions go with it to `.history/Deleted/`; renaming or moving moves versions too.

## Encrypted vaults

A vault can be sealed with a passphrase; then the files are binary and only Whorl can read them. Names and day dates stay plain. Versions in `.history` are sealed like their pages; `Attachments` is not.

- `.whorl-lock`, at the top of the vault, says how to open it: the bytes `WHORL` and a zero, then `2` (a lock) and `1` (the version); then three `u32`s in little-endian order — Argon2id memory in KiB (19456), passes (2), lanes (1); then a 16-byte salt; then a sealed check that opens to the word `whorl`, so a passphrase can be tested without a page.
- Each `.whorl` page: `WHORL` and a zero, then `1` (a page) and `1` (the version); then a 12-byte nonce; then the ChaCha20-Poly1305 ciphertext and its 16-byte tag. The first eight bytes are authenticated as well, so a page can't be moved to another kind.
- The key is 32 bytes from Argon2id over the passphrase in Unicode NFC form, with the salt above. It's kept only while the vault is open.
- A passphrase is at least eight characters. It can't be recovered: without it, the pages can't be read.
- A page that's plain Markdown in an encrypted vault, such as one copied in, is sealed the next time the vault is unlocked.

Turning encryption on or off writes every page beside its file, then swaps them in — an error leaves the vault as it was.
