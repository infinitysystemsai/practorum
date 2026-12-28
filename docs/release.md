# Releasing practorum

The release workflow (`.github/workflows/release.yml`) builds the Mac app and puts the `.dmg` on a
draft GitHub release. It runs when you push a tag that starts with `v`, or by hand from the Actions tab.

Without any secrets it still works. The app then has an ad-hoc signature: it opens on Apple Silicon,
but macOS asks the user to allow it in System Settings → Privacy & Security the first time.
Each part below turns on by itself once its secrets exist.

## 1. Apple Developer ID (signing)

1. Join the Apple Developer Program at developer.apple.com (99 USD a year). Only the account holder can make the certificate.
2. On your Mac, open Keychain Access → Certificate Assistant → Request a Certificate From a Certificate Authority.
   Save the request to disk.
3. At developer.apple.com → Certificates, IDs & Profiles → Certificates, click +, pick **Developer ID Application**,
   and upload the request. Download the `.cer` file and double-click it.
4. In Keychain Access → My Certificates, right-click the new certificate → Export. Save it as `.p12` with a password.
5. Run `openssl base64 -A -in cert.p12 -out cert.txt`.
6. Run `security find-identity -v -p codesigning`. Copy the name in quotes,
   like `Developer ID Application: Your Name (TEAMID1234)`.
7. In GitHub → the repo → Settings → Environments → **release**, add these secrets (and those of parts 2 and 3). Only
   runs on `main` and on `v*` tags can read them there; a repository secret is open to every branch:
   - `APPLE_CERTIFICATE`: the text in `cert.txt`
   - `APPLE_CERTIFICATE_PASSWORD`: the `.p12` password
   - `APPLE_SIGNING_IDENTITY`: the name from step 6
8. Delete `cert.p12` and `cert.txt`.

## 2. Notarization

Pick one way. Without it the app is signed but macOS still warns on first open.

With your Apple ID:
1. At account.apple.com → Sign-In and Security → App-Specific Passwords, make a password.
2. Add the secrets `APPLE_ID` (your Apple ID email), `APPLE_PASSWORD` (the app-specific password)
   and `APPLE_TEAM_ID` (the 10 characters in brackets from step 6 above).

Or with an App Store Connect API key:
1. At appstoreconnect.apple.com → Users and Access → Integrations, add a key with Developer access.
2. Add the secrets `APPLE_API_KEY` (the Key ID), `APPLE_API_ISSUER` (the Issuer ID above the table)
   and `APPLE_API_PRIVATE_KEY` (the whole text of the downloaded `.p8` file).

## 3. Updates

The app checks for updates only in a build made with an updater key. Settings → General → Check for updates.
This is set up already (2026-12-15); the steps are here for a new key or a new repo.

1. Run `cd desktop && npx tauri signer generate -w ~/.tauri/practorum.key` on your Mac. Pick a password.
   The current password is in the Keychain: `security find-generic-password -s practorum.updater-key -a password -w`.
   Keep `~/.tauri/practorum.key` and its password backed up (a password manager). Never commit them.
   If you lose either, installed apps can no longer update.
2. Add the secrets `TAURI_SIGNING_PRIVATE_KEY` (the text of `~/.tauri/practorum.key`)
   and `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` (the password).
3. Add a **variable** (Variables tab, not Secrets) `UPDATER_PUBKEY` with the text of `~/.tauri/practorum.key.pub`.
4. The app looks for `https://github.com/infinitysystemsai/practorum/releases/latest/download/latest.json`, so releases
   go to this public repo with the workflow's own token. (The workflow still takes a `RELEASES_REPO` variable and a
   `RELEASES_TOKEN` secret to publish somewhere else; neither is set.) A draft is not "latest": publish it first.

## 4. Make a release

1. Raise `version` in `desktop/src-tauri/tauri.conf.json` (for example `0.2.0`). The updater compares this number.
2. Run the **app** workflow from the Actions tab: it installs the Windows and Linux apps on clean machines and drives
   them (`desktop/tests/app-e2e.mjs`): runs, chats, git, the terminal and sign-in, with no model and no account.
3. Commit, then `git tag v0.2.0 && git push origin v0.2.0`. Wait for **release** (macOS), **release-windows** and
   **release-linux**. The log of the first says whether it signed, notarized and turned on updates. Check that
   `latest.json` on the draft names all three systems: the workflows add to it one after another.
4. Open the draft release on GitHub, check the `.dmg`, and click Publish.

## Build on your own Mac

`cd desktop && npm run build` makes `src-tauri/target/release/bundle/dmg/practorum_<version>_aarch64.dmg`, with the
app's own Python (see [desktop-app.md](desktop-app.md)). With no `APPLE_*` variables set it signs ad-hoc and skips
notarization. The bundler signs only the app's own binary, so with `APPLE_SIGNING_IDENTITY` set `fetch-python.sh` signs
every binary of the bundled Python itself (hardened runtime, timestamp), which notarization requires; its certificate
must be in your keychain. Delete `src-tauri/python` to fetch and sign it again.
To sign and notarize locally, set the same names as above in your shell (`APPLE_SIGNING_IDENTITY`,
then `APPLE_ID`, `APPLE_PASSWORD`, `APPLE_TEAM_ID`, or `APPLE_API_KEY`, `APPLE_API_ISSUER`, `APPLE_API_KEY_PATH`).
Do not set `APPLE_ID` without a signing identity: the build would try to notarize an ad-hoc app and fail.

## Linux (beta)

The **release-linux** workflow builds the `.deb` and the `.rpm` on Ubuntu 22.04, the oldest glibc they run on, and uploads
them to the draft release. There is no AppImage: its libraries and variables reach every program an agent starts, and
its files are gone when it closes, with the engine that schedules and runs still need.

## Windows (beta)

The **release-windows** workflow builds the NSIS installer (`Practorum_<version>_x64-setup.exe`) on the same tag and
uploads it to the draft release. It installs for the current user; no administrator rights are needed.

Signing uses Azure Artifact Signing and turns on only when all six values exist (else the installer is unsigned and
SmartScreen warns):

- secrets `AZURE_CLIENT_ID`, `AZURE_CLIENT_SECRET`, `AZURE_TENANT_ID`: an app registration with the
  "Artifact Signing Certificate Profile Signer" role on the signing account;
- variables `AZURE_SIGNING_ENDPOINT` (for example `https://eus.codesigning.azure.net`), `AZURE_SIGNING_ACCOUNT` and
  `AZURE_SIGNING_PROFILE` (the certificate profile).

On Windows the engine, the agent CLIs and their builds run inside WSL 2 (the default distribution), with the same
bubblewrap sandbox as on Linux. The app checks at start that WSL 2, a distribution, python3 3.11+ and bwrap are there,
and names the command that fixes what is missing. Loops, goals and automations run only while the app is open.

winget: `packaging/winget/` holds the three manifests as a template. Per release, set the version and the installer's
SHA-256 (`winget hash <installer>`), validate with `winget validate --manifest packaging/winget`, and submit them to
microsoft/winget-pkgs (`wingetcreate submit`).

Homebrew: `Casks/practorum.rb` in infinitysystemsai/homebrew-tap. Per release, after publishing, set `version` and the
`sha256` of the `aarch64.dmg` there and push.
