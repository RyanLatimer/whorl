# Sync

One `whorl-server` holds your vaults. Desktop, Android and the web app sync with it.

## What syncs

Paths are relative to the vault, with `/` between parts.

- every `*.whorl` file, except under `.history/`
- everything in `Attachments/`
- `.whorl-lock`

Nothing else: no other dotfiles, no temp files (`*.part`, `*.tmp`). Sealed pages sync as their sealed bytes, so the server never sees them.

A file's hash is the lowercase hex SHA-256 of its bytes.

## Server

Its data folder holds a plain vault for each vault name, so you could open `data/vaults/Journal` in Whorl:

```
data/
  devices            one line per device: sha256(token) hex, a space, its name
  vaults/<vault>/    the files themselves
  vaults/<vault>/.sync/log      JSON lines: {"rev":7,"path":"Notes/Bread.whorl","hash":"…"}  (hash null = deleted)
  vaults/<vault>/.sync/trash/   deleted files, never removed
```

`rev` counts up across the vault, from 1. A vault name is letters, digits, spaces, `-` and `_`.

### API

Every `/api` request needs `Authorization: Bearer <token>`, or it gets `401`. Paths in URLs are percent-encoded.

| Request | Answer |
| --- | --- |
| `GET /api/vaults` | `{"vaults":["Journal"]}` |
| `GET /api/v/<vault>/changes?since=N` | `{"rev":M,"files":[{"path":…,"hash":…,"rev":…}]}`: the latest entry for each path changed after `N` (`hash` null if deleted). `M` is the vault's newest rev. An unknown vault is empty, with rev 0. |
| `GET /api/v/<vault>/file/<path>` | The bytes, with header `X-Hash`. `404` if absent. |
| `PUT /api/v/<vault>/file/<path>` | Body is the bytes. Header `X-Base: <hash>` is the hash the client last saw, or `X-Base: none` for a new file. If the server's current hash isn't the base: `409` with `{"hash":…}` (null if absent or deleted). Otherwise it writes, logs, and answers `{"rev":…,"hash":…}`. Same bytes as now: `200`, no new rev. |
| `DELETE /api/v/<vault>/file/<path>` | Header `X-Base` as above. Moves the file to trash and logs a null hash. `409` as above. |

Anything else under `/` serves the web app's files.

### Running it

```
whorl-server [--data DIR] [--port PORT]         # defaults: ./data, 8080, listens on 127.0.0.1
whorl-server add-device NAME                    # prints a new token, once
whorl-server remove-device NAME
whorl-server devices
```

`WHORL_DATA`, `WHORL_PORT` and `WHORL_LISTEN` work too.

## Clients

A client keeps, per vault, outside the synced files: server URL, token, vault name, the last `rev` it saw, and the hash of each path as of its last sync (`base`).

Each sync:

1. **Pull.** `GET changes?since=rev`. For each entry, compare the local file's hash with `base`:
   - local unchanged (`local == base`): apply the server's version (download, or delete the local file).
   - local already equals the server's: just record it.
   - both changed: **conflict**. Keep the local text as a copy, then apply the server's version. On desktop and Android a copy is a note in `Notes` titled `<page title> (conflict <device name> <YYYY-MM-DD HH.MM>)`. Then set `base`.
2. **Push.** For each local path whose hash differs from `base` (including new and deleted ones), `PUT` or `DELETE` with `X-Base: base`. On `200` set `base`. On `409`, stop pushing and sync again (pull resolves it).
3. Save `rev` and `base`.

Sync runs on launch, a few seconds after a save, when the app comes back to the front, and every 30 seconds while open. If the server can't be reached, carry on offline and try next time. The app's existing watch for outside changes picks up the files sync writes.

A client with nothing synced yet (rev 0, empty base) treats every local file that differs from the server as a conflict with the server's version, so connecting a second device never loses either side.
