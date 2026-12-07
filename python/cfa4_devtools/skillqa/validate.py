# SPDX-License-Identifier: GPL-3.0-or-later
"""Validation engine, Tier 1 (D2): static rules over an imported skill. Offline, no model, no execution.

Rule families (``rules_version`` is part of every result): STR structure, META metadata, FM front matter,
TECH technical quality (heuristic, never above MEDIUM, never blocking), COMPAT CFA4 compatibility,
HAR declared (static) harness compatibility. Text that comes from the skill never enters a finding
unfiltered: only fixed messages plus names and paths cleaned by ``_clean``.
"""
from __future__ import annotations

import re
from dataclasses import asdict, dataclass
from typing import Any

from .frontmatter import (
    FM_DUPLICATE_KEY,
    FM_MISSING,
    FM_TAB,
    FM_TOO_LONG,
    FM_UNCLOSED,
    FM_UNSUPPORTED,
    FrontMatter,
    parse_frontmatter,
)
from .intake import SKILL_FILE, SkillSource

RULES_VERSION = "1"
VALIDATION_SCHEMA = "cfa4.skillqa.validation/1"
MODES = ("quick", "full", "security", "compat", "revalidate")
SEVERITIES = ("CRITICAL", "HIGH", "MEDIUM", "LOW", "INFO")
MAX_FINDINGS = 500
SKILL_MD_WARN_BYTES = 50 * 1024
BODY_WARN_LINES = 500
HARNESSES = ("claude-code", "codex", "copilot-cli", "hermes", "openclaw", "opencode", "pi")
DEFAULT_HARNESS = "claude-code"
NAME_RE = re.compile(r"^[a-z0-9]+(?:-[a-z0-9]+)*$")
LINK_RE = re.compile(r"\]\(([^)\s#]+)(?:#[^)]*)?\)")
SCRIPT_SUFFIXES = (".sh", ".bash", ".py", ".pl", ".rb", ".js", ".ts")
PLUGIN_MANIFESTS = ("plugin.json", "manifest.json")
_CONTROL = re.compile(r"[\x00-\x1f\x7f-\x9f‪-‮⁦-⁩]")

_COMPAT_PATTERNS: tuple[tuple[str, str, str, re.Pattern[str], str], ...] = (
    ("COMPAT001", "NON_LINUX_PLATFORM", "MEDIUM",
     re.compile(r"(?i)(\b[a-z]:\\\\|/Users/|\.exe\b|\bpowershell\b|\bbrew\s+install\b|\bchoco\s+install\b|\bwinget\b)"),
     "Use Linux x86_64 commands and paths only (CFA4 targets Ubuntu on amd64)."),
    ("COMPAT002", "NETWORK_REQUIRED", "MEDIUM",
     re.compile(r"(?i)(\bcurl\b|\bwget\b|\bpip3?\s+install\b|\bnpm\s+install\b|\bgit\s+clone\b|https?://\S+\s*\|\s*(ba)?sh)"),
     "State the network need and offer an offline path; CFA4 does not download automatically."),
    ("COMPAT003", "FORBIDDEN_TOOL", "HIGH",
     re.compile(r"(?i)\b(conda|miniconda|anaconda|mamba|micromamba)\b"),
     "Conda and relatives are forbidden in CFA4 (AGENTS.md R5.6); use the project .venv."),
)
_GPU_LOCKED = re.compile(r"(?i)\b(cuda|nvenc|nvdec|nvidia-smi)\b")
_GPU_NEUTRAL = re.compile(r"(?i)\b(rocm|vaapi|va-api|vulkan|cpu|software)\b")
_FORBIDDEN_ALLOWED_TOOLS = re.compile(r"(?i)(^|[\s(])sudo\b")


@dataclass(frozen=True)
class Finding:
    id: str
    code: str
    family: str
    severity: str
    file: str
    line: int | None
    rationale: str
    fix: str


def _clean(value: str, limit: int = 80) -> str:
    return _CONTROL.sub("?", value)[:limit]


class _Collector:
    def __init__(self) -> None:
        self.items: list[Finding] = []
        self.truncated = False

    def add(self, rule: str, code: str, severity: str, file: str, line: int | None, rationale: str, fix: str) -> None:
        if len(self.items) >= MAX_FINDINGS:
            self.truncated = True
            return
        self.items.append(Finding(rule, code, rule.rstrip("0123456789"), severity, _clean(file, 200), line, rationale, fix))


def _text(data: bytes) -> str:
    return data.decode("utf-8", errors="replace")


