# SixM

An open-source multiplayer framework for GTA VI: a dedicated server, Lua resources, a client, a launcher and
server lists. Rust workspace plus a Tauri launcher and a static site. Pre-alpha, MIT.

**Nothing runs inside the game.** There is no in-game host. Do not write or document anything as if there were.

## Rules that are not negotiable

1. **No game content, ever.** No game files, keys, dumps, offsets, native names or ids, or anything taken from a
   game build. Do not reverse-engineer a game build, and do not help obtain one.
2. **Everything is SixM's own.** No code from FiveM/Cfx.re or from other GTA VI projects (ScriptHook VI, LARP,
   GIMZZY and the rest). SixM is not a plugin or mod of any of them. Reading their public docs to know how to
   *start* them as a separate program is the limit (`docs/runtimes.md`).
3. **Say only what is true.** A feature is "working" only if it works on `main` and has a test. Docs carry a
   tested / not tested table; keep it honest. The README, the website and the launcher never show made-up
   servers, names or player counts.
4. **Do not rename the product's terms:** server, resource, master list, console, native, runtime.

## Before you say a change is done

```powershell
cargo fmt --all --check
```

```powershell
cargo clippy --workspace --all-targets --locked -- -D warnings
```

```powershell
cargo test --workspace --locked
```

```powershell
cargo clippy --manifest-path launcher/src-tauri/Cargo.toml --locked -- -D warnings
```

CI runs exactly these on Windows and Linux. The launcher is its own workspace and is not covered by the first
three.

## Conventions

- Rust 1.80 is the minimum: no async closures, no newer std APIs.
- Comments and docs say what the code does and why, in plain words. No history ("changed from", "now uses").
- Tests are named as sentences: `a_failed_connection_says_why_and_the_launcher_stays_usable`.
- Tests never touch the public network. A launcher test writes `{"masters":[]}` as its settings first.
- Commit and push only when asked. Work on `main` unless told otherwise.

## Where to look

Load the skill that fits the task instead of reading the whole tree:

| Task | Skill |
|---|---|
| Crates, server, Lua runtime, build and test | `sixm-core` |
| Wire protocol, server lists, the master | `sixm-networking` |
| Launcher core, its window, runtimes | `sixm-launcher` |
| Anything about the game, natives, embedding | `sixm-game-integration` |
| The website and the community server list | `sixm-site` |

Product context is in `PRODUCT.md`; the roadmap is discussed in issue #12.
