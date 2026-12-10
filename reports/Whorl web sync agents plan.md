# Whorl on the web, one home server

## The short version

Build one small Rust server (`whorl-server`) on the home machine. It serves four things from one origin:

1. The Rune Web build of Whorl (static wasm/JS) — the full app in a browser.
2. A dumb sync store: content-addressed blobs + a hash manifest with tombstones.
3. Share links: expiring, revocable, path-scoped grants rendered as read views.
4. Remote MCP (Streamable HTTP) for agents, reusing the same tool core as local stdio MCP.

Desktop, web, and (later) mobile are all just clients of the same manifest protocol. Access is over Tailscale (Serve for tailnet-only HTTPS, Funnel only if a cloud agent must reach it). No accounts, no hosted service, no CRDT, no shell tool.

## Why this is simpler than three separate features

- Web access *is* sync: a browser has no filesystem, so the web build must fetch pages from the server anyway. Making desktop sync to the same store is then nearly free.
- Agents reach the same store: remote MCP tools operate on server blobs (plain vaults), exactly like Grim — minus the shell, plus expiry/scoping.
- Mobile may not need a native app at all: the responsive web build in a phone browser (installable as a PWA-style shortcut) covers read/capture; Rune native mobile stays a later option.
- One auth story: per-device tokens for sync clients, scoped grant tokens for shares/agents. Hashed at rest, expiry + revocation, audience-bound per endpoint.

## Architecture

```
                 ┌──────────────────────────── home server (Tailscale) ───────────────────────────┐
                 │                                                                                  │
 desktop ───────►│  whorl-server (one Rust binary)                                                  │
 (local vault,   │    ├─ GET /            static Rune Web build (wasm)                              │
  authoritative, ├─ GET /manifest?since=n   blobs: PUT/GET /blob/<sha256>  (immutable)              │
  sync on save/  │    ├─ PUT /pages/<path>  {base_hash, blob_hash}  → CAS, 409 on conflict            │
  launch/focus)  │    ├─ /s/<grant>         share read view (Markdown for agents, page for humans)    │
 web (browser) ──►│    └─ /mcp               Streamable HTTP MCP (same tool core, plain vaults)      │
 (server-backed, │                                                                                  │
  pull on load,  │  storage: blobs/ + manifest.json (+rev log) + grants.sqlite/jsonl audit            │
  push on save)  └──────────────────────────────────────────────────────────────────────────────────┘
 mobile later ───►        same protocol; local mirror on device, opportunistic sync
 agents ─────────►        /mcp with a scoped grant token, or a pasted share link
```

Storage sits behind one trait used by all clients: list/read/write/delete page by id, with native = filesystem, web = HTTP fetch, server = blob store. The tool core (search/read/append/create, CAS, history, audit) is written once against that trait; stdio MCP, remote MCP, and the UIs are thin shells over it.

## Sync protocol (unchanged from earlier plan, now client-unified)

- Manifest entries: `{path, sha256, size, rev, deleted?}`. Blobs are content-addressed and immutable.
- Push: upload changed blobs, then CAS the manifest entry against `base_hash`. Mismatch → conflict: download server version, keep the other as a copy note (existing `keep_copy` behaviour).
- Pull: fetch manifest revisions newer than local, download blobs, apply through the existing watcher path.
- Desktop triggers: after save (debounced), on launch, on window focus. Web: on load, on focus, poll manifest every ~30s while open. Server unreachable → work offline, retry next trigger. `.history` never syncs; deletes are tombstones, never unlinks.
- Sealed vaults: blobs are ciphertext; server stays blind. Remote MCP/shares refuse sealed vaults in v1 (local stdio MCP handles sealed vaults on the desktop). Filenames/dates still leak via the manifest — documented, as before.

## What the web build needs (Rune Web realities)

From Rune's WEB.md: experimental target, WebGPU with WebGL2/CPU-canvas fallbacks, one canvas, no filesystem, no threads/processes, HTTP via browser `fetch` (`spawn_local` + `AppHandle::update`), fonts must be bundled, ~wasm payload served same-origin over HTTPS.

Whorl-specific work:

1. **Storage abstraction** — the big one. `journal.rs`/`history.rs`/`picture.rs` are `std::fs`-shaped; page-id-based trait with FS and HTTP backends. Desktop behaviour must not change.
2. **Gate native-only code** — updater (`curl`/process swaps), PDF export (Ghostscript), spell-check hunspell, file dialogs, `std::thread` search parallelism (single-threaded over loaded pages on web is fine for a journal).
3. **Responsive layout** — desktop layout assumes≥380px sidebar windows; web/phone needs the narrow-column mode. Touch targets instead of Ctrl shortcuts for core actions (today, branching, search).
4. **Pictures** — attachments are blobs; web fetches blob bytes and draws them (object URLs / Rune image cache). Auth-by-header doesn't work for `<img>`; same-origin fetch-then-draw avoids the problem.
5. **Sealed unlock in browser** — Argon2id in wasm will be slow; acceptable for a personal vault if it stays in the OWASP-minimum range already used, key held in memory for the session only. Plain vaults have no unlock step at all.
6. **Offline in browser** — v1: none beyond the open tab; the server is the web client's vault. An IndexedDB/OPFS mirror is a later nicety, not a requirement.

## Auth, shares, agents (as in the earlier plan, now server-resident)

- Device tokens: one per client (desktop, browser profile, phone), hashed server-side, revocable per device.
- Share grants: `{scope: exact|prefix, ops: read|append, expires_at, revoked_at}` evaluated against the manifest per request — live view, not snapshot. Copy-link (read view) and Copy-agent-prompt (endpoint + token, generated in-app, never served from the URL) stay distinct.
- Remote MCP tools: `search_notes`, `list_pages`, `read_page`, `recent_changes`, `append_to_day`, `append_to_note`, `create_note`, `get_backlinks` — CAS writes, history preserved, audit log. No shell, no delete/rename in v1. Default grant: whole-vault read + append/create only under `Notes/Agent-Inbox/`.
- Reach: Tailscale Serve by default. If a cloud agent (not on the tailnet) must connect, Funnel exposes `/mcp` and `/s/*` publicly — token hygiene then becomes the perimeter, which is why tokens exist even on a tailnet-only server.

## Phasing (solo, part-time)

| Phase | Deliverable | Effort |
|---|---|---|
| 0 | Storage trait + hash manifest in desktop journal; no behaviour change | 1–3 wk |
| 1 | `whorl-server`: blobs, manifest CAS, device tokens, static hosting | 1–2 wk |
| 2 | Desktop sync client (push/pull/conflict-copy over the watcher path) | 1–2 wk |
| 3 | Rune Web build: HTTP storage backend, gated natives, responsive layout | 3–6 wk |
| 4 | Share links + remote MCP on the server | 2–3 wk |
| 5 | Local stdio MCP (sealed-vault path) — anytime after Phase 0 | 1–2 wk |
| 6 | Native mobile — only if web-on-phone proves insufficient | later |

## Decisions rejected, briefly

- Grim's CRDT/Git server and shell MCP: wrong trust model, wrong fit for sealed files (see earlier plan).
- iroh P2P: phones/browsers can't be reliable peers; a hub you own is simpler.
- Hosted Cloudflare + accounts: a service you're running for yourself; Tailscale + tokens cover it.
- Folder-sync tools (Syncthing etc.): no tombstones/conflict semantics, impossible in a browser.