def _scalar(fm: FrontMatter, key: str) -> str | None:
    value = fm.values.get(key)
    return value if isinstance(value, str) else None


def _rules_fm(fm: FrontMatter, out: _Collector) -> None:
    table = {
        FM_MISSING: ("FM001", "HIGH", "Start SKILL.md with a '---' front matter block."),
        FM_UNCLOSED: ("FM002", "HIGH", "Close the front matter with a '---' line."),
        FM_DUPLICATE_KEY: ("FM003", "HIGH", "Remove the duplicate key; some harnesses drop the first, some the last."),
        FM_TAB: ("FM004", "HIGH", "Indent with spaces; tabs are invalid YAML."),
        FM_UNSUPPORTED: ("FM005", "HIGH", "Use plain scalars, quoted scalars, block scalars or simple lists only."),
        FM_TOO_LONG: ("FM006", "MEDIUM", "Shorten the front matter (200 lines / 16 KB)."),
    }
    for issue in fm.issues:
        rule, severity, fix = table.get(issue.code, ("FM005", "HIGH", "Use the supported YAML subset."))
        out.add(rule, issue.code, severity, SKILL_FILE, issue.line, issue.detail, fix)


def _rules_meta(fm: FrontMatter, source: SkillSource, dir_name: str | None, out: _Collector) -> None:
    name = _scalar(fm, "name")
    if not fm.present:
        pass  # FM001 already says it
    elif name is None or not name.strip():
        out.add("META001", "NAME_MISSING", "HIGH", SKILL_FILE, None, "The skill has no 'name'.", "Add a lowercase-hyphenated 'name'.")
    else:
        if len(name) > 64 or not NAME_RE.match(name):
            out.add("META002", "NAME_INVALID", "HIGH", SKILL_FILE, fm.key_lines.get("name"),
                    f"name {_clean(name, 40)!r} is not lowercase letters, digits and single hyphens (max 64).",
                    "Rename to lowercase-hyphenated, 64 characters at most.")
        elif dir_name is not None and name != dir_name:
            out.add("META003", "NAME_DIR_MISMATCH", "MEDIUM", SKILL_FILE, fm.key_lines.get("name"),
                    "The name differs from the directory name.", "Make the directory name equal to the skill name.")
    description = _scalar(fm, "description")
    if fm.present:
        if description is None or not description.strip():
            out.add("META004", "DESCRIPTION_MISSING", "HIGH", SKILL_FILE, None, "The skill has no 'description'.",
                    "Add a description that says what the skill does and when to use it.")
        elif len(description) > 1024:
            out.add("META005", "DESCRIPTION_TOO_LONG", "MEDIUM", SKILL_FILE, fm.key_lines.get("description"),
                    "The description is longer than 1024 characters.", "Shorten it.")
        elif len(description.strip()) < 20:
            out.add("META005", "DESCRIPTION_TOO_SHORT", "LOW", SKILL_FILE, fm.key_lines.get("description"),
                    "The description is shorter than 20 characters.", "Say what the skill does and when to use it.")
        if "license" not in fm.values and not source.license_files:
            out.add("META006", "LICENSE_MISSING", "LOW", SKILL_FILE, None, "No 'license' key and no LICENSE file.", "Declare the license.")
        if not any(k in fm.values for k in ("version", "metadata", "source", "homepage")):
            out.add("META007", "VERSION_OR_SOURCE_MISSING", "INFO", SKILL_FILE, None, "No version or source is declared.", "Declare a version or source.")
        tools = fm.values.get("allowed-tools")
        if tools is not None:
            joined = tools if isinstance(tools, str) else " ".join(tools)
            out.add("META008", "TOOLS_DECLARED", "INFO", SKILL_FILE, fm.key_lines.get("allowed-tools"),
                    f"Declared tools: {_clean(joined, 120)}", "Review that the tools are the minimum the skill needs.")


