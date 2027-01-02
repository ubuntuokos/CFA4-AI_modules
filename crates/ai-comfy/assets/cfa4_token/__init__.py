# SPDX-License-Identifier: GPL-3.0-or-later
"""CFA4 access check for the managed ComfyUI (CFA4-COMFYUI-001 CU-F2).

ComfyUI has no authentication of its own. This node adds no graph nodes: it only refuses every
HTTP and WebSocket request that does not carry the token CFA4 passed in the environment.
"""

import hmac
import os

from aiohttp import web
from server import PromptServer

_TOKEN = os.environ.pop("CFA4_COMFY_TOKEN", "")


@web.middleware
async def _cfa4_token(request, handler):
    sent = request.headers.get("Authorization", "")
    # Without a token nothing is served: fail closed.
    if not _TOKEN or not hmac.compare_digest(sent.encode(), f"Bearer {_TOKEN}".encode()):
        return web.Response(status=401, text="CFA4: missing or wrong token")
    return await handler(request)


PromptServer.instance.app.middlewares.insert(0, _cfa4_token)
NODE_CLASS_MAPPINGS: dict = {}
