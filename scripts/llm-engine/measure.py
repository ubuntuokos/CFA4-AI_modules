#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Measure CFA4's local LLM engine on a real machine (CFA4-DEV-OPENSET-LLM-002, LLM-F5).

Starts the engine built by build.sh the way the worker does (CPU only, private socket, API key, no prompt cache),
runs a few Hungarian tasks and one long input, and writes result.json and answers.md. Nothing is downloaded and
nothing leaves the machine. Run it under scripts/dev/run-minspec.sh to get the 16 or 32 GB profile:

  CFA4_REF_GPU=0 CFA4_PROFILE=minimum scripts/dev/run-minspec.sh python3 scripts/llm-engine/measure.py

Without --model it reads /opt/AI-modells/CFA4/llm/Ternary-Bonsai-2-9B-PTQ1_0.gguf (or under $CFA4_MODELS_DIR/llm).

Python standard library only.
"""

from __future__ import annotations

import argparse
import datetime
import hashlib
import http.client
import json
import os
import platform
import secrets
import shutil
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from typing import Any

# The default model of the plan (4.3); the digest is the one the donor's installer pins.
MODEL_SHA256 = "3561df7ac7d26a71ffa991ac2db740b10841c3a350aa2676ccd3ff5d428b4e8b"
DEFAULT_ENGINE = Path("target/llm-engine-package/usr/lib/cfa4/llm-engine/llama-server")
# The owner's machine keeps test models in one folder only (AGENTS.md R4.8); CFA4_MODELS_DIR overrides it.
DEFAULT_MODEL = (
    Path(os.environ.get("CFA4_MODELS_DIR") or "/opt/AI-modells/CFA4") / "llm" / "Ternary-Bonsai-2-9B-PTQ1_0.gguf"
)

# A small preliminary set. The judged set shared with the Media Intelligence plan replaces it with --prompts.
TASKS: list[dict[str, str]] = [
    {
        "id": "osszefoglalas",
        "prompt": "Foglald össze két mondatban: A forgatás reggel hétkor kezdődött a Duna-parton. Eső miatt a "
        "második jelenetet csak délután vették fel, a hangmérnök szerint a szél zaja miatt utószinkron kell. "
        "A rendező a harmadik felvételt választotta.",
    },
    {
        "id": "json",
        "prompt": "Add vissza JSON objektumként (kulcsok: idopont, helyszin, teendo): „Pénteken 10-kor a 2-es "
        "vágószobában át kell nézni a főcímet.” Csak a JSON-t írd ki.",
    },
    {
        "id": "kereses",
        "prompt": "Egy videótárban ezt keresi valaki: „az a jelenet, ahol a piros kabátos nő esernyővel átmegy a "
        "hídon este”. Írj öt keresőkulcsszót vesszővel elválasztva.",
    },
    {
        "id": "forditas",
        "prompt": "Fordítsd angolra: „A feliratot két képkockával korábbra kell húzni, mert a mondat eleje lemarad.”",
    },
    {
        "id": "ragozas",
        "prompt": "Javítsd ki a helyesírási és nyelvtani hibákat: „A vágó aszt mondta hogy a klippeket még ma "
        "este el küldi a rendezönek.”",
    },
]


# The tuning settings of the plan (10.3, H11-H13): name -> (command put before the engine, extra engine arguments).
# The NUMA ones and poll-0 are measured at every thread count, the others at the first one only. Every setting
# runs with OMP_WAIT_POLICY=PASSIVE, as the worker starts the engine (--poll covers ggml's own waits, this
# those of the OpenMP runtime the engine is built with).
NUMA_SETTINGS: dict[str, tuple[list[str], list[str]]] = {
    "alap": ([], []),
    "numa-distribute": ([], ["--numa", "distribute"]),
    "numa-isolate": ([], ["--numa", "isolate"]),
    "numa-interleave": (["numactl", "--interleave=all"], []),
    "poll-0": ([], ["--poll", "0"]),
}
OTHER_SETTINGS: dict[str, tuple[list[str], list[str]]] = {
    "kv-q8": ([], ["--cache-type-k", "q8_0", "--cache-type-v", "q8_0"]),
    "cache-reuse": ([], ["--cache-reuse", "256"]),
    "ngram": ([], ["--spec-type", "ngram-mod"]),
}

# Editing tasks: most of the answer repeats the input, which is where speculative decoding can help.
_DRAFT = (
    "A forgatás reggel hétkor kezdődött a Duna-parton, de az eső miatt a második jelenetet csak délután vették "
    "fel. A hangmérnök szerint a szél zaja miatt utószinkron kell, a rendező pedig a harmadik felvételt "
    "választotta. A vágó még ma este elküldi az első változatot, hogy holnap reggel meg lehessen nézni."
)
EDIT_TASKS: list[dict[str, str]] = [
    {
        "id": "javitas",
        "prompt": "Javítsd ki a hibákat, és írd le a teljes javított szöveget:\n\n"
        + _DRAFT.replace("elküldi", "el küldi")
        .replace("kezdődött", "kezdödött")
        .replace("szerint a", "szerint hogy a"),
    },
    {"id": "atiras", "prompt": "Írd át múlt időből jelen időbe, a többi szót hagyd meg:\n\n" + _DRAFT},
]


def fail(message: str) -> None:
    sys.exit(f"error: {message}")


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as f:
        while block := f.read(1 << 20):
            digest.update(block)
    return digest.hexdigest()


def first_line(path: str, key: str) -> str | None:
    try:
        with open(path, encoding="utf-8", errors="replace") as f:
            return next((line.split(":", 1)[1].strip() for line in f if line.startswith(key)), None)
    except OSError:
        return None


def memory_limit() -> int | None:
    """The cgroup v2 memory limit of this process in bytes, or None."""
    try:
        group = Path("/proc/self/cgroup").read_text(encoding="utf-8").strip().split("::", 1)[1]
        node = Path("/sys/fs/cgroup") / group.lstrip("/")
        while node != Path("/sys/fs"):
            limit = node / "memory.max"
            if limit.is_file() and (text := limit.read_text(encoding="utf-8").strip()) != "max":
                return int(text)
            node = node.parent
    except (OSError, IndexError, ValueError):
        pass
    return None


def profile(limit: int | None) -> str:
    gib = 1 << 30
    if limit is not None and limit <= 16 * gib:
        return "minimum"
    if limit is not None and limit <= 32 * gib:
        return "ajanlott"
    return "unrestricted"


def machine() -> dict[str, Any]:
    return {
        "cpu": first_line("/proc/cpuinfo", "model name"),
        "ram_total": first_line("/proc/meminfo", "MemTotal"),
        "cpus_allowed": sorted(os.sched_getaffinity(0)),
        "load_average": list(os.getloadavg()),
        "kernel": platform.release(),
    }


class UnixConnection(http.client.HTTPConnection):
    def __init__(self, path: str, timeout: float) -> None:
        super().__init__("localhost", timeout=timeout)
        self.path = path

    def connect(self) -> None:
        self.sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.sock.settimeout(self.timeout)
        self.sock.connect(self.path)


class Engine:
    def __init__(
        self,
        binary: Path,
        model: Path,
        threads: int,
        context: int,
        work: Path,
        device: str = "",
        prefix: list[str] | None = None,
        extra: list[str] | None = None,
    ) -> None:
        self.socket = str(work / "engine.sock")
        Path(self.socket).unlink(missing_ok=True)  # a stopped engine leaves it behind, and bind then fails
        self.log = work / f"engine-{threads}.log"
        self.key = secrets.token_hex(32)
        env = {"LLAMA_API_KEY": self.key, "CUDA_VISIBLE_DEVICES": "", "LLAMA_RESUME": "0"}
        env["OMP_WAIT_POLICY"] = "PASSIVE"  # as crates/llm-worker starts it
        env.update(vulkan_env())
        args = [str(binary), "-m", str(model), "--host", self.socket, "--no-webui", "-ngl", "999" if device else "0"]
        args += ["--device", device] if device else []
        args += ["-c", str(context), "-t", str(threads), "--cache-ram", "0"]
        args += ["--log-verbosity", "4"]  # for the system_info line; the log stays in the temporary folder
        args += extra or []
        with self.log.open("wb") as log:
            self.process = subprocess.Popen(
                (prefix or []) + args, env=env, stdin=subprocess.DEVNULL, stdout=log, stderr=log
            )

    def request(self, method: str, path: str, body: dict[str, Any] | None, timeout: float) -> tuple[int, Any]:
        connection = UnixConnection(self.socket, timeout)
        try:
            headers = {"Authorization": f"Bearer {self.key}", "Content-Type": "application/json"}
            connection.request(method, path, None if body is None else json.dumps(body), headers)
            response = connection.getresponse()
            return response.status, json.loads(response.read() or b"null")
        finally:
            connection.close()

    def wait_ready(self, timeout: float) -> float:
        started = time.monotonic()
        while time.monotonic() - started < timeout:
            if self.process.poll() is not None:
                fail(f"the engine exited while loading:\n{self.log_tail()}")
            try:
                if self.request("GET", "/health", None, 5)[0] == 200:
                    return time.monotonic() - started
            except (OSError, ValueError, http.client.HTTPException):
                pass
            time.sleep(0.5)
        fail(f"the engine was not ready in {timeout:.0f} s:\n{self.log_tail()}")
        return 0.0

    def log_tail(self) -> str:
        return "\n".join(self.log.read_text(encoding="utf-8", errors="replace").splitlines()[-20:])

    def cpu_features(self) -> list[str]:
        """The instruction sets the loaded CPU back end was built for and uses, from the engine's `system_info`."""
        for line in self.log.read_text(encoding="utf-8", errors="replace").splitlines():
            if "system_info:" in line and "CPU :" in line:
                flags = (part.split("=") for part in line.split("CPU :", 1)[1].split("|"))
                return [f[0].strip() for f in flags if len(f) == 2 and f[1].strip() == "1"]
        return []

    def offloaded(self) -> str | None:
        """What the engine says it put on the GPU, e.g. "offloaded 33/33 layers to GPU"."""
        for line in self.log.read_text(encoding="utf-8", errors="replace").splitlines():
            if "offloaded" in line and "layers to GPU" in line:
                return line[line.index("offloaded") :].strip()
        return None

    def peak_rss_mb(self) -> int | None:
        text = first_line(f"/proc/{self.process.pid}/status", "VmHWM")
        return int(text.split()[0]) // 1024 if text else None

    def chat(self, prompt: str, max_tokens: int, timeout: float, **extra: Any) -> dict[str, Any]:
        body = {
            "model": "cfa4",
            "messages": [{"role": "user", "content": prompt}],
            "max_tokens": max_tokens,
            "temperature": 0,
            "seed": 1,
            "chat_template_kwargs": {"enable_thinking": False},
        }
        body.update(extra)
        started = time.monotonic()
        status, answer = self.request("POST", "/v1/chat/completions", body, timeout)
        if status != 200:
            # Keep measuring: the failed task is part of the result.
            return {"text": "", "error": f"{status}: {answer}", "seconds": round(time.monotonic() - started, 2)}
        timings = answer.get("timings", {})
        return {
            "text": answer["choices"][0]["message"].get("content") or "",
            "finish_reason": answer["choices"][0].get("finish_reason"),
            "seconds": round(time.monotonic() - started, 2),
            "prompt_tokens": answer.get("usage", {}).get("prompt_tokens"),
            "completion_tokens": answer.get("usage", {}).get("completion_tokens"),
            "prompt_tokens_per_s": timings.get("prompt_per_second"),
            "generated_tokens_per_s": timings.get("predicted_per_second"),
            "timings": timings,
        }

    def stop(self) -> None:
        self.process.terminate()
        try:
            self.process.wait(10)
        except subprocess.TimeoutExpired:
            self.process.kill()
            self.process.wait()


