SkillSpector (NVIDIA) in CFA4
=============================

CFA4's skill gate can use NVIDIA's SkillSpector as its security scanner. SkillSpector is NOT part of this
package: it is downloaded and installed only when you ask for it (`/usr/lib/cfa4/skills/install-scanner`),
into your own data directory, from the pinned source and the hash-locked dependencies listed in
/usr/share/cfa4/skills/scanner/. Remove it with `install-scanner --remove <version>`.

Files here:
  LICENSE                  SkillSpector's licence (Apache-2.0), from the pinned commit
  THIRD_PARTY_NOTICES.md   SkillSpector's own third-party notices, from the pinned commit
  dependencies.tsv         every package the scanner runtime installs (SkillSpector, its hash-locked dependencies and
                           its build tools): name, version, licence. None is GPL-2.0-only, AGPL or proprietary.

Pinned: SkillSpector 2.13.7, commit c323ad4c43e3c8f2de051572cc25b2711d11e648, source SHA-256
efdf5e0fd2a66f462f5697faa20886ab3727b6f800e6abe721e1ef808dde3d7d (`git archive`).

Weak copyleft: three packages are under MPL-2.0 (file-level copyleft): certifi, orjson and pathspec. CFA4 does not modify or redistribute them; the installer downloads them unmodified.

CFA4 itself (the skill gate, `cfa4_devtools.skillqa`) is GPL-3.0-or-later and does not link SkillSpector: it
starts it as a separate process.
