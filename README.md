<img src="assets/icon.svg" width="64" height="64" alt="">

# Whorl

A journal that shows which thought led to which. For macOS, Windows and Linux, built with [Rune](https://github.com/anomalyco/rune).

![A day in Whorl, with one thought open](assets/screenshot.png)

Your entry runs down the left. A thought's line runs right, to whatever it led to, so three thoughts from one point are three blocks on the same line. Thoughts rest as one line each. Click one and it opens, with the chain it came from and what it led to lit up.

Download it from [ryanlatimer.dev/whorl](https://ryanlatimer.dev/whorl). The downloads aren't signed, so the first time you open one your system will ask.

## Build it

```sh
cargo run --release
linux/install.sh      # install it for your user
```

It opens on today, ready to type. Days save themselves as plain text in `~/Documents/Journal`, or `~/Journal` if you don't have a Documents folder. Press Ctrl+K to move the folder. A day runs until 4am, so a late night still counts.

## Keys

| Key | Does |
| --- | --- |
| Enter | Next paragraph, or another thought beside this one |
| Tab | A thought this led to |
| Enter on an empty thought | Step back out |
| Shift+Enter | New line in the same block |
| Arrow keys | Move through the page |
| Shift+Tab | Back to what this came from |
| Alt+arrow | Move a block, with everything it led to |
| Ctrl+Shift+Backspace | Delete a block, with everything it led to |
| Ctrl+Z | Undo anything |
| Ctrl+B, Ctrl+I, Ctrl+U | Bold, italic, underline |
| Ctrl+K | Search, go to a day, or run a command |
| Ctrl+[ and Ctrl+] | Earlier or later day |
| Ctrl+T | Today |
| Ctrl+. | Fold or unfold every thought |
| Ctrl+/ | All the shortcuts |

The files are Markdown: see [FORMAT.md](FORMAT.md).

## Working on it

`cargo test` drives the real interface without a window. `WHORL_DIR` points it at another folder, and `WHORL_PREFS` at other settings. The Build workflow makes the downloads. The sketches that led here are in `ideas`.

Geist, Geist Mono and Geist Pixel are under the SIL Open Font License (`assets/fonts`).