def vulkan_env() -> dict[str, str]:
    """The one variable passed through to the engine: it lets a test name a software Vulkan device."""
    value = os.environ.get("GGML_VK_VISIBLE_DEVICES")
    return {} if value is None else {"GGML_VK_VISIBLE_DEVICES": value}


def vulkan_devices(engine: Path) -> list[tuple[str, str]]:
    """The GPUs a --vulkan build sees, as (device id, description)."""
    env = {"CUDA_VISIBLE_DEVICES": "", **vulkan_env()}
    run = subprocess.run(
        [str(engine), "--list-devices"], env=env, capture_output=True, text=True, timeout=120, check=False
    )
    lines = (line.strip().split(":", 1) for line in run.stdout.splitlines())
    return [(p[0], p[1].strip()) for p in lines if len(p) == 2 and p[0].startswith("Vulkan")]


def start_load(processes: int) -> list[subprocess.Popen[bytes]]:
    """Busy processes on the same CPUs as the engine: a repeatable stand-in for a render or playback running."""
    return [subprocess.Popen([sys.executable, "-I", "-c", "while True: pass"]) for _ in range(processes)]


def long_prompt(words: int) -> str:
    sentence = "A harmadik felvételen a kamera lassan közelít, miközben a háttérben elhalad egy villamos. "
    text = sentence * (words // len(sentence.split()) + 1)
    return f"Olvasd el a naplót, és írd le egy mondatban, mi történik.\n\n{text}"


# What the loop of a greedy answer is compared against: each changes one thing.
VARIANTS: dict[str, dict[str, Any]] = {
    "alap": {},
    "gondolkodas": {
        "chat_template_kwargs": {"enable_thinking": True},
        "max_tokens": 1024,
    },  # thinking needs room before the answer
    "homerseklet-0.7": {"temperature": 0.7},
    "ismetlesbuntetes-1.1": {"repeat_penalty": 1.1},
}


def drop_page_cache(path: Path) -> None:
    """Forgets the cached pages of the model, so a NUMA setting decides again where they are placed."""
    with path.open("rb") as f:
        os.posix_fadvise(f.fileno(), 0, 0, os.POSIX_FADV_DONTNEED)


def tune_one(
    args: argparse.Namespace, threads: int, work: Path, name: str, prefix: list[str], extra: list[str]
) -> dict[str, Any]:
    """One setting: the editing tasks, then a long input twice with the same beginning and another question."""
    run: dict[str, Any] = {"setting": name, "threads": threads, "command_prefix": prefix, "arguments": extra}
    if prefix and not shutil.which(prefix[0]):
        return {**run, "skipped": f"{prefix[0]} is not installed", "answers": []}
    drop_page_cache(args.model)
    engine = Engine(args.engine, args.model, threads, args.context, work, prefix=prefix, extra=extra)
    try:
        run["load_s"] = round(engine.wait_ready(args.load_timeout), 1)
        run["answers"] = [
            {"id": t["id"], "variant": name, "prompt": t["prompt"], **engine.chat(t["prompt"], 512, args.timeout)}
            for t in EDIT_TASKS
        ]
        first = long_prompt(args.long_words)
        for key, question in (("long_input", ""), ("same_beginning", "\n\nHány villamos halad el? Egy szóval.")):
            reply = engine.chat(first + question, 64, args.timeout)
            run[key] = {k: v for k, v in reply.items() if k != "text"}
        run["peak_rss_mb"] = engine.peak_rss_mb()
    except SystemExit as error:  # this setting does not start: record it and go on with the rest
        run.update({"error": str(error), "answers": []})
    finally:
        engine.stop()
    return run


def measure_device(
    args: argparse.Namespace, tasks: list[dict[str, str]], threads: int, work: Path, name: str, text: str
) -> dict[str, Any]:
    """One GPU. A card that cannot take the model is recorded, and the other cards are still measured."""
    run = {"device": name, "description": text}
    try:
        return {**run, **measure(args, tasks, threads, work, name)}
    except SystemExit as error:
        print(f"  {text}: not measured ({str(error).splitlines()[0]})", flush=True)
        return {**run, "threads": threads, "error": str(error), "answers": []}


def tune(args: argparse.Namespace, threads: list[int], work: Path) -> list[dict[str, Any]]:
    runs = []
    wanted = set(args.settings.split(",")) if args.settings else NUMA_SETTINGS.keys() | OTHER_SETTINGS.keys()
    plan = [(t, n, s) for t in threads for n, s in NUMA_SETTINGS.items() if n in wanted]
    plan += [(threads[0], n, s) for n, s in OTHER_SETTINGS.items() if n in wanted]
    for count, (t, name, (prefix, extra)) in enumerate(plan, 1):
        started = time.monotonic()
        runs.append(tune_one(args, t, work, name, prefix, extra))
        note = runs[-1].get("skipped") or ("failed" if "error" in runs[-1] else "done")
        print(f"  {count}/{len(plan)} {name}, {t} threads: {note}, {time.monotonic() - started:.0f} s", flush=True)
    return runs


def sampling_check(args: argparse.Namespace, tasks: list[dict[str, str]], threads: int, work: Path) -> dict[str, Any]:
    engine = Engine(args.engine, args.model, threads, args.context, work)
    try:
        engine.wait_ready(args.load_timeout)
        messages = [{"role": "user", "content": tasks[0]["prompt"]}]
        body = {"messages": messages, "chat_template_kwargs": {"enable_thinking": False}}
        status, template = engine.request("POST", "/apply-template", body, args.timeout)
        answers = []
        for name, extra in VARIANTS.items():
            for task in tasks:
                limit = extra.get("max_tokens", args.max_tokens)
                rest = {k: v for k, v in extra.items() if k != "max_tokens"}
                reply = engine.chat(task["prompt"], limit, args.timeout, **rest)
                answers.append({"id": task["id"], "variant": name, "prompt": task["prompt"], **reply})
                print(f"  {name}, {task['id']}: {reply['seconds']} s, {reply.get('finish_reason')}", flush=True)
        rendered = template.get("prompt") if status == 200 else f"{status}: {template}"
        return {"threads": threads, "rendered_prompt": rendered, "answers": answers}
    finally:
        engine.stop()


def measure(
    args: argparse.Namespace, tasks: list[dict[str, str]], threads: int, work: Path, device: str = ""
) -> dict[str, Any]:
    engine = Engine(args.engine, args.model, threads, args.context, work, device)
    try:
        load_s = engine.wait_ready(args.load_timeout)
        answers = []
        for task in tasks:
            answers.append(
                {
                    "id": task["id"],
                    "prompt": task["prompt"],
                    **engine.chat(task["prompt"], args.max_tokens, args.timeout),
                }
            )
            print(f"  {threads} threads, {task['id']}: {answers[-1]['seconds']} s", flush=True)
        repeat = engine.chat(tasks[0]["prompt"], args.max_tokens, args.timeout)
        long = engine.chat(long_prompt(args.long_words), 64, args.timeout)
        print(f"  {threads} threads, long input ({long.get('prompt_tokens')} tokens): {long['seconds']} s", flush=True)
        return {
            "threads": threads,
            "load_s": round(load_s, 1),
            "cpu_features": engine.cpu_features(),
            "offloaded": engine.offloaded(),
            "peak_rss_mb": engine.peak_rss_mb(),
            "same_answer_twice": "error" not in repeat and repeat["text"] == answers[0]["text"],
            "long_input": {k: v for k, v in long.items() if k != "text"},
            "answers": answers,
        }
    finally:
        engine.stop()


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--model", type=Path, default=DEFAULT_MODEL, help="the GGUF file you downloaded")
    parser.add_argument("--engine", type=Path, default=DEFAULT_ENGINE, help="llama-server built by build.sh")
    parser.add_argument("--out", type=Path, default=Path("target/llm-measure"), help="where the results go")
    parser.add_argument("--threads", default="8", help="comma-separated thread counts, e.g. 4,8")
    parser.add_argument("--context", type=int, default=8192)
    parser.add_argument("--max-tokens", type=int, default=256)
    parser.add_argument("--long-words", type=int, default=2500, help="size of the long input")
    parser.add_argument("--prompts", type=Path, help='JSON list of {"id", "prompt"} instead of the built-in tasks')
    parser.add_argument("--load-timeout", type=float, default=600)
    parser.add_argument("--timeout", type=float, default=3600, help="seconds for one answer")
    parser.add_argument("--any-model", action="store_true", help="accept a file other than the plan's default model")
    parser.add_argument(
        "--sampling-check",
        action="store_true",
        help="only compare sampling and thinking settings on the tasks (answers for judging, no speed run)",
    )
    parser.add_argument("--busy", type=int, default=0, help="keep this many CPUs busy with other work while measuring")
    parser.add_argument(
        "--gpu",
        action="store_true",
        help="measure every GPU the engine sees, one at a time (needs build.sh --vulkan and its --engine)",
    )
    parser.add_argument(
        "--tune",
        action="store_true",
        help="compare NUMA, cache and speculative settings (run it with all CPUs: CFA4_MIN_CPUS=<count>)",
    )
    parser.add_argument("--settings", help="with --tune: only these settings, e.g. alap,poll-0")
    args = parser.parse_args()
    args.engine = args.engine.resolve()
    if not args.engine.is_file():
        fail(f"no engine at {args.engine}; build it with scripts/llm-engine/build.sh")
    if not args.model.is_file():
        fail(f"no model file at {args.model}")
    threads = [int(t) for t in args.threads.split(",") if t.strip().isdigit() and int(t) > 0]
    if not threads:
        fail("--threads needs positive numbers")
    if args.gpu and args.sampling_check:
        fail("--gpu and --sampling-check are separate runs")
    if args.tune and (args.gpu or args.sampling_check):
        fail("--tune is a separate run")
    unknown = set((args.settings or "alap").split(",")) - NUMA_SETTINGS.keys() - OTHER_SETTINGS.keys()
    if unknown:
        fail(f"unknown settings: {', '.join(sorted(unknown))}")
    devices = vulkan_devices(args.engine.resolve()) if args.gpu else []
    if args.gpu and not devices:
        fail("this engine sees no Vulkan GPU; build it with build.sh --vulkan and check the driver")
    tasks = json.loads(args.prompts.read_text(encoding="utf-8")) if args.prompts else TASKS
    if not tasks:
        fail("the prompt list is empty")

    print("checking the model file...", flush=True)
    digest = sha256(args.model)
    if digest != MODEL_SHA256 and not args.any_model:
        fail(f"SHA-256 {digest} is not the plan's model ({MODEL_SHA256}); use --any-model to measure another one")

    limit = memory_limit()
    result: dict[str, Any] = {
        "date": datetime.date.today().isoformat(),
        "profile": profile(limit),
        "memory_limit_bytes": limit,
        "machine": machine(),
        "engine": {"sha256": sha256(args.engine)},
        "model": {"file": args.model.name, "bytes": args.model.stat().st_size, "sha256": digest},
        "context": args.context,
        "busy_processes": max(args.busy, 0),
    }
    if result["profile"] == "unrestricted":
        print(
            "warning: no 16/32 GB memory limit; run under scripts/dev/run-minspec.sh for a usable result",
            file=sys.stderr,
        )
    with tempfile.TemporaryDirectory(prefix="cfa4-llm-") as work:
        run = sampling_check if args.sampling_check else measure
        load = start_load(max(args.busy, 0))
        try:
            if args.tune:
                result["runs"] = tune(args, threads, Path(work))
            elif devices:
                result["runs"] = [
                    measure_device(args, tasks, t, Path(work), name, text) for name, text in devices for t in threads
                ]
            else:
                result["runs"] = [run(args, tasks, t, Path(work)) for t in threads]
        finally:
            for process in load:
                process.kill()
                process.wait()

    args.out.mkdir(parents=True, exist_ok=True)
    (args.out / "result.json").write_text(json.dumps(result, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
    lines = ["# Válaszok a minőség megítéléséhez", ""]
    for run in result["runs"]:
        for a in run["answers"]:
            lines += [
                f"## {a['id']} ({run.get('description', 'CPU')}, {run['threads']} szál, {a.get('variant', 'alap')}, {a.get('finish_reason')})",
                "",
                f"Kérés: {a['prompt']}",
                "",
                "Válasz:",
                "",
                a.get("error") or a["text"],
                "",
            ]
    (args.out / "answers.md").write_text("\n".join(lines), encoding="utf-8")
    print(f"done: {args.out / 'result.json'} and {args.out / 'answers.md'}")


if __name__ == "__main__":
    main()
