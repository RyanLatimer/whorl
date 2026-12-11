# Sync

One `whorl-server` holds your vaults for desktop, Android and the web app. Setup: "Sync your devices" in [README.md](README.md).

## What syncs

Paths are relative to the vault, with `/` between parts, and everything is case-sensitive. A path syncs when it is one of:

- `.whorl-lock`
- a `*.whorl` file (the name ends exactly `.whorl`)
- a file under `Attachments/` (at least one part after `Attachments`)

and none of these hold: a part is empty, starts with `.` (so `.history/`, `.sync/`, `.hidden/` and dotfiles never sync), or is over 255 bytes; the path contains `\` or a NUL; the name ends `.part` or `.tmp`.

Besides those, a folder's marker syncs: a path whose last part is exactly `.folder`, with at least one part before it and none of those empty, starting with `.` or over 255 bytes. Clients keep an empty `.folder` in every folder under `Notes/`, so a folder syncs while it's empty and a deleted or renamed folder goes everywhere; clients remove a folder a pulled delete leaves empty (never `Notes`, `Deleted` or `Attachments` themselves). Servers from before markers refuse them (`400`, the whole batch), so clients send them only to a server whose `GET /api/server` says `"folders": true`.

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

Each vault also has a hash chain over its log, so a client can tell its server's history from a restored one at the same rev. The chain at rev 0 is the SHA-256 of nothing (hex). The chain at a later rev is the SHA-256 hex of the previous chain, the rev, the path and the entry's hash (`""` for a delete), one per line: `"<prev>\n<rev>\n<path>\n<hash>"`. The chain is worked out from the log as it loads, so logs written before chains existed read the same, and a server restored from a backup has the shorter chain its log earns.

### API

Every `/api` request needs `Authorization: Bearer <token>`, or it gets `401`. Paths in URLs are percent-encoded.

| Request | Answer |
| --- | --- |
| `GET /api/vaults` | `{"vaults":["Journal"]}` |
| `GET /api/v/<vault>/changes?since=N` | `{"rev":M,"chain":…,"since_chain":…,"files":[{"path":…,"hash":…,"rev":…}]}`: latest entry per path changed after `N` (`hash` null = deleted); `M` = newest rev; `chain` is the hash chain at `M` and `since_chain` the chain at `N` (the unit chain when `N` is past the newest rev). Unknown vault: empty, rev 0, both chains the rev-0 chain. Answers header `ETag: "rev-M-<chain>"`. With `If-None-Match` that ETag (or the older `"rev-M"` form, which newer servers still accept) and `since` equal to `M`, it answers `304` with no body instead — a poll that found nothing. Any other `since` gets the full `200` answer, so a reset server (rev gone backwards, or a different chain at the same rev) is still noticed. Servers from before chains omit `chain`/`since_chain` and answer `ETag: "rev-M"`. |
| `GET /api/v/<vault>/file/<path>` | The bytes, with header `X-Hash`. `404` if absent. |
| `PUT /api/v/<vault>/file/<path>` | Body is the bytes. Header `X-Base: <hash>` is the hash the client last saw, or `X-Base: none` for a new file. If the server's current hash isn't the base: `409` with `{"hash":…}` (null if absent or deleted). Otherwise it writes, logs, and answers `{"rev":…,"hash":…,"chain":…}` (`chain` at that rev; older servers omit it). Same bytes as now: `200`, no new rev. |
| `DELETE /api/v/<vault>/file/<path>` | Header `X-Base` as above. Moves the file to trash and logs a null hash. Answers `{"rev":…,"hash":null,"chain":…}`; `409` as above. |
| `POST /api/v/<vault>/files` | Batched read. Body is JSON `{"paths":[…]}`, answered `200` with `{"files":[{"path":…,"hash":…,"body":…}]}` — one entry per path asked, in the order asked, `body` the file's bytes in base64 (`hash`/`body` null = absent or deleted; `hash` set with `body` null = logged but missing on disk). The total body bytes in one answer are capped at 4 MiB (4,194,304): the answer stops at a whole file past the cap, so it may be a prefix of what was asked — ask again with the rest. If the first file alone is over the cap the answer's `files` is empty; fetch that one with the single-file `GET`. A non-syncing path or bad JSON: `400`, nothing served. |
| `POST /api/v/<vault>/writes` | Batched write. Body is JSON `{"ops":[{"path":…,"base":…,"body":…}]}`: `base` is the hash last saw or null for a new file, `body` the bytes in base64 or null for a delete. Answered `200` with `{"rev":M,"chain":…,"results":[…]}` (`chain` at `M`) — one result per op, in order: `{"path":…,"status":"ok","rev":…,"hash":…,"chain":…}` or `{"path":…,"status":"conflict","hash":…}` (the server's current hash, null if absent), exactly as the single endpoints decide, same bytes making no new rev. Ops are applied in order under the vault lock, each base checked against what is there then (earlier ops in the same batch included); a conflict does not stop the rest. Every op is validated first: a non-syncing path, missing `body`, or bad base64 is `400` and nothing lands. Clients keep one request to about 4 MiB of file bytes (one larger file goes alone). |
| `GET /api/server` | `{"version":…,"folders":true,"updating":bool,"latest":…,"error":…}`: this server's version, that it takes `.folder` markers, whether a self-update is under way, the version it's installing, and why the last attempt failed (`null`s when there is nothing to say). |
| `POST /api/update` | Ask the server to update itself to the newest signed release (below). `200 {"status":"current","version":…}` when it already is newest; `202 {"status":"updating","version":…,"latest":…}` when an install has started in the background (asking again while one runs answers the same); `502 {"status":"failed","error":…}` when the release list couldn't be fetched or verified. Versions are the release version (`latest.txt`'s), which the server's own version tracks. Older servers answer `404` to both endpoints. |

Older servers answer `404` to the two `POST` endpoints; clients then fall back to the single-file ones above, and everything else is unchanged.

### Updating the server

Any device token can ask (`POST /api/update` is authorization as it stands; there are no admin tokens). The server then does what the desktop apps do in `src/update.rs`: fetch `latest.txt` and its minisignature from `--update-url` (default the release site), verify the signature against the key built into it, and only then download the `server` line's archive — `whorl-server-linux-x86_64.tar.gz`, holding the `whorl-server` binary and the `web/` folder — check its SHA-256 against the signed list, unpack it beside itself, confirm the new binary runs (`--help`), swap binary and web app for the old pair (the old pair is kept beside them until both have landed, so a failure puts it back), and `exec` the new binary with the same arguments. Syncing is unreachable for the seconds that takes; clients polling `GET /api/server` treat a failed fetch then as expected and settle when the version changes or `error` says why not. Where the program or web folder can't be written (a read-only install), the attempt fails with that said in `error` and the old server keeps running; the Docker and systemd setups in `server/` keep both writable (`/opt/whorl` in the image, the state directory). A server with no web folder updates only its binary.

A server that predates these endpoints answers `404`; clients say so and point at updating it on its host once.

`GET changes`, `GET vaults` and both batch answers are gzipped when the client sends `Accept-Encoding: gzip` and the answer is at least 512 bytes (`Content-Encoding: gzip`); otherwise they go out plain. Requests are never compressed.

Anything else under `/` serves the web app (GET/HEAD) from `--web`/`WHORL_WEB` (default `web` beside the data folder).

### Running it

```
whorl-server [--data DIR] [--port PORT] [--listen HOST] [--web DIR] [--update-url URL] [--update-key KEY]
whorl-server add-device NAME        # prints a token, once; a name again replaces its token
whorl-server remove-device NAME
whorl-server devices
```

Defaults: data `./data`, port 8080, listen `127.0.0.1`, update URL the release site. Env `WHORL_DATA`/`WHORL_PORT`/`WHORL_LISTEN`/`WHORL_WEB`/`WHORL_UPDATE_URL`/`WHORL_UPDATE_KEY` also work.

## Clients

Per vault, outside the synced files, a client keeps: server URL, token, vault name, last `rev`, the hash chain at that rev, the highest rev a push answer has reported and the chain at it, and `base` (each path's hash at last sync). Desktop keeps its token in app prefs, not the vault.

Each sync:

1. **Pull.** `GET changes?since=rev`. For each entry, compare the local file's hash with `base`:
   - local unchanged (`local == base`): take the server's version (download, or delete). Folders don't sync, so a delete that leaves its folder empty removes the folder too, up to but not including the top-level folders (`Notes`, `Deleted`, `Attachments`).
   - local already equals the server's: just record it.
   - both changed: **conflict**. Keep the local text as a copy, then apply the server's version; a page becomes a note in `Notes` titled `<page title> (conflict <device name> <YYYY-MM-DD HH.MM>)`, anything else is kept beside itself likewise. The page title is the ISO date for a day (`2026-12-07.whorl` at the top of the vault), the note's `# ` heading for a page that starts with one, and otherwise the file name without `.whorl`; the device name has controls and `/\:*?"<>|` replaced by spaces. Then set `base`.
   - fetched bytes don't match the listed hash, or the file isn't there: the server moved on between this answer and the fetch (another device pushed a newer version, or deleted it). Leave that file alone this round — nothing overwritten or deleted — don't advance the saved rev past what was applied, mark the sync incomplete, and go round again so the next pull picks up the new version.
