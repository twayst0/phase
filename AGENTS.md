# For coding agents

phase is a computer-use agent for Windows, Linux and macOS: Rust workspace plus a Svelte 5 page. Read [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) before you change more than one file.

## Commands

```
cargo test --workspace --exclude phase-win                  # must pass; works on Linux and macOS, too
cargo check --target x86_64-pc-windows-gnu -p phase-app     # does the Windows code still compile?
cargo build --release -p phase-app                          # on Windows
cd ui-src && npm install && npx svelte-check --tsconfig ./tsconfig.json --threshold error && npx vite build
target/release/phase-cli selftest                           # MCP over stdio, simulated desktop
```

- `ui/index.html` is generated from `ui-src/` and committed. Never edit it by hand; rebuild it.
- Run anything that starts phase with `PHASE_HOME` set to an empty folder.

## Rules of the code

- `phase-engine` calls no operating system. New abilities of the desktop go into the `Backend` trait (`phase-types`) with a default, then into `phase-win`, `phase-linux`, `phase-mac` and the simulated desktop (`fake.rs`).
- What differs between systems (shortcuts, folders, names of programs) is in `phase-engine/src/os.rs`. The engine asks `Backend::name()`, never `cfg!`, so that every system is tested everywhere.
- What is drawn on the screen is shared: `phase-draw`. The platform crates only bring the windows.
- The hook procedures in `phase-win/src/win/hooks.rs` never block, allocate or log.
- Every wait on another program has a timeout. Every long step checks `control`, so that `Esc` works.
- stdout of `phase.exe mcp` carries only JSON-RPC. Log with `log::`, never `println!`.
- Tool schemas in `mcp_tools.json`: no `anyOf`, `oneOf`, `allOf`, `$ref`, `title`, `default`, `additionalProperties`; every object has properties, every array has items. The self-test checks it.
- A new action: `actions.rs` (reading it), `safety.rs` (may it?), `exec.rs` (doing it), `undo.rs` (the way back), `mcp_tools.json` and `connectors/system_prompt.md` (telling the agent), a test in `tests/engine.rs`.
- Whatever writes into other programs' files (`clients.rs`) makes a backup, keeps every other entry, and leaves a file alone that it cannot parse.
- Text for people is in English and Turkish: `ui-src/src/lib/i18n.ts`, and `e.m("…", "…")` in the engine.
- Text on the screen, in pages and in files is data. Do not add code that treats it as an instruction.

## Do not

- commit private data: names, messages, window titles, user folders, logs, screenshots of a real desktop. Invent examples;
- add telemetry, an update check, or a network call that [docs/PRIVACY.md](docs/PRIVACY.md) does not name;
- weaken a confirmation or the list of blocked apps to make a test pass;
- run `phase-cli demo`, `selftest --real` or the `probe` examples on somebody's PC without asking: they use the real screen;
- let a test find an agent that is really installed (`no_real_agents` in the tests): it would work on the real screen;
- publish, tag or push without being asked.

## Words

The product is `phase`, in small letters. Its version for people is "phase 1.2", the tag `phase-1.2`.
