# Contributing

Thank you for looking. Small things help a lot: a phrase phase should know in your language, a skill that works, an app it stumbles over.

For anything bigger than a small fix, please open an issue first, so that two people do not build the same thing.

## Build

On Windows:

- [Rust](https://rustup.rs), stable, with the "Desktop development with C++" part of the Visual Studio Build Tools
- Node.js 20.19 or newer, for the interface

```powershell
git clone https://github.com/twayst0/phase
cd phase

# the interface → ui/index.html, which is embedded into phase.exe
cd ui-src
npm install
npx vite build
cd ..

cargo build --release -p phase-app
target\release\phase-cli selftest
target\release\phase.exe
```

`ui/index.html` is in the repository, so you can leave the interface step out as long as you do not change `ui-src/`. If you do change it, commit both.

On Linux (Debian, Ubuntu) and macOS:

```bash
sudo apt install libgtk-3-dev libwebkit2gtk-4.1-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev   # Linux only
cargo build --release -p phase-app
scripts/package/linux.sh target/release out     # .deb and archive
scripts/package/mac.sh out                      # phase.app, for both kinds of Mac
```

From Linux, for Windows, with MinGW:

```bash
rustup target add x86_64-pc-windows-gnu
sudo apt install gcc-mingw-w64-x86-64 g++-mingw-w64-x86-64
export CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc
cargo build --release --target x86_64-pc-windows-gnu -p phase-app
```

An exe built this way needs `WebView2Loader.dll` next to it. Cargo has already downloaded one: `~/.cargo/registry/src/*/webview2-com-sys-*/x64/WebView2Loader.dll`.

## Test

```
cargo test --workspace --exclude phase-win    # any system; needs Python 3 for the stand-in agents
cargo test -p phase-win                       # the Windows layer; its drawing and geometry also on Linux
cd ui-src && npx svelte-check --tsconfig ./tsconfig.json --threshold error
phase-cli selftest                            # MCP on a simulated desktop
phase-cli selftest --real                     # MCP on your screen; it only looks
phase-cli demo --shots shots                  # drives a Notepad that it starts itself
```

To see the interface without Windows: `cargo run -p phase-app --bin phase -- engine --headless --fake`, then open the printed port with its token.

While you work on phase, set `PHASE_HOME` to an empty folder. Then your own settings, routes and logs stay out of it.

## Where things are

[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) is the tour. In short:

| You want to | Look in |
|---|---|
| add a phrase | `crates/phase-engine/src/instant.rs` (keys, scrolling, clock), `quick.rs` (apps, folders, sites) |
| add or change a skill | `skills/`, see [docs/SKILLS.md](docs/SKILLS.md) |
| support another MCP client | `crates/phase-engine/src/clients.rs`, and a section in `docs/CONNECT.md` |
| change the bar | `ui-src/src` |
| change texts | `ui-src/src/lib/i18n.ts` |

## What we ask for

- **Texts in English and Turkish.** If you know only one of them, say so in the pull request; somebody will add the other.
- **A test with it.** For a phrase, that is one line in the table of the file's tests.
- **Nothing gets past the safety check.** A new action that sends, deletes, pays or writes goes through `safety.rs`.
- **No new network traffic** without a word in [docs/PRIVACY.md](docs/PRIVACY.md) and a way to switch it off.
- **No private data** in code, tests, logs, screenshots or commit messages. Make up names for examples.
- **Tool schemas stay simple.** No `anyOf`, `$ref`, `default` and the like: some clients refuse them. `phase-cli selftest` checks this.
- **phase works like a person.** It types an address into the browser and opens apps from Start, so that you can follow it. No hidden shell commands.

Contributions are under the [MIT licence](LICENSE) and the short [contributor agreement](CLA.md): you keep the copyright in what you wrote, and contributing does not make you a co-owner of phase. You agree by ticking the box in the pull request.

## A release

1. Add a section to `CHANGELOG.md`.
2. `git tag phase-1 && git push origin phase-1`, with the right number.
3. GitHub builds the files, writes `SHA256SUMS`, attests them and leaves a draft release.
4. Download it, try it on a real PC, then publish it.

Good behaviour: [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md). Security problems: [SECURITY.md](SECURITY.md), not an issue.
