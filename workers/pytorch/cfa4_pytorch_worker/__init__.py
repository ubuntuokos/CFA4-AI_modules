# SPDX-License-Identifier: GPL-3.0-or-later
"""CFA4 PyTorch worker (AI-F6-2): the worker side of the `cfa4-ai-workers` JSON-lines protocol v1.

Runs outside the editor process (R5.4/R5.4a). No network, no model download, no pickle.
"""

PROTOCOL = 1
