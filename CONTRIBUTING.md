# Contributing to Practorum

Thanks for helping. Bug reports, fixes, docs and new ideas are all welcome.

## Before you start

- For a bug, open an issue with the steps to reproduce it, what you expected and what happened.
- For a new feature or a larger change, open an issue first so we can agree on the approach before you write code.
- For a security problem, do not open an issue: see [SECURITY.md](SECURITY.md).

## Set up

You need macOS on Apple Silicon, Python 3.11 or newer, git, Node.js (LTS) and the Rust toolchain.

```sh
git clone https://github.com/infinitysystemsai/practorum.git
cd practorum
cd desktop && npm install && npm --prefix ui install
npm run tauri dev        # opens the app, using this checkout's engine
```

The engine is plain Python with no dependencies to install. `python3 -m practorum.cli --help` lists its commands.

## Test

Run these before you open a pull request. CI runs the same ones.

```sh
python3 -m unittest                                # engine, from the repo root
(cd desktop/src-tauri && cargo test --lib)         # Rust core
node desktop/tests/ui-check.mjs                    # UI checks in headless Chrome (ONLY=text runs a subset)
```

Run the Python tests from the repo root as shown: that keeps them out of your own `~/.practorum`.

## Pull requests

- Keep a pull request to one change, with tests for new behaviour and for each bug you fix.
- Update the docs in `docs/` when behaviour changes.
- Write commit messages as one plain sentence that says what changed for the user.

## Contributor License Agreement

Practorum is licensed under the [GNU AGPL v3.0 only](LICENSE), and Infinity Systems LLC also offers it under a
commercial license. So that it can, every contributor signs the [Contributor License Agreement](CLA.md) once.
The CLA check on your first pull request asks you to: comment on the pull request with
"I have read the CLA Document and I hereby sign the CLA". You keep the copyright in your contribution.

## Code of Conduct

Everyone taking part follows our [Code of Conduct](CODE_OF_CONDUCT.md).
