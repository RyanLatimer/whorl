# Whorl for Android

A mobile Whorl, built for a Pixel 9 Pro first. Native Kotlin + Jetpack Compose,
in the same black-and-white aesthetic as the desktop: Geist and Geist Pixel,
the dot field behind the day's name, hairline boxes, and the brightest line on
the page marking where you are. Desktop side-by-side columns become nested
thoughts under a rail here — the writing moves down to make room instead of
aside, because a phone has no aside.

Screenshots are in [screenshots/](screenshots/), taken on a Pixel 9 Pro
emulator (1280×2856 @ 480dpi).

## The vault

The same files, in the same format ([../FORMAT.md](../FORMAT.md)): plain
`.whorl` Markdown in `Android/data/dev.ryanlatimer.whorl/files/Journal` —
one file per day (a day runs until 4am), notes in `Notes/`. Copy that folder
to a desktop vault, or a desktop vault into it, and the days read the same.
On a first launch with an empty app folder it seeds a few days and notes so
the statistics and drawer have something to show.

## What's here

- Today, yesterday and every day before them, with thoughts branching under
  the paragraph that set them off. Tap a block to write in it (the caret goes
  where you tapped), then Thought, Paragraph or Box in the bar over the
  keyboard; Done puts it down. The way to the thought in hand lights up.
- Notes, with tickable `[ ]` boxes, `==highlight==`, **bold**, *italic*,
  strikethrough, code and `[[wikilinks]]` as they read; tap a link to follow it.
- The drawer: search, notes, then days grouped by month, as in the sidebar,
  with Statistics and Settings always at its foot. Long-press a note in it
  to rename it: it opens with its title selected, and saving the new title
  moves its file and rewrites links to it, as on desktop.
- Home first: the app opens with nothing open — the day, Today, New note and
  Search, and the notes last written in, centred where the page would be.
  The Home row in the drawer brings it back any time.
- Search over the whole vault (case- and accent-folded), with the words picked
  out in each result, plus Today, New note, Statistics and Settings.
- Statistics: words, days written, current and longest streaks, and a year
  of days as a grid that opens on this week; tap a square to open that day.
- Settings: system/light/dark theme and text size. Everything autosaves, and
  saves again the moment you leave the app or the page.

Not yet on mobile: encrypted vaults, the map, pins, export/print, version
history, pictures and tables drawn in place (they stay as written), and
updating itself. Those remain desktop-only for now.

## Build it

Needs the Android SDK (API 36) and JDK 17:

```sh
cd android
./gradlew :app:assembleDebug     # app/build/outputs/apk/debug/app-debug.apk
./gradlew :app:assembleRelease   # unsigned release APK
```

Install and run on a device or emulator:

```sh
adb install app/build/outputs/apk/debug/app-debug.apk
adb shell am start -n dev.ryanlatimer.whorl/.MainActivity
```

The Pixel 9 Pro emulator used for the screenshots was made with:

```sh
avdmanager create avd -n pixel9pro \
  -k "system-images;android-36;google_apis;x86_64" -d pixel_9_pro
emulator -avd pixel9pro -no-window -gpu swiftshader_indirect
```
