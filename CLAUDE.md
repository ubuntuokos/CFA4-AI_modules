@AGENTS.md

# CFA4 — instructions for agents

**CFA4 notice:** CFA4 is a Linux-only derivative of an upstream open-source video editor (see `NOTICE`).
The binding rules are in [`AGENTS.md`](AGENTS.md) (the core, loaded above) and its detail files in `docs/rules/`; setup is in
[`docs/development/linux.md`](docs/development/linux.md); the owner's reference machine (hardware, OS, GPUs, measurement
notes) is in [`docs/development/reference-machine.md`](docs/development/reference-machine.md). The inherited engineering context below does not
override them (pure-Rust-only frontends, upstream release processes, macOS/Windows/WASM targets). The editor GUI is the
Qt 6 / PySide6 frontend in `python/cfa4_qt/` ([`docs/qt-gui.md`](docs/qt-gui.md)); all new UI work goes there. The egui
frontend was removed on 2026-12-24 at the owner's explicit order (`crates/ui-egui`, `apps/cfa4`, `vendor/cfa4-libs/ui`; record and open rows: [`docs/qt-parity.md`](docs/qt-parity.md)); `git revert` restores it.

## Start every session here
`plan/` is maintainer-local (gitignored, not in the repo). Each step names the public equivalent to use if you don't have it.
0. Read [`docs/development/reference-machine.md`](docs/development/reference-machine.md) (the owner's reference machine and measurement rules; [`AGENTS.md`](AGENTS.md), owner decision 2026-11-02). Never ask the owner for machine data.
1. Read `plan/STATUS.md` (current milestone, next unchecked task, blockers). Public: [`ROADMAP.md`](ROADMAP.md), then [`docs/gaps.md`](docs/gaps.md) (ranked shortfalls) and [`docs/roadmap.md`](docs/roadmap.md) (current focus).
2. Read the task in `plan/execution-plan.md` §3, the relevant section of `plan/architecture.md`, and the README/docs of the crate you touch. Public: [`docs/architecture.md`](docs/architecture.md), [`docs/contributing.md`](docs/contributing.md), [`docs/testing.md`](docs/testing.md). Visual/behaviour reference: `plan/premiere/` (local only, never committed).
3. Follow the autonomous operation protocol (`plan/execution-plan.md` §7; public summary: [`docs/agents.md`](docs/agents.md) §5–7) **inside your own project** (owner decision, 2026-10-31): the owner-approved plan, ADR or issue your session was started on. Within it, pick the next task yourself in a logical order; **never take a task from another project**. Report an overlap or conflict with another project to the merge coordinator ([`docs/coordination.md`](docs/coordination.md) §2.8); the owner and the coordinator decide together, and that decision stands. Development starts only on an owner-approved plan, and a plan change (including one you ask for) stops the work until the owner approves it ([`docs/coordination.md`](docs/coordination.md) §2.10). Inside the approved plan, don't stop to ask unless it lists the decision as the user's.

## Non-negotiables
**[`AGENTS.md`](AGENTS.md) (the core) is loaded automatically at the top of this file; when the two disagree, it wins.** Its detail files in `docs/rules/` are just as binding (R0.5).
- **The rules in [`AGENTS.md`](AGENTS.md)** and its detail files, each kept only there: never crash
  ([`docs/rules/never-crash.md`](docs/rules/never-crash.md); outranks feature work), assets and attribution, fonts and
  clean-room ([`docs/rules/assets.md`](docs/rules/assets.md); `cargo xtask assets`), and licence, media backends,
  GStreamer and GPU vendor neutrality ([`docs/rules/platform.md`](docs/rules/platform.md)).
- **Fonts, in practice:** `CFA4_FONTS_DIR=/path/to/extra-fonts` is read by the Qt GUI and the engine (Japanese in the UI
  and titles). Tests on its glyphs skip when it is empty, so run the gates with and without `CFA4_FONTS_DIR` when
  you touch fonts.
- **Rust first** in the product. A non-Rust component (C, C++…) is allowed unless it slows CFA4 down, and may be ported to Rust step by step in later releases (owner decision 2026-11-07, `docs/rules/platform.md`). OS media APIs only via Rust bindings in `crates/platform` (`docs/rules/never-crash.md` §0.3,
  `docs/adr/0001-platform-ffi.md`), optional, behind traits, with our decoders as the fallback. The exceptions
  (FFmpeg, GStreamer via the `cfa4-route` router) are in `docs/rules/platform.md`. GStreamer build/test:
  `cargo test -p cfa4-gstreamer --features gstreamer` (needs `libgstreamer1.0-dev`, `libgstreamer-plugins-base1.0-dev`).
- **Layering** ([`docs/architecture.md`](docs/architecture.md) §1, enforced by `cargo xtask layers`): nothing below L5 depends on egui/eframe/winit/rfd/cpal. L0 codec/container crates depend only on `cfa4-bitstream`. The Qt6 GUI is outside the Rust crates: it drives the engine only through `cfa4-cli serve` ([`docs/qt-gui.md`](docs/qt-gui.md)).
- **Exact time:** all time is `cfa4_time::Tick` (254 016 000 000/s). Never use f64 seconds for edit math.
- **Calendar time goes through `chrono`** (workspace dependency; owner decision 2026-11-03). Never hand-roll UTC/calendar conversion (days-to-date algorithms, leap-year math); a crate owns only its output format string. The one exception is range extension: past the years chrono can represent, shift the date by whole 400-year Gregorian cycles (146 097 days, after which the calendar repeats), let chrono compute the month and day, and add the cycles back to the year.
- **Everything is a command** (`crates/engine`): id, label, menu path, shortcut, params, enabled(), run(). UI, CLI, control channel and MCP all dispatch by id. **Exception:** a `human_only` command (approval and execution authorization of the Plan Review, [`ADR 0026`](https://github.com/ubuntuokos/CFA4-editor/blob/main/docs/adr/ADR-0026-human-only-parancsok.md), R5.12) is run only by the GUI's own user-gesture path; the other entry points refuse it.
- **Everything is agent-drivable:** every interactive widget registers an automation id; UI state is serde so the control channel can read/set it.
- **Quality gates** before every commit, as CI runs them: `cargo xtask ci` (= `cargo xtask fmt-check`, `cargo clippy --workspace --exclude cfa4-ui --all-targets --release -- -D warnings`, `cargo xtask layers`, `cargo xtask assets`), then the tests separately: `cargo test --workspace --exclude cfa4-ui --release`. The vendored `cfa4-ui` has its own test job (`scripts/dev/test-vendored-ui.sh`). `cargo xtask wasm` is opt-in legacy, not a gate (WASM is not a CFA4 target; [`docs/development/linux.md`](docs/development/linux.md)).
- **Python / Qt:** environment setup in [`docs/development/linux.md`](docs/development/linux.md) (`.venv`, `--require-hashes`). Checks as in CI: `.venv/bin/python -m ruff check python`, `.venv/bin/python -m mypy` (strict and blocking; files still to be fixed are on the shrink-only exception list in `pyproject.toml`, `docs/plans/CFA4-PY-TYPING-001.md`; a new file must pass) and `.venv/bin/python -m pytest -q python/tests --ignore=python/tests/test_qt_gui.py`; the Qt GUI tests (`test_qt_gui.py`) run but don't block until the Qt6 GUI is finished ([`docs/coordination.md`](docs/coordination.md) §3.4).
- **Commits:** one task id per commit (`M2.4: CABAC residual decoding`). Only green states. End messages with the attribution line required by the environment.
- **Usage budget** (owner decision 2026-10-31, #367): the project model is `opusplan` (`.claude/settings.json`). Start any task larger than a small fix in plan mode, so planning runs on Opus and execution on Sonnet. Run quality gates through the `cfa4-ci-runner` subagent and branch inventories through `cfa4-branch-lister` (both Haiku, read-only, `.claude/agents/`). PR evidence stays the unfiltered gate log.
  **GitHub API output** (owner decision 2026-11-21, #367): every `gh api` call that returns JSON selects only the fields it needs with `--jq` (e.g. `gh api "repos/OWNER/REPO/pulls?state=open&per_page=100" --jq '.[] | [.number, .head.ref, .title] | @tsv'`); never read a raw list or object response into the conversation (an unfiltered open-PR list is ~200 KB). When you need a long text field (an issue or PR body, a comment), fetch only that field of that one item.

## AI models on the development machine (owner decision 2027-01-02)
- Every model a development or test run downloads goes to `/opt/AI-modells/CFA4`, and nowhere else: not `~/.cache`, not `~/.local/share`, not `target/`, not `/tmp`. CFA4 uses that folder by itself when it exists.
- Other tools must be pointed at it before the first download: `CFA4_MODELS_DIR=/opt/AI-modells/CFA4`, `HF_HOME=/opt/AI-modells/CFA4/huggingface`, `TORCH_HOME=/opt/AI-modells/CFA4/torch`, `OLLAMA_MODELS=/opt/AI-modells/CFA4/ollama`, and an explicit target path for `curl`/`git clone`.
- If the folder is missing or not writable on the owner's machine, stop and ask; do not download somewhere else.

## Running and looking at the app
- **Qt6 GUI** (the editor; setup and options in [`docs/qt-gui.md`](docs/qt-gui.md)): `cargo build --release -p cfa4-cli`, then `.venv/bin/cfa4-qt --demo` (or `.venv/bin/cfa4-qt project.fcproj`). `.venv/bin/cfa4-qt --smoke --screenshot out.png` starts it, waits for the engine, saves a screenshot and quits.
- For UI work, **look at the result**: in the Qt6 GUI with `--smoke --screenshot`; compare with `plan/premiere/screenshots/` (maintainer-local; see [`docs/agents.md`](docs/agents.md) §3).
- Parallel agents: separate git worktrees and `CARGO_TARGET_DIR=target/agent-<name>`; keep every `Cargo.toml` valid at all times (the `crates/*` glob means one broken manifest breaks everyone).
- Test fixtures: generate with ffmpeg into `target/fixtures/` (never commit media). See [`docs/testing.md`](docs/testing.md).

# CFA4 (CinemaFundArchitecture4) — AI Agent Fejlesztési Szabályok

## 1. Célplatform és Architektúra
- **Célrendszer:** Linux x86_64 (`x86_64-unknown-linux-gnu`, R5.1); referenciagép: Ubuntu Studio 26.04 (AMD64), [`docs/development/reference-machine.md`](docs/development/reference-machine.md).
- **Tiltott platformok:** Tilos új Windows, macOS, FreeBSD, Android, ARM64 vagy RISC-V specifikus kódot, feltételes fordítást (`#[cfg(target_os = ...)]`) vagy csomagolást írni; a meglévő történeti kód auditált átdolgozásig maradhat ([`docs/rules/platform.md`](docs/rules/platform.md)).
- **Tervezési elvek:** Olvasd el és tartsd be a `VISION.md` és az `AGENTS.md` előírásait.

## 2. Szigorú Technológiai Verziók és Tiltólista (Elavult kód elleni védelem)

### Rust (Backend & Engine)
- **Verzió:** Kizárólag a `rust-toolchain.toml`-ban rögzített **Rust 1.97.1** szabványt használd.
- **Szabályok:** Ne használj elavult (`#[deprecated]`) standard könyvtári vagy külső crate API-kat. A `clippy.toml` és `deny.toml` szabályai kötelező érvényűek.
- **Upstream függetlenség:** Tilos az upstream projekt korábbi neveit, logóit vagy hivatkozásait használni (`python/tests/test_independence.py` ellenőrzi a tiltott neveket).

### GUI (PySide6 / Qt6)
- **Kötelező keretrendszer:** Kizárólag modern **PySide6 (Qt 6)** Widgets API-t használj.
- **TILTÓLISTA:**
  - Az `egui` felület csak hiba- és biztonsági javítást kap; új felület csak a Qt6 GUI-ba kerül (R5.7).
  - **TILOS** PyQt5, PyQt6 vagy PySide2 szintaxist használni.
  - **TILOS** elavult Qt5 metódusokat (pl. `exec_()`, `QDesktopWidget`, régi signal/slot szintaxis) alkalmazni. Használd a modern Qt6 megfelelőket (pl. `exec()`, `QScreen`).

### Python Eszközök
- **Környezet:** Minden Python parancsot kizárólag a `.venv/bin/` virtuális környezetből futtass.
- **Szabvány:** Modern Python típusannotációkat (type hints) használj a `pyproject.toml` beállításainak megfelelően.

### Média Backend
- **Az alap a saját Rust-motor (R5.2).** Ha FFmpeg kell: legalább a `packaging/ffmpeg-version.env` `CFA4_FFMPEG_MIN_VERSION` értéke, a CFA--ffmpeg kiadásából (R5.11); GStreamer csak rendszer szintű (LGPL-2.1-or-later). Mindkettő kizárólag a `cfa4-route` routeren át, az ADR 0002 és ADR 0005 döntések szerint.

---

## 3. Kötelező Önellenőrzési Protokoll (Verification Loop)

Minden kódmódosítás után, **mielőtt késznek jelentenéd a feladatot**, kötelezően futtasd le az alábbi parancsokat a terminálban, és javíts minden hibát vagy figyelmeztetést:

1. **Rust elavult kód és típusellenőrzés:**
   ```bash
   cargo clippy --workspace --exclude cfa4-ui --all-targets --release -- -D warnings
   ```
2. **Rust függőségek és licencek ellenőrzése:**
   ```bash
   cargo deny check
   ```
3. **Python / PySide6 ellenőrzés és függetlenségi teszt:**
   ```bash
   .venv/bin/python -m pytest python/tests/test_independence.py
   .venv/bin/cfa4-doctor --strict
   ```
4. **Teljes Linux validáció (nagyobb módosításoknál):**
   ```bash
   bash scripts/dev/verify-linux.sh
   ```

*Megjegyzés: Ha bármelyik fenti parancs elavult függvényhívásra (`deprecated`) figyelmeztet, azonnal írd át a kódot a legújabb támogatott API-ra!*
