@AGENTS.md

# CFA4 — instructions for agents

**CFA4 notice:** CFA4 is a Linux-only derivative of an upstream open-source video editor (see `NOTICE`).
The binding rules are in [`AGENTS.md`](AGENTS.md) (the core, loaded above) and its detail files in `docs/rules/`; setup is in
[`docs/development/linux.md`](docs/development/linux.md); the owner's reference machine (hardware, OS, GPUs, measurement
notes) is in [`docs/development/reference-machine.md`](docs/development/reference-machine.md). The inherited engineering context below does not
override them (pure-Rust-only frontends, upstream release processes, macOS/Windows/WASM targets). The editor GUI is the
Qt 6 / PySide6 frontend in `python/cfa4_qt/` ([`docs/qt-gui.md`](docs/qt-gui.md)); all new UI work goes there. The egui
frontend (`crates/ui-egui`) stays only until the Qt6 GUI does everything it does ([`docs/qt-parity.md`](docs/qt-parity.md)).

## Start every session here
`plan/` is maintainer-local (gitignored, not in the repo). Each step names the public equivalent to use if you don't have it.
0. Read [`docs/development/reference-machine.md`](docs/development/reference-machine.md) (the owner's reference machine and measurement rules; [`AGENTS.md`](AGENTS.md), owner decision 2026-11-02). Never ask the owner for machine data.
1. Read `plan/STATUS.md` (current milestone, next unchecked task, blockers). Public: [`ROADMAP.md`](ROADMAP.md), then [`docs/gaps.md`](docs/gaps.md) (ranked shortfalls) and [`docs/roadmap.md`](docs/roadmap.md) (current focus).
2. Read the task in `plan/execution-plan.md` §3, the relevant section of `plan/architecture.md`, and the README/docs of the crate you touch. Public: [`docs/architecture.md`](docs/architecture.md), [`docs/contributing.md`](docs/contributing.md), [`docs/testing.md`](docs/testing.md). Visual/behaviour reference: `plan/premiere/` (local only, never committed).
3. Follow the autonomous operation protocol (`plan/execution-plan.md` §7; public summary: [`docs/agents.md`](docs/agents.md) §5–7) **inside your own project** (owner decision, 2026-10-31): the owner-approved plan, ADR or issue your session was started on. Within it, pick the next task yourself in a logical order; **never take a task from another project**. Report an overlap or conflict with another project to the merge coordinator ([`docs/coordination.md`](docs/coordination.md) §2.8); the owner and the coordinator decide together, and that decision stands. Development starts only on an owner-approved plan, and a plan change (including one you ask for) stops the work until the owner approves it ([`docs/coordination.md`](docs/coordination.md) §2.10). Inside the approved plan, don't stop to ask unless it lists the decision as the user's.

## Non-negotiables
**Read [`AGENTS.md`](AGENTS.md) first; its rules override everything here.**
- **Never crash** ([`AGENTS.md`](AGENTS.md) §0). People depend on CFA4; a crash loses their work, so this outranks feature work. No `unwrap`/`expect`/`panic!`/`unreachable!`/`todo!`/`unimplemented!` or `unsafe` outside tests: return `Result<T, E>` and propagate with `?` (`ok_or`, `let … else`, `if let`). Treat every number from media, project files, presets or CLI/MCP/control params as hostile: `get()` instead of `[i]`, checked/saturating math, no division by possibly-zero values, capped allocations, bounded recursion. `lock().unwrap_or_else(PoisonError::into_inner)`; background jobs run under `catch_unwind`. The panic hook + UI `catch_unwind` (`crates/ui-egui/src/crash.rs`) are the last-resort guard, not a licence. Every crash fix gets a regression test that panicked before. In particular (§1): never use Adobe iconography, images or any other Adobe asset. Every asset must be openly licensed (OSS / public domain / Creative Commons, or original work by a contributor) and must have a `<file>.attribution` sidecar plus an entry in `ATTRIBUTION.md`. `cargo xtask assets` enforces this.
- **Fonts** live in an external font directory, never in this repo (no new font files here; [`AGENTS.md`](AGENTS.md) §1.9). Build with them: `CFA4_FONTS_DIR=/path/to/extra-fonts cargo run -p cfa4` (`crates/text/build.rs` embeds them as `cfa4_text::fonts::CFA4_FONTS`, used for Japanese in the UI and titles). Unset, `CFA4_FONTS` is empty and everything must still build, test and run; never add extra-fonts to a `Cargo.toml`. Tests on its glyphs skip when it is empty, so run the gates with and without `CFA4_FONTS_DIR` when you touch fonts.
- **Clean-room.** Never read/disassemble anything inside Adobe app bundles (names/listings only). Never copy Adobe icons, presets, LUTs, fonts. CFA4 is GPL-3.0-or-later: GPL-3.0-compatible code may be reused with intact headers and a register entry (`docs/licensing.md` §3, §5); never GPL-2.0-only (HandBrake), AGPL or proprietary code in CFA4's own code (AGPL-3.0 only as an optional, separate-process worker: `docs/licensing.md` §3, owner decision 2026-11-22); dependencies must pass `cargo deny check licenses`. The FFmpeg backend (`cfa4-ffmpeg`) is part of the released packages (owner decision 2026-10-25, ADR 0005); ffmpeg/ffprobe binaries are also used as external test oracles / fixture generators.
- **Rust first** in the product. A non-Rust component (C, C++…) is allowed unless it slows CFA4 down, and may be ported to Rust step by step (owner decision 2026-11-07). OS media APIs only via Rust bindings in `crates/platform` (hardware decoding; the one crate allowed `unsafe`, see `AGENTS.md` §0.3 and `docs/adr/0001-platform-ffi.md`), optional, behind traits, with our decoders as the fallback. **CFA4 exceptions:** FFmpeg and GStreamer (`crates/gstreamer`, safe gstreamer-rs API, no `unsafe`; [`docs/adr/ADR-0002-gstreamer-backend.md`](docs/adr/ADR-0002-gstreamer-backend.md)); since the 2026-10-25 owner decision the released packages are built with GStreamer (Ubuntu package dependency). Build/test it with `cargo test -p cfa4-gstreamer --features gstreamer` (needs `libgstreamer1.0-dev`, `libgstreamer-plugins-base1.0-dev`).
- **Layering** ([`docs/architecture.md`](docs/architecture.md) §1, enforced by `cargo xtask layers`): nothing below L5 depends on egui/eframe/winit/rfd/cpal. L0 codec/container crates depend only on `cfa4-bitstream`.
- **Exact time:** all time is `cfa4_time::Tick` (254 016 000 000/s). Never use f64 seconds for edit math.
- **Calendar time goes through `chrono`** (workspace dependency; owner decision 2026-11-03). Never hand-roll UTC/calendar conversion (days-to-date algorithms, leap-year math); a crate owns only its output format string. The one exception is range extension: past the years chrono can represent, shift the date by whole 400-year Gregorian cycles (146 097 days, after which the calendar repeats), let chrono compute the month and day, and add the cycles back to the year.
- **Everything is a command** (`crates/engine`): id, label, menu path, shortcut, params, enabled(), run(). UI, CLI, control channel and MCP all dispatch by id.
- **Everything is agent-drivable:** every interactive widget registers an automation id; UI state is serde so the control channel can read/set it.
- **Quality gates** before every commit, as CI runs them: `cargo xtask ci` (= `cargo xtask fmt-check`, `cargo clippy --workspace --exclude cfa4-ui --all-targets --release -- -D warnings`, `cargo xtask layers`, `cargo xtask assets`), then the tests separately: `cargo test --workspace --exclude cfa4-ui --release`. The vendored `cfa4-ui` has its own test job (`scripts/dev/test-vendored-ui.sh`). `cargo xtask wasm` is opt-in legacy, not a gate (WASM is not a CFA4 target; [`docs/development/linux.md`](docs/development/linux.md)).
- **Python / Qt:** environment setup in [`docs/development/linux.md`](docs/development/linux.md) (`.venv`, `--require-hashes`). Checks as in CI: `.venv/bin/python -m ruff check python`, `.venv/bin/python -m mypy` (strict and blocking; files still to be fixed are on the shrink-only exception list in `pyproject.toml`, `docs/plans/CFA4-PY-TYPING-001.md`; a new file must pass) and `.venv/bin/python -m pytest -q python/tests --ignore=python/tests/test_qt_gui.py`; the Qt GUI tests (`test_qt_gui.py`) run but don't block until the Qt6 GUI is finished ([`docs/coordination.md`](docs/coordination.md) §3.4).
- **Commits:** one task id per commit (`M2.4: CABAC residual decoding`). Only green states. End messages with the attribution line required by the environment.
- **Usage budget** (owner decision 2026-10-31, #367): the project model is `opusplan` (`.claude/settings.json`). Start any task larger than a small fix in plan mode, so planning runs on Opus and execution on Sonnet. Run quality gates through the `cfa4-ci-runner` subagent and branch inventories through `cfa4-branch-lister` (both Haiku, read-only, `.claude/agents/`). PR evidence stays the unfiltered gate log.
  **GitHub API output** (owner decision 2026-11-21, #367): every `gh api` call that returns JSON selects only the fields it needs with `--jq` (e.g. `gh api "repos/OWNER/REPO/pulls?state=open&per_page=100" --jq '.[] | [.number, .head.ref, .title] | @tsv'`); never read a raw list or object response into the conversation (an unfiltered open-PR list is ~200 KB). When you need a long text field (an issue or PR body, a comment), fetch only that field of that one item.

## Running and looking at the app
- **Qt6 GUI** (the editor; setup and options in [`docs/qt-gui.md`](docs/qt-gui.md)): `cargo build --release -p cfa4-cli`, then `.venv/bin/cfa4-qt --demo` (or `.venv/bin/cfa4-qt project.fcproj`). `.venv/bin/cfa4-qt --smoke --screenshot out.png` starts it, waits for the engine, saves a screenshot and quits.
- **egui app with the control server:** the server requires `CFA4_CONTROL_TOKEN` (64 hex characters), so set it first: `export CFA4_CONTROL_TOKEN="$(python3 -c 'import secrets; print(secrets.token_hex(32))')"`, then `cargo run -p cfa4 -- --control 9876` (protocol: [`docs/control-protocol.md`](docs/control-protocol.md)).
- For UI work, **look at the result**: in the Qt6 GUI with `--smoke --screenshot`, in the egui app via the control channel's `ui.screenshot`; compare with `plan/premiere/screenshots/` (maintainer-local; see [`docs/agents.md`](docs/agents.md) §3).
- Parallel agents: separate git worktrees and `CARGO_TARGET_DIR=target/agent-<name>`; keep every `Cargo.toml` valid at all times (the `crates/*` glob means one broken manifest breaks everyone).
- Test fixtures: generate with ffmpeg into `target/fixtures/` (never commit media). See [`docs/testing.md`](docs/testing.md).

# CFA4 (CinemaFundArchitecture4) — AI Agent Fejlesztési Szabályok

## 1. Célplatform és Architektúra
- **Célrendszer:** Kizárólag Ubuntu 26.04 x86_64 (AMD64).
- **Tiltott platformok:** Tilos Windows, macOS, FreeBSD, Android, ARM64 vagy RISC-V specifikus kódot, feltételes fordítást (`#[cfg(target_os = ...)]`) vagy csomagolást írni.
- **Tervezési elvek:** Olvasd el és tartsd be a `VISION.md` és az `AGENTS.md` előírásait.

## 2. Szigorú Technológiai Verziók és Tiltólista (Elavult kód elleni védelem)

### Rust (Backend & Engine)
- **Verzió:** Kizárólag a `rust-toolchain.toml`-ban rögzített **Rust 1.97.1** szabványt használd.
- **Szabályok:** Ne használj elavult (`#[deprecated]`) standard könyvtári vagy külső crate API-kat. A `clippy.toml` és `deny.toml` szabályai kötelező érvényűek.
- **Upstream függetlenség:** Tilos az upstream projekt korábbi neveit, logóit vagy hivatkozásait használni (`python/tests/test_independence.py` ellenőrzi a tiltott neveket).

### GUI (PySide6 / Qt6)
- **Kötelező keretrendszer:** Kizárólag modern **PySide6 (Qt 6)** Widgets API-t használj.
- **TILTÓLISTA:**
  - **TILOS** új kódot írni a régi `egui` felülethez (az örökölt `egui` kód kivezetés alatt áll).
  - **TILOS** PyQt5, PyQt6 vagy PySide2 szintaxist használni.
  - **TILOS** elavult Qt5 metódusokat (pl. `exec_()`, `QDesktopWidget`, régi signal/slot szintaxis) alkalmazni. Használd a modern Qt6 megfelelőket (pl. `exec()`, `QScreen`).

### Python Eszközök
- **Környezet:** Minden Python parancsot kizárólag a `.venv/bin/` virtuális környezetből futtass.
- **Szabvány:** Modern Python típusannotációkat (type hints) használj a `pyproject.toml` beállításainak megfelelően.

### Média Backend
- **Kötelező verziók:** Kizárólag **FFmpeg (a `packaging/ffmpeg-version.env` `CFA4_FFMPEG_MIN_VERSION` értéke vagy újabb)** és rendszer szintű **GStreamer (LGPL-2.1-or-later)** API-kat használj az ADR 0002 és ADR 0005 döntések szerint.

---

## 3. Kötelező Önellenőrzési Protokoll (Verification Loop)

Minden kódmódosítás után, **mielőtt késznek jelentenéd a feladatot**, kötelezően futtasd le az alábbi parancsokat a terminálban, és javíts minden hibát vagy figyelmeztetést:

1. **Rust elavult kód és típusellenőrzés:**
   ```bash
   cargo clippy --workspace --all-targets -- -D warnings
   ```
2. **Rust függőségek és licencek ellenőrzése:**
   ```bash
   cargo deny check
   ```
3. **Python / PySide6 ellenőrzés és függetlenségi teszt:**
   ```bash
   .venv/bin/pytest python/tests/test_independence.py
   .venv/bin/cfa4-doctor --strict
   ```
4. **Teljes Linux validáció (nagyobb módosításoknál):**
   ```bash
   bash scripts/dev/verify-linux.sh
   ```

*Megjegyzés: Ha bármelyik fenti parancs elavult függvényhívásra (`deprecated`) figyelmeztet, azonnal írd át a kódot a legújabb támogatott API-ra!*
