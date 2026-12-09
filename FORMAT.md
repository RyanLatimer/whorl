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

Blocks can hold `**bold**`, `*italic*`, `~~strikethrough~~`, `<u>underline</u>`, `` `code` ``, links, `> ` quotes, `1. ` lists and fenced code.

A `[[wikilink]]` is written as it looks: `[[Note title]]`, or `[[2026-12-07]]` for a day. Its words are the link, so the link is never escaped. Inside code it's plain text.

A note made from a thought starts with a paragraph `Came from [[2026-12-07]].` (or the title of the note it came from), with what the thought led to under it. The sidebar shows the note indented under that page. The entry can have `#` headings. A backslash at the end of a line breaks the line without ending the paragraph. A backslash on its own is an empty block that something came from. Anything else is kept as plain text.

When Whorl saves a page it rewrites the whole file in this style. The language after a code fence isn't kept.

Files from before version 0.2, with `~~ id` headers, open with their tangents as thoughts. They're never changed: anything you write goes to a copy beside them.
