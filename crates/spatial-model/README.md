# cfa4-spatial-model

The spatial data contract (layer L2, [`CFA4-SPATIAL-MOTION-INTELLIGENCE-001`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-SPATIAL-MOTION-INTELLIGENCE-001.md)
chapter 6, step SMI-1). Status: **the types and their checks are done; nothing produces or reads a document yet**
(the operations are SMI-3, the editor side SMI-2 and later).

One `SpatialDocument` holds what one analysis run found in one media stream: detections, trajectories, motion
segments, relations, events, references to large files and an optional scene. It is plain data: no file access, no GPU,
no model, no project types.

- **Always checked.** `from_json` and `to_json` validate; a refused document names the field (`detections[3]`) and the
  reason. Sizes, counts, numbers and references are bounded, so a damaged file gives an error, never a panic.
- **Coordinates.** Every shape and trajectory names its `CoordinateFrame`. Image spaces are source pixels or a
  normalised image (origin top left, Y down). The world is right-handed, Y up; a camera looks along −Z. A space without a
  known scale is `unscaled` and is never shown as metres.
- **Time.** The frame number and the `cfa4_time::Tick` are both stored; with a variable frame rate the tick decides.
- **Tracks.** A `TrackKey` is run + stream + number, so tracks of two runs can't be mixed up. Only a scene joins
  tracks of several streams.
- **Large data** (masks, depth maps, point clouds, splats) is a SHA-256 reference, never inline and never a path.
- **Camera poses are not here.** A scene names the project's camera entity; there is no second pose schema.
- **No identity.** There is no face or person field; joining tracks is by motion and size only.
- **Versions.** `SCHEMA_VERSION` is 1. A field may be added without a new version (readers ignore unknown fields); a
  change of meaning needs a new version. A newer document is reported as such, not as damaged.
- `project_uuid` is optional until projects carry a stable id; a document without it must not be stored beyond the
  session.

`serde_json`'s `float_roundtrip` is switched on: a coordinate reads back as exactly the number that was written.

Tests: `cargo test -p cfa4-spatial-model`.
