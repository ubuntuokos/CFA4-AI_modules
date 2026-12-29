# cfa4-recon

Preparation and results of a 3D (Gaussian splat) reconstruction (layer L4,
[`CFA4-SPATIAL-MOTION-INTELLIGENCE-001`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-SPATIAL-MOTION-INTELLIGENCE-001.md)
chapters 5.2, 6.4 and 7.3, step SMI-11). Status: **done as a library; it starts no engine and no command uses it yet**
(the worker, the sandbox, the engine adapter and the measured profiles are SMI-12, the editor side SMI-13). No GPU, no
network, no model.

| Module | What it does |
|---|---|
| `colmap` | reads a finished COLMAP dataset (binary or text) and writes the text form an engine trains on |
| `pose` | turns camera poses between COLMAP's axes and the CFA4 world, both ways |
| `undistort` | takes the lens distortion out of an image or a mask |
| `quality` | finds blurred, too dark and too bright images; picks the sharpest good frame of each stretch |
| `ply` | reads a whole splat file once: every number, the exact size, the SHA-256 |
| `manifest` | `recon-manifest.json`, the record next to every result |

Rules worth knowing:

- **Files are hostile.** Counts are checked against the file size before memory is asked for, image names can't lead out
  of the image folder, neither directly nor through a link, and a refused file names the place and the reason.
- **Nothing is overwritten.** The export and the manifest are only written as new files.
- **Axes.** COLMAP: Y down, the camera looks along +Z. CFA4: Y up, the camera looks along −Z. (x, y, z) becomes
  (x, −y, −z). COLMAP does not know where up is or how large the scene is, so the unit is `unscaled` and "up" is only as
  good as the dataset. A splat file keeps its engine's axes; the manifest says which (`file_axes`).
- **Camera models:** SIMPLE_PINHOLE, PINHOLE, SIMPLE_RADIAL, RADIAL and OPENCV. Others (fisheye, …) are refused by name.
- **Undistortion** keeps the image size and enlarges the picture just enough that no empty border appears. It samples the
  stored values bilinearly, without a detour through linear light.
- **Observations are dropped.** 2D points and tracks are read past and exported empty.
- **Image names with a space** are read but not exported, because engines split the line at spaces.
- **The quality limits are starting values**, not measured ones. Sharpness is only compared within one take.
- Pixels come in decoded; the crate opens no image file.

`tests/data` was written by COLMAP itself (pycolmap 4.2.1, `make_colmap.py`; invented cameras and random points, no
photograph). The tests compare the import, the axes and the distortion with COLMAP's own answers.

Tests: `cargo test -p cfa4-recon`.
