# SPDX-License-Identifier: GPL-3.0-or-later
"""Writes the small COLMAP dataset the tests read, and COLMAP's own answers to compare with.

Developer tool, not part of the product: python3 -I make_colmap.py OUT  (needs pycolmap 4.2.1)."""

import json
import sys
from pathlib import Path

import numpy as np
import pycolmap

out = Path(sys.argv[1])
rng = np.random.default_rng(11)
rec = pycolmap.Reconstruction()
models = {
    1: ("SIMPLE_PINHOLE", [900.0, 640.0, 360.0]),
    2: ("PINHOLE", [900.0, 910.5, 641.25, 359.5]),
    3: ("SIMPLE_RADIAL", [880.0, 640.0, 360.0, -0.08]),
    4: ("RADIAL", [880.0, 640.0, 360.0, -0.11, 0.02]),
    5: ("OPENCV", [870.0, 875.0, 645.0, 355.0, -0.12, 0.03, 0.001, -0.0015]),
}
for cid, (model, params) in models.items():
    rec.add_camera_with_trivial_rig(pycolmap.Camera(camera_id=cid, model=model, width=1280, height=720, params=params))
for pid in range(3):
    rec.add_point3D(rng.uniform(-5, 5, 3), pycolmap.Track(), rng.integers(0, 256, 3).astype(np.uint8))
for cid in models:
    q = rng.normal(size=4)
    pose = pycolmap.Rigid3d(pycolmap.Rotation3d(q / np.linalg.norm(q)), rng.uniform(-40, 40, 3))
    points = [pycolmap.Point2D(rng.uniform(0, 700, 2)) for _ in range(cid - 1)]
    image = pycolmap.Image(image_id=cid * 10, name=f"cam {cid}/kép_{cid}.png", camera_id=cid, points2D=points)
    rec.add_image_with_trivial_frame(image, pose)
for kind in ("bin", "txt"):
    (out / kind / "sparse" / "0").mkdir(parents=True, exist_ok=True)
rec.write_binary(str(out / "bin/sparse/0"))
rec.write_text(str(out / "txt/sparse/0"))
answers = {
    "centres": {i: rec.image(i).projection_center().tolist() for i in rec.images},
    "forward": {i: rec.image(i).viewing_direction().tolist() for i in rec.images},
    "distorted": {
        c: [[u, v, *rec.camera(c).img_from_cam(np.array([u, v, 1.0]))] for u in (-0.7, -0.2, 0.0, 0.45, 0.7) for v in (-0.4, 0.1, 0.38)]
        for c in models
    },
}
(out / "answers.json").write_text(json.dumps(answers, indent=1) + "\n")
