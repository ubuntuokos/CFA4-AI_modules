# SPDX-License-Identifier: GPL-3.0-or-later
"""D3a scanner adapter: runs the pinned SkillSpector as a separate, bounded process (never in-process).

Rules (plan 6a.3): filtered environment, time and output limits, strict JSON checks, ``--no-llm
--fail-on-incomplete``. A missing, partial or failed scan is ``incomplete`` and can never lead to PASS or WARN.
The skill is only read by the scanner; it is never run here. The online OSV check is not requested here
(D-Q7): offline or partial results are reported as ``partial``.

Confinement (CFA4-SKILLS-PLAN-001 S3-2): the scanner starts only through ``cfa4-skillscan-launch``
(``ProcessKind::SkillScanner``: reads the one skill folder and its own program files, writes only its work
folder, no network). Without the launcher the scanner is not started at all: the result is ``none``/incomplete
(``SCAN_UNCONFINED``), never PASS. A launcher that cannot confine (kernel without Landlock) ends the same way.
"""
from __future__ import annotations

import json
import os
import signal
import subprocess
import tempfile
from dataclasses import dataclass
from pathlib import Path
from typing import Any

from .errors import SCANNER_MISSING, SKILLQA_OUTPUT_INVALID, SKILLQA_TIMEOUT, SkillQaError

SCANNER_NAME = "skillspector"
SCANNER_VERSION = "2.13.7"
DEFAULT_TIMEOUT_S = 300.0
MAX_OUTPUT_BYTES = 4 * 1024 * 1024
MAX_FINDINGS = 2000
MAX_TEXT = 2000
LAUNCHER_NAME = "cfa4-skillscan-launch"
MAX_LAUNCHER_MESSAGE = 4096
ENV_ALLOW = ("PATH", "HOME", "LANG", "LC_ALL", "TMPDIR", "XDG_DATA_HOME", "XDG_CONFIG_HOME", "XDG_CACHE_HOME", "CFA4_SKILLSPECTOR_HOME")
SEVERITY_MAP = {
    "critical": "CRITICAL",
    "high": "HIGH",
    "medium": "MEDIUM",
    "moderate": "MEDIUM",
    "low": "LOW",
    "info": "INFO",
    "informational": "INFO",
    "warning": "MEDIUM",
}


@dataclass(frozen=True)
class ScanResult:
    scanner: dict[str, str]
    coverage: str  # complete | partial | none
    incomplete: bool
    findings: list[dict[str, Any]]
    notes: list[str]
    caveats: bool = False

    def to_dict(self) -> dict[str, Any]:
        return {
            "scanner": self.scanner,
            "coverage": self.coverage,
            "incomplete": self.incomplete,
            "findings": self.findings,
            "notes": self.notes,
            "caveats": self.caveats,
        }


# The same relative place in a checkout (<root>/python/...) and in the package (/usr/lib/cfa4/python/...), so the
# command a user is told to run exists in both.
_ROOT = Path(__file__).resolve().parents[3]  # the checkout, or <prefix>/lib/cfa4 when installed
_PACKAGED = _ROOT / "skills" / "install-scanner"
INSTALLER = _PACKAGED if _PACKAGED.is_file() else _ROOT / "scripts" / "dev" / "install-skillspector.sh"


def tool_home() -> Path:
    override = os.environ.get("CFA4_SKILLSPECTOR_HOME")
    if override:
        return Path(override)
    data = os.environ.get("XDG_DATA_HOME") or str(Path.home() / ".local" / "share")
    return Path(data) / "cfa4" / "tools"


def find_launcher() -> Path | None:
    """The confining launcher: ``CFA4_SKILLSCAN_LAUNCHER``, else beside the packaged programs, else a built checkout."""
    candidates = []
    override = os.environ.get("CFA4_SKILLSCAN_LAUNCHER")
    if override:
        candidates.append(Path(override))
    candidates += [_ROOT / "bin" / LAUNCHER_NAME, _ROOT / "target" / "release" / LAUNCHER_NAME]
    if _ROOT.name == "cfa4" and _ROOT.parent.name == "lib":  # installed: <prefix>/lib/cfa4 -> <prefix>/bin
        candidates.append(_ROOT.parent.parent / "bin" / LAUNCHER_NAME)
    return next((c for c in candidates if c.is_file() and os.access(c, os.X_OK)), None)