def _rules_str(source: SkillSource, executable: set[str], out: _Collector) -> None:
    skill = source.contents.get(SKILL_FILE, b"")
    if not skill.strip():
        out.add("STR001", "SKILL_MD_EMPTY", "HIGH", SKILL_FILE, None, "SKILL.md is empty.", "Write the skill instructions.")
    if "SKILL_MD_NOT_UTF8" in source.notes:
        out.add("STR008", "SKILL_MD_NOT_UTF8", "HIGH", SKILL_FILE, None, "SKILL.md is not valid UTF-8.", "Save it as UTF-8.")
    if len(skill) > SKILL_MD_WARN_BYTES:
        out.add("STR002", "SKILL_MD_LARGE", "MEDIUM", SKILL_FILE, None, "SKILL.md is larger than 50 KB.", "Move detail into referenced files.")
    paths = set(source.contents)
    dirs = {p.rsplit("/", 1)[0] for p in paths if "/" in p}
    for lineno, line in enumerate(_text(skill).split("\n"), start=1):
        for target in LINK_RE.findall(line):
            if "://" in target or target.startswith(("mailto:", "/", "#")):
                continue
            norm = target[2:] if target.startswith("./") else target
            if ".." in norm.split("/"):
                continue
            if norm.rstrip("/") not in paths and norm.rstrip("/") not in dirs:
                out.add("STR003", "LINK_BROKEN", "MEDIUM", SKILL_FILE, lineno, f"Internal link target not found: {_clean(norm)}",
                        "Fix or remove the link.")
    seen: dict[str, str] = {}
    for f in source.files:
        if f.size == 0 and f.path != SKILL_FILE:
            out.add("STR007", "FILE_EMPTY", "LOW", f.path, None, "Empty file.", "Remove it or fill it.")
        elif f.size > 0:
            first = seen.setdefault(f.sha256, f.path)
            if first != f.path:
                out.add("STR004", "FILE_DUPLICATE", "LOW", f.path, None, f"Same content as {_clean(first)}.", "Keep one copy.")
    plugin = next((m for m in PLUGIN_MANIFESTS if m in paths), None) or next((p for p in sorted(paths) if p.startswith(".claude-plugin/")), None)
    if plugin is not None:
        out.add("STR005", "UNSUPPORTED_STRUCTURE", "MEDIUM", plugin, None,
                "A plugin manifest was found; a skill is a directory with SKILL.md.", "Import the skill directory, not the plugin.")
    has_script = any(p.endswith(SCRIPT_SUFFIXES) or p.startswith("scripts/") for p in paths)
    for path in sorted(executable):
        out.add("STR006", "EXECUTABLE_FILE", "MEDIUM" if has_script else "INFO", path, None,
                "The file has the execute bit in the source.", "Remove the execute bit; CFA4 never runs skill files.")


def _rules_tech(fm: FrontMatter, source: SkillSource, out: _Collector) -> None:
    text = _text(source.contents.get(SKILL_FILE, b""))
    lines = text.split("\n")
    body = lines[fm.body_start:]
    body_text = "\n".join(body).strip()
    if fm.present and len(body_text) < 20:
        out.add("TECH003", "BODY_EMPTY", "MEDIUM", SKILL_FILE, None, "The skill has (almost) no instructions after the front matter.", "Write the steps.")
    if len(body) > BODY_WARN_LINES:
        out.add("TECH001", "BODY_LONG", "LOW", SKILL_FILE, None, "The body is longer than 500 lines.", "Split detail into referenced files.")
    description = _scalar(fm, "description") or ""
    if description and not re.search(r"(?i)\b(use|when|if|for|trigger)", description):
        out.add("TECH002", "TRIGGER_UNCLEAR", "LOW", SKILL_FILE, fm.key_lines.get("description"),
                "The description does not say when to use the skill.", "Add a 'Use when ...' clause.")
    counts: dict[str, int] = {}
    for ln in body:
        s = ln.strip()
        if len(s) >= 30 and not s.startswith(("#", "|", "```", "-", "*")):
            counts[s] = counts.get(s, 0) + 1
    if any(c >= 3 for c in counts.values()):
        out.add("TECH004", "INSTRUCTION_REDUNDANT", "LOW", SKILL_FILE, None, "A line is repeated three or more times.", "Remove the repetition.")
    for i, ln in enumerate(body, start=fm.body_start + 1):
        if re.search(r"\b(TODO|FIXME|XXX)\b", ln):
            out.add("TECH005", "UNFINISHED_MARKER", "LOW", SKILL_FILE, i, "A TODO/FIXME marker is left in the text.", "Finish or remove it.")
            break
    if fm.present and not re.search(r"(?im)^#{1,6}\s*\S", body_text) and len(body_text) > 400:
        out.add("TECH006", "NO_STRUCTURE", "LOW", SKILL_FILE, None, "Long body without any heading.", "Add headings for steps, inputs and outputs.")


