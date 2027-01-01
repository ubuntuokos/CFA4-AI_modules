# SPDX-License-Identifier: GPL-3.0-or-later
"""Loopback stand-in for ComfyUI's main.py (tests/supervise.rs). Behaviour comes from `mode`."""

import hmac
import os
import sys
from http.server import BaseHTTPRequestHandler, HTTPServer
from pathlib import Path

args = sys.argv[1:]
port = int(args[args.index("--port") + 1])
base = Path(args[args.index("--base-directory") + 1])
mode = (base / "mode").read_text()
token = os.environ["CFA4_COMFY_TOKEN"]
(base / "seen-env").write_text("\n".join(sorted(os.environ)))


class Handler(BaseHTTPRequestHandler):
    def do_GET(self) -> None:
        sent = self.headers.get("Authorization", "")
        ok = mode == "open" or hmac.compare_digest(sent, f"Bearer {token}")
        self.send_response(200 if ok else 401)
        self.end_headers()
        if ok and self.path == "/system_stats" and sent and mode == "crash":
            os._exit(3)

    def log_message(self, *_: object) -> None:
        pass


if mode == "exit":
    sys.exit(7)
HTTPServer(("127.0.0.1", port), Handler).serve_forever()
