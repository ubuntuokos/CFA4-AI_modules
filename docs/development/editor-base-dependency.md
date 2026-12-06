# Az AI_modules függése a CFA4-editortól (AI-MOVE-1)

Terv: [`docs/plans/CFA4-AI-MODULES-ATHELYEZES-001.md`](../plans/CFA4-AI-MODULES-ATHELYEZES-001.md) §3, 1. fázis (jóváhagyva, István, 2026-12-06).

- Az AI_modules egyirányban függ az editortól; az editor csak a `cfa4-sdk` worker-protokollján át éri el az AI-t.
- A függés **rögzített commitra** mutat (`Cargo.toml`, `cfa4-time-ed`), soha nem `latest`-re vagy ágra. A commit cseréje külön PR.
- Egyetlen git-forrás engedett: `https://github.com/ubuntuokos/CFA4-editor` (`deny.toml`, `allow-git`).
- Csak a `cfa4-time` megy így: nincs cfa4-függése. A `cfa4-project` zárlata a `cfa4-media`-t és a kodekeket is behúzná, ezért az új worker nem használja; a protokoll JSON-típusait saját vékony típusok írják le.
- A régi, helyi `crates/*` másolatok ebben a fázisban nem változnak. A #68 (teljes editor-másolat) nyitva marad, István döntéséig nem olvad be.
