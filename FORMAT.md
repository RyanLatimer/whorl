# The .whorl format

Each day is one file named for its date, such as `2026-12-07.whorl`. It's UTF-8 Markdown, so any text editor can open it. A note is the same, in the `Notes` folder. It starts with its title as a `# ` heading, and its file is named after that.

```
Walked to work the long way today.

- I stopped in winter, which was fair enough.
  - What else am I still not doing?
    - Cooking on Sundays.
- Twenty minutes is nothing.

The bakery on the corner has gone.
```

- A paragraph is part of the entry.
- A list with `* ` is a bullet list in the writing itself, and a list with `- ` is thoughts.
- A `* ` or `1. ` list with no blank line above it belongs to the paragraph before it.
- The `- ` list under a paragraph is the thoughts it set off.
- The `- ` list nested under a thought is what that thought led to, as deep as you like.
- A thought can have more paragraphs. They're indented under it.
- `[ ]` or `[x]` at the start of a list item, or of a thought's first line, is a checkbox. Anything else in brackets is text.
- A line that's only `![alt](path)` is a picture, not text: it's written back as it is, without escaping.

Blocks can hold `**bold**`, `*italic*`, `~~strikethrough~~`, `<u>underline</u>`, `==highlight==`, `` `code` ``, links, `> ` quotes, `1. ` lists and fenced code. The entry can have `#` headings. A backslash at the end of a line breaks the line without ending the paragraph. A backslash on its own is an empty block that something came from. Anything else is kept as plain text.

A `[[wikilink]]` is written as it looks: `[[Note title]]`, or `[[2026-12-07]]` for a day. Its words are the link, so the link is never escaped. Inside code it's plain text.

A note made from a thought starts with a paragraph `Came from [[2026-12-07]].` (or the title of the note it came from), with what the thought led to under it. The sidebar shows the note indented under that page.

When Whorl saves a page it rewrites the whole file in this style. The language after a code fence isn't kept.

A picture is `![](Attachments/2026-12-09-143210.png)` on a line of its own, in the entry or in a thought. Its alt text goes between the brackets, and is empty unless someone writes it. The pictures are in `Attachments`, a folder at the top of the vault, and the path is from the page's own folder: `../Attachments/…` for a note in `Notes`. Pictures are PNG, JPEG, GIF or WebP. A picture that's moved to a folder with its page still shows, and its link is put right the next time the page is saved. Nothing in the journal lists `Attachments`, because it holds no pages.

Files from before version 0.2, with `~~ id` headers, open with their tangents as thoughts. They're never changed: anything you write goes to a copy beside them.

## Versions

The earlier versions of a day or note are in `.history`, a hidden folder at the top of the vault. Each page has a folder there at the same path as the page: `.history/2026-12-07.whorl/` for a day, `.history/Notes/Bread.whorl/` for a note. Each version is a whole `.whorl` file, named for when it was kept, such as `2026-12-07 14.03.22.whorl`. Two kept in the same second get a number, as in `2026-12-07 14.03.22 2.whorl`.

Nothing in `.history` is read as a day or a note. A deleted note's versions go with it to `.history/Deleted/`, and renaming or moving a page or folder moves its versions too.
