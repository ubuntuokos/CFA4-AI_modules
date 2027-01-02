# cfa4-skills

The engine side of agent skills (SKILLEVALUATOR P1; plan `https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-AI_modules/docs/plans/CFA4-DEV-NVIDIA-SKILLEVALUATOR-001-HATRALEVO-TELJES-TERV-1.0.md`, P-Q1). A thin façade over the
Python entry point `python -m cfa4_devtools.skillqa <verb> … --json`: the policy and the gate logic live only there.

- `runner`: starts the entry point in its own process group, cleared environment, no stdin/stderr, time and output limits; a hang, crash, garbage or oversized answer is a `SkillsError`.
- `envelope`: parses and checks `cfa4.skillqa.result/1`; texts lose control and bidi characters.
- `registry`: read-only view of `<root>/<input_sha256>/{manifest.json,state.jsonl,reports/}` (list, newest report checked against the report schema's required fields). Never writes.
- `state`: `skill_state(root, id)` projects the registry to the router's `ACCEPTED` / `QUARANTINED` / `REJECTED` (schema `cfa4.skillqa.state/1`). `ACCEPTED` needs a person's activation without override after a PASS or WARN gate and a stored report that passes; a reviewer's `REJECT` is `REJECTED`; the engine command `skill.state {"id": <full sha256>}` returns this view; anything unreadable or unknown is `QUARANTINED`.
- `load`: `load(root, id)` returns the `SKILL.md` text with `input_sha256` and `report_id`, only for an `ACCEPTED` skill with a stored report whose registry copy still hashes to the approved id (at most 64 KiB, control and bidi characters removed). No other file is ever returned.

The engine commands (`crates/engine/src/skills.rs`): `skill.import`, `validate`, `scan`, `gate`, `activate`, `deactivate`, `quarantine`, `release`, `delete`, `report`, `list`.
`activate` and `release` need `confirm: true`. Environment: `CFA4_SKILLQA_PYTHON` (default: an installed package's `/usr/bin/python3`; only in a checkout `.venv/bin/python`), `CFA4_SKILLQA_PYTHONPATH`, `CFA4_SKILLS_HOME`.

The test `tests/real_entry_point.rs` runs the real entry point when those variables are set, and says "skipped" otherwise.
No `unsafe`, no network, no skill is ever executed.

The Qt window (Tools ▸ Skill Manager…, `python/cfa4_qt/panels/skills.py`) uses only these `skill.*` commands. Its activate, release, delete and install buttons are `human_only`.
