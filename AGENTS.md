# iced_remote

Two things live here:

1. A Rust library that runs any iced 0.14 `Application` or `Daemon` headless behind a
   control socket (Unix socket, Windows named pipe): offscreen hardware
   rendering, injected keyboard and mouse input, a widget inventory with
   addressable targets, waits, screenshots with crop/zoom/annotation, and
   video recording. Plus the `iced-remote` binary (`ctl` client, `sheet`
   contact sheets, `help`) and a demo app.
2. The `iced-design` skill plugin (`plugin/`, `.claude-plugin/`): iced desktop
   design guidance and headless verification; works alone or under the
   `impeccable` design skill (`reference/impeccable.md`).

## Module map

| File | Contents |
|---|---|
| `src/lib.rs` | public API: `Remote`, `run`, `is_headless`, `app_args`, `cli` |
| `src/remote.rs` | `Remote` builder, argv dispatch (`ctl` / `--headless` / windowed) |
| `src/args.rs` | host flags, `app_args` stripping |
| `src/protocol.rs` | command catalogue, `Command` by scope, request parser, option splitting |
| `src/reply.rs` | `Reply`: the only writer and reader of the `ok`/`err` prefix |
| `src/keys.rs` | `Keystroke`, key names and aliases, keyboard events |
| `src/target.rs` | target grammar, widget inventory nodes, filtering, node lines, match errors |
| `src/host.rs` | headless loop generic over `iced::Program` |
| `src/waits.rs` | `wait-idle`, `wait-for`, `wait-gone`: answers and deadlines |
| `src/interact.rs` | interactions planned as input events, pacing and reply, without a renderer |
| `src/channel.rs` | transport (Unix socket / named pipe), multi-line replies |
| `src/client.rs` | `ctl` client: connect retry, batch mode, path resolution |
| `src/image.rs` | PNG I/O, crop, zoom, annotation, screenshot pipeline and pixel limits, pointer sprite, contact sheet |
| `src/cli.rs`, `src/bin/iced-remote.rs` | standalone binary |
| `examples/demo.rs` | demo app exercising every protocol path |
| `examples/multiwin.rs` | daemon with two windows, for window selection |
| `examples/hero.rs` | task list staged for the README hero |
| `plugin/skills/iced-design/` | `SKILL.md` and `reference/*.md` |
| `scripts/smoke.sh` | end-to-end smoke: demo headless, every protocol path checked |
| `scripts/release-notes.sh` | CHANGELOG section of a version (release notes, checked) |
| `scripts/hero.sh`, `scripts/hero-compose.py` | regenerate `assets/hero.png` (needs Pillow) |
| `.github/workflows/ci.yml` | CI: Linux and Windows (clippy, test, smoke on tiny-skia), cargo-deny |
| `.github/workflows/release.yml` | release: on a `vX.Y.Z` tag, checks, CI, crates.io (Trusted Publishing), GitHub release |

## Gate

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
scripts/smoke.sh            # tiny-skia; `scripts/smoke.sh wgpu` for the GPU path
cargo deny --log-level error check
```

Windows compile check: `cargo check --target x86_64-pc-windows-gnu --all-targets`.
CI runs the smoke test on Windows too (named pipe transport).

Hooks: `git config core.hooksPath .githooks` (rustfmt check before commit).

## Headless rules

- Never drive the user's desktop: no xdotool, ydotool, Xvfb, desktop screenshots.
- Never run, signal or replace the user's installed binaries.
- Each instance gets its own socket (`/tmp/<app>-agent-N.sock`) and state dir.
- Start with `--headless --control <socket> &`, no sleep; `ctl` retries the
  connection for up to 5 s. A plain `&` host dies with the shell that started
  it: in a harness, start it as a background job or with `setsid`, or drive it
  in the same command. Drive with batches (`ctl <socket> - <<'EOF'`).
- Locate with `tree` or `screenshot --annotate`, act with `tap`; never guess
  coordinates from pixels. Small details via `screenshot --crop .. --zoom N`.
- End every instance with `quit`.

The skill's `reference/verify.md` is the full version for app work.

## Smoke test

`scripts/smoke.sh` builds the demo, starts it headless and checks the first
reply line of every command; extend it when a command or reply changes.

## Changes and releases

User-visible changes go into `CHANGELOG.md` under `[Unreleased]`. The release
checklist is `RELEASING.md`. A pushed `vX.Y.Z` tag publishes (`release.yml`).
`CONTRIBUTING.md` is the guide for outside contributors. `origin` is
github.com/griasdi/iced_remote.

## Commits

`type(scope): summary`, one line, max 60 chars, imperative. Types: feat, fix,
docs, chore, refactor, test, style, perf.

## Agent skills

### Issue tracker

Issues live in GitHub Issues on griasdi/iced_remote (`gh` CLI). See `docs/agents/issue-tracker.md`.

### Triage labels

The five default role labels, each named after its role. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: root `GLOSSARY.md` plus `docs/adr/`, created lazily. See `docs/agents/domain.md`.
