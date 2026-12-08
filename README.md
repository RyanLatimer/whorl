<img src="assets/icon.svg" width="64" height="64" alt="">

# Whorl

A journal and notebook that shows which thought led to which. For macOS, Windows and Linux, built with [Rune](https://github.com/anomalyco/rune).

![A day in Whorl, with one thought open](assets/screenshot.png)

It starts as a plain page: one centred column, and Markdown that formats as you type. You can write a whole essay and never branch. Press Tab and the paragraph gets a box, and the writing moves over to make room for a thought beside it, two thirds to one. Branch again and it's a half and two quarters, and after that the page slides along.

A thought's line runs right, to whatever it led to, so three thoughts from one point are three blocks on the same line. Long thoughts fold, but only when there isn't room for them. Click one and it opens, with the chain it came from and what it led to lit up.

There's a page for every day, and notes for anything that isn't about a day. The sidebar has both.

Download it from [ryanlatimer.dev/whorl](https://ryanlatimer.dev/whorl). The downloads aren't signed, so the first time you open one your system will ask.

## Build it

```sh
cargo run --release
linux/install.sh      # install it for your user
```

It opens on today, ready to type. Everything saves itself as plain text in `~/Documents/Journal`, or `~/Journal` if you don't have a Documents folder. Notes go in `Notes` inside it, and deleted ones in `Deleted`. Press Ctrl+K to move the folder. A day runs until 4am, so a late night still counts.

## Keys

| Key | Does |
| --- | --- |
| Enter | Next paragraph, or another thought beside this one |
| Tab | A thought this led to |
| Enter on an empty thought | Step back out |
| Shift+Enter | New line in the same block |
| - or 1. and a space | A list. Tab at the start of an item nests it |
| Arrow keys | Move through the page |
| Shift+Tab | Back to what this came from |
| Alt+arrow | Move a block, with everything it led to |
| Ctrl+Shift+Backspace | Delete a block, with everything it led to |
| Ctrl+Z | Undo anything |
| Ctrl+B, Ctrl+I, Ctrl+U | Bold, italic, underline |
| Ctrl+N | New note |
| Ctrl+K | Search, go to a day, or run a command |
| Ctrl+[ and Ctrl+] | Earlier or later day |
| Ctrl+T | Today |
| Ctrl+. | Fold or unfold long thoughts |
| Ctrl+/ | All the shortcuts |

The files are Markdown: see [FORMAT.md](FORMAT.md).

## Working on it

`cargo test` drives the real interface without a window. `WHORL_DIR` points it at another folder, and `WHORL_PREFS` at other settings. The Build workflow makes the downloads. The sketches that led here are in `ideas`.

Geist, Geist Mono and Geist Pixel are under the SIL Open Font License (`assets/fonts`).