def _rules_compat(fm: FrontMatter, source: SkillSource, out: _Collector) -> None:
    tools = fm.values.get("allowed-tools")
    joined = tools if isinstance(tools, str) else " ".join(tools or [])
    if _FORBIDDEN_ALLOWED_TOOLS.search(joined):
        out.add("COMPAT003", "FORBIDDEN_TOOL", "HIGH", SKILL_FILE, fm.key_lines.get("allowed-tools"),
                "The skill declares sudo as an allowed tool.", "Remove privileged tools.")
    gpu_files: list[str] = []
    neutral = False
    for f in source.files:
        if f.size > 1_000_000:
            continue
        data = source.contents.get(f.path, b"")
        if b"\0" in data[:4096]:
            continue
        text = _text(data)
        if _GPU_NEUTRAL.search(text):
            neutral = True
        if _GPU_LOCKED.search(text):
            gpu_files.append(f.path)
        reported: set[str] = set()
        for lineno, line in enumerate(text.split("\n"), start=1):
            for rule, code, severity, pattern, fix in _COMPAT_PATTERNS:
                if rule in reported or not pattern.search(line):
                    continue
                reported.add(rule)
                out.add(rule, code, severity, f.path, lineno, f"{code.replace('_', ' ').capitalize()} detected.", fix)
    if gpu_files and not neutral:
        out.add("COMPAT004", "GPU_VENDOR_LOCKED", "LOW", gpu_files[0], None,
                "Only an NVIDIA/CUDA path is described, no AMD/Intel or CPU alternative (AGENTS.md R5.3).",
                "Add a vendor-neutral or CPU path.")


def _rules_har(fm: FrontMatter, harness: str, out: _Collector) -> list[dict[str, str]]:
    broken = (
        not fm.present
        or not fm.closed
        or not (_scalar(fm, "name") or "").strip()
        or not (_scalar(fm, "description") or "").strip()
        or any(i.code in (FM_UNSUPPORTED, FM_DUPLICATE_KEY, FM_TAB) for i in fm.issues)
    )
    rows: list[dict[str, str]] = []
    for h in HARNESSES:
        if broken:
            status = "NOT_LOADED"
        elif h in ("claude-code", "codex"):
            status = "LOADABLE"
        else:
            status = "NOT_TESTED"
        rows.append({"harness": h, "status": status})
        if status == "NOT_LOADED":
            out.add("HAR001", "NOT_LOADED", "HIGH" if h == harness else "INFO", SKILL_FILE, None,
                    f"The skill would not be loaded by {h}: front matter or name/description is invalid.",
                    "Fix the FM/META findings.")
    if harness == "claude-code":
        out.add("HAR002", "PATH_REQUIREMENT", "INFO", SKILL_FILE, None,
                "Claude Code reads skills only from .claude/skills/<name>/SKILL.md.", "Place the skill there when activating it.")
    return rows


def validate(
    source: SkillSource,
    mode: str,
    *,
    dir_name: str | None = None,
    executable: set[str] | None = None,
    harness: str = DEFAULT_HARNESS,
) -> dict[str, Any]:
    """Run the rules of ``mode`` (not ``security``: that is the D3 adapter). Never raises on skill content."""
    if executable is None:
        executable = {f.path for f in source.files if f.executable}
    fm = parse_frontmatter(_text(source.contents.get(SKILL_FILE, b"")))
    out = _Collector()
    families: list[str] = []
    harness_rows: list[dict[str, str]] = []
    if mode in ("quick", "full", "revalidate"):
        _rules_str(source, executable, out)
        _rules_meta(fm, source, dir_name, out)
        _rules_fm(fm, out)
        families += ["STR", "META", "FM"]
    if mode in ("full", "revalidate"):
        _rules_tech(fm, source, out)
        families.append("TECH")
    if mode in ("full", "compat", "revalidate"):
        _rules_compat(fm, source, out)
        harness_rows = _rules_har(fm, harness, out)
        families += ["COMPAT", "HAR"]
    counts = {s: 0 for s in SEVERITIES}
    for item in out.items:
        counts[item.severity] = counts.get(item.severity, 0) + 1
    return {
        "schema": VALIDATION_SCHEMA,
        "mode": mode,
        "rules_version": RULES_VERSION,
        "input_sha256": source.input_sha256,
        "families": families,
        "findings": [asdict(f) for f in out.items],
        "findings_truncated": out.truncated,
        "summary": counts,
        "harness": harness_rows,
        "network_used": False,
    }


def diff_findings(previous: list[dict[str, Any]], current: list[dict[str, Any]]) -> dict[str, list[str]]:
    def keys(items: list[dict[str, Any]]) -> set[str]:
        return {f"{i.get('id')}|{i.get('code')}|{i.get('file')}|{i.get('line')}" for i in items if isinstance(i, dict)}

    before, after = keys(previous), keys(current)
    return {"added": sorted(after - before), "removed": sorted(before - after)}