def find_scanner() -> Path:
    cli = tool_home() / "skillspector" / SCANNER_VERSION / "venv" / "bin" / "skillspector"
    if not cli.is_file() or not os.access(cli, os.X_OK):
        raise SkillQaError(SCANNER_MISSING, f"SkillSpector is not installed (bash {INSTALLER})")
    return cli


def _clean_env() -> dict[str, str]:
    env = {k: v for k, v in os.environ.items() if k in ENV_ALLOW or k.startswith("XDG_")}
    env.setdefault("PATH", "/usr/bin:/bin")
    return env


def _text(value: Any, limit: int = MAX_TEXT) -> str | None:
    if value is None:
        return None
    text = value if isinstance(value, str) else json.dumps(value, ensure_ascii=True)
    cleaned = "".join(ch if ch in "\n\t" or ord(ch) >= 32 and ord(ch) != 127 else " " for ch in text)
    return cleaned[:limit]


def _severity(value: Any) -> str:
    if isinstance(value, str) and value.strip().lower() in SEVERITY_MAP:
        return SEVERITY_MAP[value.strip().lower()]
    return "MEDIUM"  # unknown severity is never downgraded to LOW/INFO


def _line(value: Any) -> int | None:
    return value if isinstance(value, int) and not isinstance(value, bool) and 0 < value < 10_000_000 else None


def parse_report(raw: bytes) -> ScanResult:
    """Strict mapping of a SkillSpector JSON report; anything unexpected is ``SKILLQA_OUTPUT_INVALID``."""
    try:
        doc = json.loads(raw.decode("utf-8"))
    except (UnicodeDecodeError, ValueError) as exc:
        raise SkillQaError(SKILLQA_OUTPUT_INVALID, "scanner output is not valid UTF-8 JSON") from exc
    if not isinstance(doc, dict):
        raise SkillQaError(SKILLQA_OUTPUT_INVALID, "scanner output is not a JSON object")
    issues = doc.get("issues")
    completeness = doc.get("analysis_completeness")
    if not isinstance(issues, list):
        raise SkillQaError(SKILLQA_OUTPUT_INVALID, "scanner output lacks the issues list")
    if not isinstance(completeness, dict):
        completeness = {}  # no coverage statement: the result is kept but never trusted as complete
    if len(issues) > MAX_FINDINGS:
        raise SkillQaError(SKILLQA_OUTPUT_INVALID, "scanner output has too many findings")
    notes: list[str] = []
    findings: list[dict[str, Any]] = []
    for index, issue in enumerate(issues):
        if not isinstance(issue, dict):
            raise SkillQaError(SKILLQA_OUTPUT_INVALID, f"finding {index} is not an object")
        category = _text(issue.get("category") or issue.get("type") or issue.get("rule_id"), 80) or "UNKNOWN"
        findings.append(
            {
                "id": "SCAN_" + category.upper().replace(" ", "_")[:70],
                "category": "SCAN",
                "severity": _severity(issue.get("severity")),
                "file": _text(issue.get("file") or issue.get("path"), 300),
                "line": _line(issue.get("line")),
                "rationale": _text(issue.get("description") or issue.get("message") or issue.get("title")) or "",
                "evidence": _text(issue.get("evidence") or issue.get("snippet")),
                "fix": _text(issue.get("remediation") or issue.get("fix")),
                "scanner": SCANNER_NAME,
                "scanner_version": SCANNER_VERSION,
            }
        )
    is_complete = completeness.get("is_complete")
    status = completeness.get("status")
    caveats = False
    if is_complete is True and status in ("complete", "completed", "ok", "complete_with_caveats", None):
        coverage = "complete"  # SkillSpector 2.13.7 reports complete_with_caveats on a normal full scan (D0)
        if status == "complete_with_caveats":
            caveats = True
            notes.append("SCAN_CAVEATS")
    elif is_complete is False or status in ("partial", "incomplete"):
        coverage = "partial"
        notes.append("SCAN_PARTIAL")
    else:
        coverage = "none"  # field missing or of an unknown shape: not trusted as complete
        notes.append("SCAN_COMPLETENESS_UNKNOWN")
    return ScanResult(
        scanner={"name": SCANNER_NAME, "version": SCANNER_VERSION},
        coverage=coverage,
        incomplete=coverage != "complete",
        findings=findings,
        notes=notes,
        caveats=caveats,
    )


