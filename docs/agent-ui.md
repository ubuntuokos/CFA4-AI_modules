# Agent UI core (`cfa4-agent-ui`)

Phase F1 of CFA4-AG-UI-INTEGRATION-001 (the plan is in the CFA4-Plans repository).
The crate turns what an agent sends into data CFA4 can draw. It does no I/O, starts
no process and runs nothing an agent wrote. The Qt6 renderer (F2), the action and
approval path (F3) and the gateway (F4) are later phases.

## Parts

| Module | What it does |
|---|---|
| `agui` | AG-UI 1.0: the 31 events, schema enforcement, chunk expansion, order verification, the message / state / activity reducer (`Session`) |
| `a2ui` | A2UI 1.0 `agent_to_renderer` messages into surface commands |
| `surface` | `SurfaceStore`: the component list and data model of each surface, versioned; every message applies completely or not at all |
| `catalog` | CFA4 catalog version 1: the components the renderer knows |
| `patch` | JSON Pointer and atomic RFC 6902 patch with a size budget |
| `bridge` | An A2UI message inside an AG-UI `CUSTOM` event named `cfa4.ui.a2ui.v1` |

## Pinned specifications

| File | Commit | SHA-256 |
|---|---|---|
| AG-UI `spec/1.0/schema.json` | `3cd41f92` | `4b5c93226838a0e72d88e6c5df20633c686c49fcb75d9be2815c6cbf9e48e71a` |
| A2UI `agent_to_renderer.json` | `f0c7a699` | `d15e9233bffd8a73f7e5b043a2b095eb5418d5779364b45db30a2f9ce70c3b61` |
| A2UI `catalogs/basic/v1/catalog.json` | `f0c7a699` | `4d625000da803693b778473ccb72c85d5f975a84cab2c175b6117e8d27c123db` |

`src/agui/schema.rs` and `event.rs` were written from a field table of the pinned
schema; change them together when the pin moves, and rerun the conformance tests.

## Rules for untrusted input

* Sizes, depth, counts and expanded component instances are bounded (`Limits`).
* Unknown events, union members and properties are removed with a warning; a
  wrong type or a broken order ends the stream.
* A component CFA4 cannot or must not draw becomes an error card with the reason.
* `openUrl` is refused. Password, key and secret fields are refused.
* Only the catalog's function names are accepted; nothing is evaluated here.

## Deviations and open items

* AG-UI: the reference client's translators for pre-1.0 shapes are not
  implemented (four `era-*` conformance fixtures are not run). An unknown value of
  a closed set (for example a message role) is fatal, as the conformance corpus
  requires. `AgentCapabilities` comes with the gateway (F4).
* A2UI: custom SVG icon paths are shown as error cards. Client functions
  (`required`, `regex`, `formatString`, …) are only checked by name; the renderer
  evaluates them (F2). `callRendererFunction` and `agentFunctionResponse` give a
  warning.
* Identifiers are checked with an approximation of UAX #31.
* The CFA4 native adapter is not part of F1.

## Tests

`cargo test -p cfa4-agent-ui --release`: the pinned donor vectors in `tests/data/`
and hostile-input cases. Fuzz targets `agent_agui` and `agent_a2ui` are in
[`fuzz/`](../fuzz/README.md).

## Actions, restore and catalog 2 (F3, this repository's part)

* `action::handle` takes an interaction (component, template scope, the
  surface version the person saw) and reads its meaning from the stored
  surface. The outcomes are local state, a message to the agent, a renderer
  function, or a **request** for an engine command. None of them approves
  anything.
* A button asks for a command with the event `cfa4.command` and the context
  `{"command": "<literal name>", "input": {…}}`. The name must be in the
  agent's manifest; the host still runs it through `ToolHost` and
  `cfa4-approval`.
* Refused: an older surface version, another project's surface, a component
  that is not drawn, a value of the wrong kind.
* `Surface::snapshot` / `SurfaceStore::restore` and the `ai.surface` table
  (`cfa4-ai-store`, schema v18) keep the latest version per project, job and
  surface. A restore checks every component again.
* Catalog 2 adds `Table`, `Chart`, `JobStatus`, `ToolCall`, `AgentTree`,
  `Image`, `Video`, `AudioPlayer`. Media take only `cfa4-asset:<id>` written
  out; the job views take only an identifier, their content comes from the host.

Not in this repository: the host wiring (`serve`, `ToolHost`, approval), the
native approval widgets, the "made by AI" frame and the Qt6 widgets of
catalog 2.
