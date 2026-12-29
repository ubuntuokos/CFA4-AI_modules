# cfa4-spatial

Deterministic operations on the [spatial data contract](../spatial-model/README.md) (layer L2,
[`CFA4-SPATIAL-MOTION-INTELLIGENCE-001`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-SPATIAL-MOTION-INTELLIGENCE-001.md)
chapter 5.2, step SMI-3). Status: **`ops` is done as a library; no command, panel or model uses it yet** (the editor side
is SMI-4 and later; motion, relations and joining tracks are SMI-6). No file access, model, GPU or network.

| Module | What it does |
|---|---|
| `ops::filter`, `nms`, `merge` | which detections to keep, by score, class, area and overlap; they return positions and never delete |
| `ops::tile` | covers a large image with overlapping tiles and puts the detections back into source pixels |
| `ops::zone` | enter, exit, stay and line crossing events of tracks, on the exact frame; totals per zone |
| `ops::metrics` | COCO average precision, precision / recall / F1, confusion matrix |
| `ops::coco` | reads the boxes of a COCO annotation file as the reference |

Rules worth knowing:

- **Overlap uses upright boxes.** A turned box or a polygon counts with the box around it.
- **Order.** The higher score wins; with equal scores the lower id. Detections of different images or coordinate frames
  never meet.
- **Zones** use one point of the box (the middle of the lower edge by default). The edge is inside. A track first seen
  inside a zone gives a stay but no entry, and after a gap longer than `max_gap` nothing is claimed about the time between.
- **Lines** are crossed where the path meets the line, between its ends.
- **Unknown is `None`**, not 0: the precision of a class nobody predicted, or the mAP without a reference.

## Checked against

`tests/oracle.rs` compares with recorded results of Supervision 0.31.0 (NMS, line crossings) and pycocotools 2.0.11 (mAP)
on random boxes made by `tests/data/make_oracle.py`. Neither is a dependency, and no code of theirs is used.

Known difference from Supervision: it ignores a point that is not beside the line's own length, so it can miss a path that
crosses the line at a slant near its end. The comparison covers each walk up to the first such point.

Tests: `cargo test -p cfa4-spatial`.
