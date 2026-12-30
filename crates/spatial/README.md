# cfa4-spatial

Deterministic operations on the [spatial data contract](../spatial-model/README.md) (layer L2,
[`CFA4-SPATIAL-MOTION-INTELLIGENCE-001`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-SPATIAL-MOTION-INTELLIGENCE-001.md)
chapter 5.2, steps SMI-3, SMI-6 and SMI-9). Status: **done as a library; no command, panel or model uses it yet** (the editor
side is SMI-4, 5 and 7). No file access, model, GPU or network.

| Module | What it does |
|---|---|
| `ops::filter`, `nms`, `merge` | which detections to keep, by score, class, area and overlap; they return positions and never delete |
| `ops::tile` | covers a large image with overlapping tiles and puts the detections back into source pixels |
| `ops::zone` | enter, exit, stay and line crossing events of tracks, on the exact frame; totals per zone |
| `ops::metrics` | COCO average precision, precision / recall / F1, confusion matrix |
| `ops::coco` | reads the boxes of a COCO annotation file as the reference |
| `motion` | a smooth trajectory with speed and error, stretches of one kind of motion, and removing the camera's motion |
| `relations` | left, right, overlapping, in front, behind, approaching and receding, for every pair of tracks |
| `scene_events` | an object appears, disappears, stops or nears another one |
| `depth` | the input of a depth model from an RGB picture; what a depth map says about a box: which is in front, and the distance when it can be known |
| `lift` | a box, its distance and a calibrated camera become a position in space with its covariance |
| `join` | proposes which tracks are one object that was hidden for a while; it changes nothing |

Rules worth knowing:

- **Overlap uses upright boxes.** A turned box or a polygon counts with the box around it.
- **Order.** The higher score wins; with equal scores the lower id. Detections of different images or coordinate frames
  never meet.
- **Zones** use one point of the box (the middle of the lower edge by default). The edge is inside. A track first seen
  inside a zone gives a stay but no entry, and after a gap longer than `max_gap` nothing is claimed about the time between.
- **Lines** are crossed where the path meets the line, between its ends.
- **Motion** is fitted to the real sample times, so a variable frame rate is fine. A speed or a turn within twice its own
  error counts as none. The uncertainty comes from the scatter of the samples, never below an assumed half pixel.
- **Camera motion** can be removed exactly while the camera only turns or zooms. If it moves, the object's distance is
  needed too; without it the answer is `None`, and the motion stays "on the picture". The camera is a pinhole without lens
  distortion.
- **In front and behind** need distances; approaching and receding are about the picture, not the depth.
- **Joining tracks** compares motion and size only, never the look of the object or a person's identity.
- **Metres only with a reason:** a metric model, one known distance for a scale-only model, or two for an inverse
  (affine) one. Otherwise the answer is unscaled, or only the order of the objects.
- **The depth model is not here.** Its input size, mean, deviation and meaning come from its registry entry. No model
  has been run through `depth` yet, and the resize (a triangle filter) was not compared with any model's own code.
- **Unknown is `None`**, not 0: the precision of a class nobody predicted, or the mAP without a reference.

## Checked against

`tests/oracle.rs` compares with recorded results of Supervision 0.31.0 (NMS, line crossings) and pycocotools 2.0.11 (mAP)
on random boxes made by `tests/data/make_oracle.py`. Neither is a dependency, and no code of theirs is used.

Known difference from Supervision: it ignores a point that is not beside the line's own length, so it can miss a path that
crosses the line at a slant near its end. The comparison covers each walk up to the first such point.

Tests: `cargo test -p cfa4-spatial`.
