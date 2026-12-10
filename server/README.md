# whorl-server

The self-hosted sync server. It holds your vaults as plain folders, one per vault name, and serves the web app at `/`.

To run your own: follow "Sync your devices" in [../README.md](../README.md#sync-your-devices) (`docker compose up -d` behind a Cloudflare Tunnel), or run the binary directly — see "Running it" in [../SYNC.md](../SYNC.md), which also specifies the API and how clients sync.

Devices are added with `whorl-server add-device NAME`, which prints the device's token once. Run it as `docker compose exec whorl-server whorl-server add-device NAME` under Docker.
