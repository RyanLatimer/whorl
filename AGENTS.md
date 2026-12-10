# Cutting a release

1. Bump the version in `Cargo.toml`, `Cargo.lock` (`cargo check` updates it),
   `server/Cargo.toml` and `server/Cargo.lock` (the server updates itself by the same
   version, so the two move together; `cargo check` in `server/` updates its lock) and
   `android/app/build.gradle.kts` (`versionName`, and `versionCode` up by one). Commit as
   `release X.Y.Z`.
2. Tag `vX.Y.Z` and push the commit and the tag. The tag runs `.github/workflows/build.yml`,
   which builds everything and puts the desktop downloads on a GitHub release. The downloads on
   https://ryanlatimer.dev/whorl point at that release, so they are out as soon as the run passes.
3. Wait for the run to pass, then run `tools/publish.sh <run id>` on Ryan's machine. It signs the
   Android APK and the update list (`latest.txt`) with keys in `~/.config/whorl-release` — those
   keys never leave this machine and never go into CI — and puts the downloads and the signed list
   in `~/Projects/ryanlatimer.dev/public/whorl`. The site-hosted copies stay because Whorl's
   updater downloads the binaries from the site; the Android download there is the signed APK.
4. In `~/Projects/ryanlatimer.dev`, commit the `public/whorl` changes as
   `feat(whorl): X.Y.Z downloads` and push, which deploys the site. Check that
   https://ryanlatimer.dev/whorl/latest.txt names the new version.
