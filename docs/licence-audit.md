# Dependency license audit

Checked 2026-12-18 (the app shell: 2026-12-19; again 2026-12-21 for computer use on Windows and Linux) against AGPL-3.0-only, the license of Practorum. Rerun before each release:

```sh
cd desktop/ui && npx license-checker --production --summary      # npm, shipped in the app
cd desktop && npx license-checker --summary                       # npm, build tool only
cd desktop/src-tauri && cargo tree -e normal,build --target aarch64-apple-darwin --prefix none --format "{p}|{l}"
                                                                    # repeat with x86_64-unknown-linux-gnu and x86_64-pc-windows-msvc
```

## What was checked

| Part | Packages | Licenses found |
|------|----------|----------------|
| Engine (Python, `practorum/`) | 0 | Standard library only; no third-party packages |
| App UI (npm, `desktop/ui`, production tree) | 523 | MIT, ISC, Apache-2.0, BSD-2/3-Clause, 0BSD, BlueOak-1.0.0, Unlicense, CC0-1.0, plus the rows below |
| Build tool (npm, `desktop`) | 2 | Apache-2.0 OR MIT (`@tauri-apps/cli`, not shipped) |
| App shell (Cargo, `desktop/src-tauri`, macOS / Linux / Windows) | 302 / 377 / 314 | MIT, Apache-2.0 (incl. LLVM exception), Unicode-3.0, Zlib, ISC, BSD-3-Clause, plus the rows below |

The `claude`, `codex` and `grok` CLIs are separate programs the user installs; Practorum runs them and does not ship them.
So are the GStreamer programs that take a picture on Wayland (`gst-launch-1.0`, from the system's packages): the app links no
PipeWire or GStreamer library.

## Licenses that needed a closer look

| Package | License | Verdict |
|---------|---------|---------|
| `elkjs` (via `mermaid`) | EPL-2.0 OR GPL-3.0-or-later | Compatible: we take it under GPL-3.0-or-later, which AGPL-3.0 section 13 allows combining with |
| `dompurify` | MPL-2.0 OR Apache-2.0 | Compatible (either option) |
| `lightningcss` (build only); `cssparser`, `selectors`, `dtoa-short`, `option-ext` (Cargo) | MPL-2.0 | Compatible: MPL-2.0 section 3.3 allows use in a GPL-family work; the MPL files stay under MPL |
| `@fontsource-variable/geist`, `geist-mono` | OFL-1.1 | Compatible: fonts may be bundled with software; the fonts stay under OFL |
| `caniuse-lite` (build only) | CC-BY-4.0 | Compatible: data used at build time, not shipped as code |
| `simple-icons`, `type-fest` | CC0-1.0 (or MIT) | Compatible |
| `khroma` | MIT (reported as `MIT*`, license text found in the package) | Compatible |
| `webpki-root-certs` | CDLA-Permissive-2.0 | Compatible: permissive data license |
| `r-efi` | MIT OR Apache-2.0 OR LGPL-2.1-or-later | Compatible (MIT option) |
| `tauri-plugin-global-shortcut`, with `global-hotkey` (the Stop keys for any app; used on macOS and Windows, Linux takes its keys from X11 or the desktop's portal) | Apache-2.0 OR MIT | Compatible (either option) |
| `tiny-keccak` (Cargo, Linux only) | CC0-1.0 | Compatible: public domain dedication |
| `serial2`; `adler2`; `dunce`, `constant_time_eq` (Cargo) | BSD-2-Clause OR Apache-2.0; 0BSD OR MIT OR Apache-2.0; CC0-1.0 OR MIT-0 OR Apache-2.0 | Compatible (any option) |
| Freefall 0.3.0 (not a dependency: word lists ported into `desk/risk.rs`, and parts of its drivers into `desk/mac` (`mod.rs`, `ax.rs`, `read.rs`), `desk/win` (`act.rs`, `input.rs`, `picture.rs`, `rules.rs`, `uia.rs`, `windows.rs`) and `desk/linux` (`atspi.rs`, `portal.rs`, `read.rs`, `rules.rs`, `screen.rs`, `x11.rs`); also the measuring program `tests-live/spike`, which is not shipped) | MIT | Compatible: the notice is in `THIRD-PARTY-NOTICES.txt` |
| `axe-core` (dev only) | MPL-2.0 | Not shipped |

## Verdict

No dependency is incompatible with AGPL-3.0-only. Nothing is proprietary, unlicensed or under a license that forbids
relicensing the combined work. The Apache-2.0 dependencies are compatible one way (Apache-2.0 code may be included in
an AGPL-3.0 work), which is the direction we use. The release must keep the copyright and license notices of the
bundled npm and Cargo packages.
