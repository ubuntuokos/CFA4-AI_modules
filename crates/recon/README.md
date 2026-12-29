# cfa4-recon

Preparation and results of a 3D (Gaussian splat) reconstruction (layer L4,
[`CFA4-SPATIAL-MOTION-INTELLIGENCE-001`](https://github.com/ubuntuokos/CFA4-Plans/blob/main/CFA4-SPATIAL-MOTION-INTELLIGENCE-001.md)
chapters 5.2, 6.4, 7.3 and 7.4, steps SMI-11 and SMI-12). Status: **the library and the worker are done; no command
or screen uses them yet** (SMI-13), and no package contains the worker. CFA4 contains no engine and downloads none.

| Module | What it does |
|---|---|
| `colmap` | reads a finished COLMAP dataset (binary or text) and writes the text form an engine trains on |
| `pose` | turns camera poses between COLMAP's axes and the CFA4 world, both ways |
| `undistort` | takes the lens distortion out of an image or a mask |
| `quality` | finds blurred, too dark and too bright images; picks the sharpest good frame of each stretch |
| `ply` | reads a whole splat file once: every number, the exact size, the SHA-256 |
| `manifest` | `recon-manifest.json`, the record next to every result |
| `prepare` | builds the folder an engine is trained on: text files, straightened images, masks |
| `adapter` | the known engines as data (version, SHA-256, allowed switches), the three profiles |
| `confine` | the launcher that locks the engine in before it starts |
| `worker` | the `cfa4-recon-worker` process: one job at a time over the `cfa4-ai-workers` protocol |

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
- `undistort` and `quality` take decoded pixels; only `prepare` opens image files (PNG, JPEG).

## The worker

`params`: `profile` (`memorySaver`, `balanced`, `quality`), and optionally `totalSteps`, `maxSplats`, `shDegree`,
`maxResolution`, `restartFromSaved`, `allowSoftwareRenderer`. `input`: `resultId`, `dataset`, `workDir` (empty, or left by
an earlier run of the same job), `engine` (the program file), and optionally `gpuDevices` (`/dev/nvidia0`,
`/dev/dri/renderD128`), `vulkanDriver` (a driver file of the Vulkan loader), `sources`. An unknown field is an error. The
answer names `<workDir>/result` with `splat.ply` and `recon-manifest.json`; that folder appears complete or not at all.

- **Only Brush 0.3.0**, the official Linux build, told by its SHA-256. Anything else is not started. Its licence is
  Apache-2.0, but its built-in LPIPS weights have no licence notice, so CFA4 must not ship it and never sets
  `--lpips-loss-weight`.
- **Locked in.** The engine reads the prepared dataset, writes only `<workDir>/engine`, sees only the cards in
  `gpuDevices`, has no network and starts no program. If the kernel can't do that, nothing starts.
- **It never outlives the worker.** A cancel or a closed channel kills it at once; if the worker itself is killed, the
  kernel ends the engine.
- **A trial start** of two steps comes first: it finds a card or driver that doesn't work within seconds and names the
  card. A Vulkan driver that computes on the processor is refused unless `allowSoftwareRenderer` is set.
- **The engine's success is not believed.** Brush ends with 0 even when the disk was full, so the last file must be there
  and is read through.
- **Restart, not continuation.** Brush has no checkpoint. `restartFromSaved` begins again from the last whole splat file,
  only with the same images, settings, seed and engine; the manifest says so.
- **Brush's quirks handled here:** it ignores `--max-splats` for the starting points (they are thinned), stops at image
  files under 16,387 bytes (the copy is filled up behind its end), and looks for its tuning cache beside the nearest
  `Cargo.toml` above its folder (an empty one is put there).
- **Profiles.** Only `balanced` was measured (RTX A4000, 160 images at 1280×720: at most 596 s, 1584 MiB VRAM). The other
  two are unmeasured starting values. Peak VRAM is not measured by the worker and is absent from the manifest.
- The same seed does not give the same file: Brush is not deterministic.

`tests/data` was written by COLMAP itself (pycolmap 4.2.1, `make_colmap.py`; invented cameras and random points, no
photograph). The tests compare the import, the axes and the distortion with COLMAP's own answers.

Tests: `cargo test -p cfa4-recon`. `tests/worker.rs` runs the worker, the launcher and the kernel's rules with a stand-in
engine. `tests/brush.rs` runs the real one when `CFA4_TEST_BRUSH` and `CFA4_TEST_BRUSH_DATASET` are set (see the file).