def _unconfined() -> ScanResult:
    return ScanResult({"name": SCANNER_NAME, "version": SCANNER_VERSION}, "none", True, [], ["SCAN_UNCONFINED"])


def _confined_argv(launcher: Path, cli: Path, skill_dir: Path, work: Path, scan_args: list[str]) -> list[str]:
    """The launcher's command line: the skill folder and the scanner's own files readable, only its interpreter startable."""
    home = cli.parent.parent  # <tool home>/skillspector/<version>/venv
    interpreters = {str(cli.parent), str(cli.resolve())}
    for name in ("python", "python3"):
        candidate = cli.parent / name
        if candidate.exists():
            interpreters.update({str(candidate), str(candidate.resolve())})
    argv = [str(launcher), "--read", str(skill_dir.resolve()), "--read", str(home.parent)]
    for path in sorted(interpreters):
        argv += ["--exec", path]
    return argv + ["--work", str(work), "--", str(cli), *scan_args]


def run_scan(
    skill_dir: Path,
    *,
    scanner: Path | None = None,
    timeout_s: float = DEFAULT_TIMEOUT_S,
    max_output: int = MAX_OUTPUT_BYTES,
    launcher: Path | None = None,
    confine: bool = True,
) -> ScanResult:
    """Scan one skill folder. ``confine=False`` is for tests with a fake scanner only: the product never passes it."""
    cli = scanner or find_scanner()
    if confine:
        launcher = launcher or find_launcher()
        if launcher is None:
            return _unconfined()  # never start the scanner outside its sandbox
    with tempfile.TemporaryDirectory(prefix="skillqa-scan-") as tmp:
        os.chmod(tmp, 0o700)
        report = Path(tmp) / "report.json"
        launcher_out = Path(tmp) / "launcher.out"
        scan_args = ["scan", str(skill_dir), "--no-llm", "--fail-on-incomplete", "--format", "json", "--output", str(report)]
        if confine and launcher is not None:
            argv = _confined_argv(launcher, cli, skill_dir, Path(tmp), scan_args)
        else:
            argv = [str(cli), *scan_args]
        try:
            with open(launcher_out, "wb") as out:
                proc = subprocess.Popen(  # noqa: S603 - fixed argv, no shell
                    argv,
                    stdin=subprocess.DEVNULL,
                    stdout=out,
                    stderr=subprocess.DEVNULL,
                    env=_clean_env(),
                    cwd=tmp,
                    start_new_session=True,
                )
        except OSError as exc:
            raise SkillQaError(SCANNER_MISSING, f"cannot start the scanner: {exc.strerror}") from exc
        try:
            proc.wait(timeout=timeout_s)
        except subprocess.TimeoutExpired as exc:
            try:
                os.killpg(proc.pid, signal.SIGKILL)  # the whole group, scanner children included
            except OSError:
                proc.kill()
            proc.wait()
            raise SkillQaError(SKILLQA_TIMEOUT, "scanner exceeded the time limit") from exc
        try:
            size = report.stat().st_size
        except OSError:
            if confine and proc.returncode == 2 and launcher_out.read_bytes()[:MAX_LAUNCHER_MESSAGE].startswith(b'{"ok":false'):
                return _unconfined()  # the launcher could not confine the scanner: nothing ran
            # --fail-on-incomplete exits non-zero without a report when nothing could be analysed
            return ScanResult({"name": SCANNER_NAME, "version": SCANNER_VERSION}, "none", True, [], ["SCAN_NO_REPORT"])
        if size > max_output:
            raise SkillQaError(SKILLQA_OUTPUT_INVALID, "scanner output exceeds the size limit")
        return parse_report(report.read_bytes())
