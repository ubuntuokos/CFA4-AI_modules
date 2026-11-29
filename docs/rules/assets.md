> Részletes szabályok; ugyanúgy kötelezők, mint az [`AGENTS.md`](../../AGENTS.md) (R0.5).

## 1. Assets: no Adobe artwork, every asset licensed and attributed

This rule is absolute. Breaking it is the most serious mistake a contributor can make on this project.

**What counts as an asset:** any image, icon, cursor, logo, illustration, screenshot, font, colour LUT,
preset, template, sound, music, video, 3D model, or other non-code media. This covers files in the
repository, bytes embedded in code (`include_bytes!`, base64, data URIs), and data hard-coded to
reproduce an image (for example, point lists traced from someone else's icon).

1. **Never use Adobe iconography, images or other Adobe assets**, in any form:
   - no icons, cursors, logos, splash screens, UI artwork or screenshots from any Adobe product;
   - no Adobe fonts, LUTs, presets, templates, sound effects, stock media or sample projects;
   - no traced, redrawn, recoloured or "inspired-by" copies of Adobe icons. Our icons may follow generic
     conventions (a play triangle, a razor blade, a stopwatch), but each must be drawn from scratch
     without reference to Adobe's artwork.
2. **Every asset must be open**: open-source licensed (MIT, Apache-2.0, BSD, ISC, zlib, SIL OFL…),
   public domain / CC0, or Creative Commons (CC BY or CC BY-SA; no NC/ND licences), **or** created by a
   contributor who owns it and licenses it to the project under the project licence (GPL-3.0-or-later;
   inherited upstream assets keep MIT OR Apache-2.0).
   If the licence is unknown or unclear, the asset does not go in.
3. **Every asset needs an attribution sidecar.** Next to each asset file `X`, add `X.attribution` with:
   ```text
   asset:        <file name>
   title:        <what it is>
   author:       <creator / copyright holder>
   source:       <URL, or "original work" for contributor-made assets>
   license:      <SPDX id or licence name>
   license-file: <path to the licence text, if the licence requires shipping it>
   added:        <YYYY-MM-DD> by <contributor>
   notes:        <how it was made or modified; for screenshots, what is shown>
   ```
   Also add one line for the asset to [`ATTRIBUTION.md`](../../ATTRIBUTION.md). `cargo xtask assets` (part of
   `cargo xtask ci`) fails if any asset lacks a sidecar or index entry.
4. **Screenshots** in the repo may show only CFA4 (or other open projects), with media we generated
   or media that is itself openly licensed. Never commit screenshots of Adobe products.
5. **Local reference material stays local.** Premiere reference screenshots and notes live only in
   `plan/premiere/` (gitignored). They must never be committed, bundled, embedded, traced or shipped.
6. **Code-drawn assets** (icons in `crates/ui-egui/src/icons.rs`, procedural demo footage in
   `crates/media`, procedural looks in `crates/render`) are original work under the project licence
   and are listed in `ATTRIBUTION.md`.
7. **When in doubt, leave it out** and draw or generate it yourself.
8. **The one exception: the CFA4 logo.** The CFA4 name, emblem, wordmark and every file depicting them
   (`assets/cfa4/cfa4-official-logo.png`, `assets/cfa4/hicolor/**`)
   are the project owner's own mark, NOT under the GPL; their terms are in
   [`assets/cfa4/LICENSE-logo.txt`](../../assets/cfa4/LICENSE-logo.txt) (`LicenseRef-CFA4-Logo`). Use them
   only unmodified (scaling and format conversion are fine), derive new variants only from the master
   and record them with that licence in the sidecar and `ATTRIBUTION.md`. No other non-open asset is
   allowed, and third-party marks (Adobe, Discord, GitHub, upstream and other logos) stay out; draw a
   generic icon instead.
9. **Fonts live in an external font directory, never in this
   repo.** Don't commit new font files (the small Latin UI fonts already in `assets/fonts/` stay). A
   font CFA4 needs is added to extra-fonts, which the app reads through the optional build input
   `CFA4_FONTS_DIR=<absolute path of an extra-fonts checkout>` (`crates/text/build.rs` embeds the fonts listed
   in that checkout's `fonts/manifest.txt` as `cfa4_text::fonts::CFA4_FONTS`; unset, it is empty and the app uses its
   bundled and system fonts). Never add extra-fonts to a `Cargo.toml`. Code using `CFA4_FONTS` must work
   when it is empty.

## 2. Clean-room code

- Never read, disassemble or copy anything inside Adobe application bundles; file names and listings only.
  Observe behaviour by using the app; never capture its Home screen, recent projects, account info or
  file browsers.
- Code reuse and dependency licences: the **Licence** rule in [`platform.md`](platform.md).
- Implement codecs and formats from public specifications (ITU-T/ISO/IEC standards, IETF RFCs, the VP9
  and AV1 bitstream specs, SMPTE documents, published container specs) by default. Porting an existing
  implementation is allowed only when its licence is permitted by docs/licensing.md §3 and the port is
  recorded in the reused-code register. Record the spec edition used in the crate README.
- FFmpeg linking and the FFmpeg test oracle: the **Media backends** rule in [`platform.md`](platform.md).