2. **Push.** Each local path differing from `base` (new and deleted included): `PUT`/`DELETE` with `X-Base: base`. On `200` set `base`; on `409` stop and sync again (the next pull resolves it).
3. Save `rev`, the chains and `base`.

Sync runs on launch, seconds after a save or a delete, on return to the front, and every 30 seconds while open. Unreachable server: carry on offline. Sync writes files; the app's outside-change watch picks them up.

If the server was reset or restored from an older backup, a client must notice even when its rev has climbed back to (or past) the saved one. It does, from a `changes` answer: the rev is lower than the saved one; or `since_chain` differs from the chain saved at the saved rev; or the answer's rev is below the highest rev a push answer once reported, or (at that rev, asked for directly when it sits inside the answer) its chain differs from the one that push reported — a push that landed just before the network dropped, whose confirming pull never came, leaves exactly that proof behind. In any of these, forget the saved rev, `base` and chains and start again from rev 0, exactly like a first sync below. The saved rev itself only ever comes from a `changes` answer, never from a push answer, so a change that landed just before our push is not skipped; the push proof is saved alongside the base a push built, so neither is trusted after a restore. An older server sends no chains, so against one only the rev checks (also against the push proof's rev) apply, as they did before.

The web app keeps its vault in the browser's IndexedDB and restores it before the first sync, so edits that have not been pushed yet survive a reload.

First sync (rev 0, empty base): every local file differing from the server is a conflict, kept as a copy — a second device loses nothing.
