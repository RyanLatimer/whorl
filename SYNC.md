# Sync

One `whorl-server` holds your vaults for desktop, Android and the web app. Setup: "Sync your devices" in [README.md](README.md).

## What syncs

Paths are relative to the vault, with `/` between parts, and everything is case-sensitive. A path syncs when it is one of:

- `.whorl-lock`
- a `*.whorl` file (the name ends exactly `.whorl`)
- a file under `Attachments/` (at least one part after `Attachments`)

and none of these hold: a part is empty, starts with `.` (so `.history/`, `.sync/`, `.hidden/` and dotfiles never sync), or is over 255 bytes; the path contains `\` or a NUL; the name ends `.part` or `.tmp`.

Nothing else. Sealed pages sync sealed, so the server never sees them. Hash = lowercase hex SHA-256 of the bytes.

## Server

Each `<vault>/` is a plain vault folder (open `data/vaults/Journal` in Whorl, if you like):

```
data/
  devices            one line per device: sha256(token) hex, a space, its name
  vaults/<vault>/    the files themselves
  vaults/<vault>/.sync/log       JSON lines: {"rev":7,"path":"Notes/Bread.whorl","hash":"…"}  (hash null = deleted)
  vaults/<vault>/.sync/trash/    deleted files, never removed
```

`rev` counts up across a vault, from 1. A vault name is letters, digits, spaces, `-` and `_`.

### API

Every `/api` request needs `Authorization: Bearer <token>`, or it gets `401`. Paths in URLs are percent-encoded.

| Request | Answer |
| --- | --- |
| `GET /api/vaults` | `{"vaults":["Journal"]}` |
| `GET /api/v/<vault>/changes?since=N` | `{"rev":M,"files":[{"path":…,"hash":…,"rev":…}]}`: latest entry per path changed after `N` (`hash` null = deleted); `M` = newest rev. Unknown vault: empty, rev 0. |
| `GET /api/v/<vault>/file/<path>` | The bytes, with header `X-Hash`. `404` if absent. |
| `PUT /api/v/<vault>/file/<path>` | Body is the bytes. Header `X-Base: <hash>` is the hash the client last saw, or `X-Base: none` for a new file. If the server's current hash isn't the base: `409` with `{"hash":…}` (null if absent or deleted). Otherwise it writes, logs, and answers `{"rev":…,"hash":…}`. Same bytes as now: `200`, no new rev. |
| `DELETE /api/v/<vault>/file/<path>` | Header `X-Base` as above. Moves the file to trash and logs a null hash. Answers `{"rev":…,"hash":null}`; `409` as above. |

Anything else under `/` serves the web app (GET/HEAD) from `--web`/`WHORL_WEB` (default `web` beside the data folder).

### Running it

```
whorl-server [--data DIR] [--port PORT] [--listen HOST] [--web DIR]
whorl-server add-device NAME        # prints a token, once; a name again replaces its token
whorl-server remove-device NAME
whorl-server devices
```

Defaults: data `./data`, port 8080, listen `127.0.0.1`. Env `WHORL_DATA`/`WHORL_PORT`/`WHORL_LISTEN`/`WHORL_WEB` also work.

## Clients

Per vault, outside the synced files, a client keeps: server URL, token, vault name, last `rev`, and `base` (each path's hash at last sync). Desktop keeps its token in app prefs, not the vault.

Each sync:

1. **Pull.** `GET changes?since=rev`. For each entry, compare the local file's hash with `base`:
   - local unchanged (`local == base`): take the server's version (download, or delete).
   - local already equals the server's: just record it.
   - both changed: **conflict**. Keep the local text as a copy, then apply the server's version; a page becomes a note in `Notes` titled `<page title> (conflict <device name> <YYYY-MM-DD HH.MM>)`, anything else is kept beside itself likewise. The page title is the ISO date for a day (`2026-12-07.whorl` at the top of the vault), the note's `# ` heading for a page that starts with one, and otherwise the file name without `.whorl`; the device name has controls and `/\:*?"<>|` replaced by spaces. Then set `base`.
2. **Push.** Each local path differing from `base` (new and deleted included): `PUT`/`DELETE` with `X-Base: base`. On `200` set `base`; on `409` stop and sync again (the next pull resolves it).
3. Save `rev` and `base`.

Sync runs on launch, seconds after a save, on return to the front, and every 30 seconds while open. Unreachable server: carry on offline. Sync writes files; the app's outside-change watch picks them up.

If the server's rev is lower than the saved one (the server was reset or replaced), forget the saved rev and `base` and start again from rev 0, exactly like a first sync below. The last rev a client saves only ever comes from a `changes` answer, never from a push answer, so a change that landed just before our push is not skipped.

The web app keeps its vault in the browser's IndexedDB and restores it before the first sync, so edits that have not been pushed yet survive a reload.

First sync (rev 0, empty base): every local file differing from the server is a conflict, kept as a copy — a second device loses nothing.
