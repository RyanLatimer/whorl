# Whorl for Android

The Android app: same vault, same look as desktop, with thoughts nested under a rail instead of in columns. Built for a Pixel 9 Pro first. Screenshots are in [screenshots/](screenshots/).

## The vault

The same files, in the same format ([../FORMAT.md](../FORMAT.md)): plain `.whorl` Markdown in `Android/data/dev.ryanlatimer.whorl/files/Journal` — one file per day (a day runs until 4am), notes in `Notes/` and folders inside it. Copy that folder to a desktop vault, or a desktop vault into it, and the days read the same. On a first launch with an empty app folder it seeds a few days and notes so the statistics and drawer have something to show.

## Sync

Settings → Sync takes a server URL, a token and a vault name — set up a server as in "Sync your devices" in [../README.md](../README.md#sync-your-devices). Use the same vault name on every device. The URL must be `https://` (plain `http://` is only allowed to localhost). Sync runs on launch, after writing settles, on return to the app, and every 30 seconds while it's in front; offline, it just tries again next time.

Settings → Sync also shows the server's version and can ask it to update itself (**Update server**), as on desktop.

Sealed (encrypted) vaults open with their passphrase and lock after ten minutes in the background. Turning encryption on or off is desktop-only.

## What's here

- Days and notes, with thoughts under the paragraph that set them off. Tap a block to write in it, then Thought, Paragraph or Box.
- `[ ]` boxes, `==highlight==`, bold, italic, strikethrough, code and `[[wikilinks]]` as they read. Tap a link to follow it.
- A drawer with search, notes in their folders (folded open or shut) and days by month. Long-press a note to rename it (links to it are rewritten), move it to another folder or delete it; long-press a folder to make a note or folder in it, rename it or delete it; long-press a day to delete it. Deleting moves it to `Deleted/`, as on desktop. Empty folders sync too: each holds a hidden `.folder` file.
- Home first: the day and recent notes, with nothing open.
- Search over the whole vault, Statistics (words, streaks, a year grid), and Settings → theme and text size.
- Haptics throughout: buttons, rows, boxes ticked, days turned, the drawer, the year grid under a finger, and how a sync or an unlock went. They follow the phone's own touch feedback setting.
- Everything autosaves, and saves again the moment you leave the app or the page.

Settings → About → **Check for updates** looks for a newer Whorl on the release site; when one's out, **Download** fetches the signed APK (checked against the site's list) and opens the system installer. The first time, Android asks you to allow installs from Whorl in system Settings.

Not yet: the map, pins, export/print, version history, pictures and tables drawn in place (they stay as written). Those are desktop-only for now.

## Build it

Needs the Android SDK (API 36) and JDK 17:

```sh
cd android
./gradlew :app:assembleDebug     # app/build/outputs/apk/debug/app-debug.apk
./gradlew :app:assembleRelease   # unsigned release APK
adb install app/build/outputs/apk/debug/app-debug.apk
```
