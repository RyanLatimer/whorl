# whorl-server

The self-hosted sync server. It holds your vaults as plain folders, one per vault name, and serves the web app at `/`.

To run your own: follow "Sync your devices" in [../README.md](../README.md#sync-your-devices) (`docker compose up -d` behind a Cloudflare Tunnel), or run the binary directly — see "Running it" in [../SYNC.md](../SYNC.md), which also specifies the API and how clients sync.

Devices are added with `whorl-server add-device NAME`, which prints the device's token once. Run it as `docker compose exec whorl-server whorl-server add-device NAME` under Docker.

The server updates itself: any client can ask (Settings → Sync → Update server, or `POST /api/update` — see [SYNC.md](../SYNC.md)), and it fetches the newest signed release, swaps it in and restarts. Under Docker the update lasts as long as the container; a recreated container starts from its image's copies again (your vaults in `whorl-data` are untouched). One manual `docker compose up -d --build` gets a server too old for the button onto this path.
