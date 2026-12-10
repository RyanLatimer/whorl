<img src="assets/icon.svg" width="64" height="64" alt="">

# Whorl

Whorl is a journal and notebook for macOS, Windows, Linux and Android. A page is plain text that shows which thought led to which: press Tab and a thought branches beside the writing. Everything lives in your vault folder (`~/Documents/Journal`, or `~/Journal`), in [Whorl's format](FORMAT.md), so your writing is yours to read, copy or encrypt.

![A day in Whorl, with one thought open](assets/screenshot.png)

Download it from [ryanlatimer.dev/whorl](https://ryanlatimer.dev/whorl). The downloads aren't signed, so your system may ask the first time you open one. Whorl updates itself.

## Sync your devices

Sync runs through one small server you host yourself, on a machine that stays on. The web app is served by the same server, at the same URL. Sealed (encrypted) vaults sync end to end: the server only ever sees sealed bytes.

1. On the machine that will run the server:

   ```sh
   git clone https://github.com/RyanLatimer/whorl.git
   cd whorl/server
   ```

2. In the Cloudflare dashboard, create a Tunnel and a public hostname routed to `http://whorl-server:8080`. Copy the tunnel token into `.env`:

   ```sh
   cp .env.example .env   # then set TUNNEL_TOKEN=<your token>
   ```

3. Start it:

   ```sh
   docker compose up -d
   ```

4. Make one token per device (the token is printed once — save it):

   ```sh
   docker compose exec whorl-server whorl-server add-device laptop
   docker compose exec whorl-server whorl-server add-device phone
   ```

5. On each device, use your `https://…` URL, that device's token, and the **same vault name** everywhere (e.g. `Journal`):
   - Desktop: Settings (Ctrl+,) → Sync → Server, Token, Vault on server → **Sync now**.
   - Android: Settings → Sync → Server, Token, Vault → **Sync now**.
   - Browser: open your URL.

If the same page changed on two devices before the first sync, both versions are kept: the local one becomes a `(conflict …)` note in `Notes`. Android can't open sealed vaults yet.

No Docker? Build the server and use the systemd unit in `server/` (route your hostname to `http://127.0.0.1:8080` instead):

```sh
cargo build --release && sudo install -m755 target/release/whorl-server /usr/local/bin/whorl-server && sudo cp whorl-server.service /etc/systemd/system/
sudo systemctl enable --now whorl-server && sudo whorl-server --data /var/lib/whorl add-device laptop
```

## Keys

| Key | Does |
| --- | --- |
| Enter | New line |
| Tab | A thought this led to |
| Ctrl+Enter | Another thought below. On an empty thought, step back out |
| `-`, `1.`, `[ ]` then space | A list, or a box to tick (click it to tick) |
| Arrow keys | Move through the page |
| Alt+arrow | Move from thought to thought |
| Shift+Tab | Back to what this came from |
| Alt+Shift+arrow | Move a block, with everything it led to |
| Ctrl+Shift+Backspace | Delete a block, with everything it led to |
| Ctrl+B / I / U, Ctrl+Shift+H | Bold, italic, underline, highlight |
| Ctrl+Z | Undo |
| `[[` | Link to a note or day, with a picker |
| Ctrl+K | Search, or run a command |
| Ctrl+F, Ctrl+H | Find in this page; find and replace |
| Ctrl+N | New note |
| Ctrl+T, Ctrl+[ / Ctrl+] | Today; earlier or later day |
| Ctrl+, / Ctrl+L | Settings (theme, vault, sync) / lock an encrypted vault |
| Ctrl++, Ctrl+- | Text size |
| Ctrl+/ | All the shortcuts |

## Build it

```sh
cargo run --release     # desktop app
linux/install.sh        # Linux: install it for your user
```

Android needs the Android SDK (API 36) and JDK 17: `cd android && ./gradlew :app:assembleDebug`. See [android/README.md](android/README.md).

[Format](FORMAT.md) · [Sync protocol](SYNC.md) · [Roadmap](ROADMAP.md)

Search is a port of T3 Code's, under the MIT License. Fonts (Geist) are under the SIL Open Font License.
