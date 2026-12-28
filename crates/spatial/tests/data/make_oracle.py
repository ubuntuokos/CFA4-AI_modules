"""Writes oracle.json: random boxes and what Supervision and pycocotools make of them.

A development tool, not part of CFA4. It needs numpy, supervision and pycocotools in a separate
environment; the versions used are recorded in the file. Usage: python -I make_oracle.py oracle.json
"""

import contextlib
import io
import json
import sys
from importlib.metadata import version

import numpy as np
import supervision as sv
from pycocotools.coco import COCO
from pycocotools.cocoeval import COCOeval

rng = np.random.default_rng(20261228)


def boxes(n: int, clusters: int) -> np.ndarray:
    """n boxes (x, y, w, h) that crowd around a few places, so many overlap."""
    centres = rng.uniform(100, 900, (clusters, 2))
    at = centres[rng.integers(0, clusters, n)] + rng.normal(0, 12, (n, 2))
    size = rng.uniform(40, 120, (n, 2))
    return np.round(np.hstack([at - size / 2, size]), 3)


def suppression() -> list[dict]:
    out = []
    for n, iou, same_class in [(40, 0.5, True), (40, 0.5, False), (120, 0.3, True), (120, 0.7, False), (300, 0.45, True)]:
        xywh, score, cls = boxes(n, max(4, n // 12)), rng.permutation(n) / n, rng.integers(0, 3, n)
        xyxy = np.hstack([xywh[:, :2], xywh[:, :2] + xywh[:, 2:]])
        found = sv.Detections(xyxy=xyxy, confidence=score, class_id=cls, data={"at": np.arange(n)})
        kept = sorted(int(i) for i in found.with_nms(threshold=iou, class_agnostic=not same_class).data["at"])
        out.append({"iou": iou, "same_class": same_class, "boxes": xywh.tolist(), "scores": score.tolist(), "classes": cls.tolist(), "kept": kept})
    return out


def lines() -> list[dict]:
    """Random walks over a line. Supervision's "in" and "out" are counted per crossing."""
    out = []
    for _ in range(30):
        ends = np.round(rng.uniform(200, 800, (2, 2)), 1)
        middle = ends.mean(axis=0)
        path = np.round(middle + np.cumsum(rng.normal(0, 60, (60, 2)), axis=0), 2)
        zone = sv.LineZone(sv.Point(*ends[0]), sv.Point(*ends[1]), triggering_anchors=[sv.Position.CENTER])
        marks = []
        for frame, (x, y) in enumerate(path):
            one = sv.Detections(xyxy=np.array([[x - 10, y - 10, x + 10, y + 10]]), class_id=np.array([0]), tracker_id=np.array([1]))
            crossed_in, crossed_out = zone.trigger(one)
            if crossed_in[0] or crossed_out[0]:
                marks.append([frame, "in" if crossed_in[0] else "out"])
        out.append({"line": ends.tolist(), "path": path.tolist(), "crossings": marks})
    return out


def precision() -> dict:
    truth, found = [], []
    for image in range(12):
        reference = boxes(14, 8)
        for b in reference:
            truth.append({"id": len(truth) + 1, "image_id": image, "category_id": int(rng.integers(1, 5)), "bbox": b.tolist(),
                          "area": float(b[2] * b[3]), "iscrowd": int(rng.random() < 0.08)})
        for t in truth[-14:]:
            for _ in range(int(rng.integers(0, 4))):
                moved = np.array(t["bbox"]) + rng.normal(0, 5, 4)
                right = rng.random() < 0.85
                found.append({"image_id": image, "category_id": t["category_id"] if right else int(rng.integers(1, 5)),
                              "bbox": np.round(moved, 3).tolist(), "score": float(np.float32(rng.random()))})
    names = [{"id": i, "name": f"c{i}"} for i in range(1, 5)]
    file = {"images": [{"id": i, "file_name": f"{i}.png"} for i in range(12)], "annotations": truth, "categories": names}
    with contextlib.redirect_stdout(io.StringIO()):
        coco = COCO()
        coco.dataset = file
        coco.createIndex()
        run = COCOeval(coco, coco.loadRes([dict(f) for f in found]), "bbox")
        run.evaluate()
        run.accumulate()
        run.summarize()
    # precision: overlap × recall × class × area (0: all) × most predictions (2: 100)
    table = run.eval["precision"][:, :, :, 0, 2]
    return {"file": file, "predictions": found, "map": float(run.stats[0]), "map50": float(run.stats[1]),
            "ap": [float(table[:, :, c].mean()) for c in range(4)], "ap50": [float(table[0, :, c].mean()) for c in range(4)]}


result = {"made_with": {p: version(p) for p in ("supervision", "pycocotools", "numpy")}, "nms": suppression(), "lines": lines(), "coco": precision()}
with open(sys.argv[1], "w", encoding="utf-8") as f:
    json.dump(result, f, separators=(",", ":"))
    f.write("\n")
