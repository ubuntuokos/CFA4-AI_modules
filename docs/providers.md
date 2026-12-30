# AI providers: local servers (CFA4-AG-UI-INTEGRATION-001, F5)

The built-in llama.cpp worker (`llm-worker`) is unchanged. This page is about the OpenAI-compatible
servers the user runs themselves (Ollama, LM Studio, llama-server, vLLM, SGLang).

## Parts

| Part | What it does |
|---|---|
| `cfa4-provider` | Data only: endpoints (loopback address and port), their classes, capability records, default ports |
| `cfa4-provider-host` | The confined process that makes the connections, and `ProviderRuntime`, the `InferenceRuntime` for one endpoint |

The engine starts the host with `HostProcess::spawn` (a private 0700 directory and the endpoint
list; no key and no other secret) and talks to it over a Unix socket: one request per connection,
JSON lines. Closing the connection cancels the request. To change the endpoints, start a new host.

## What may be sent where

Only loopback addresses can be written down at all. That does not show that data stays on the
computer, so:

| Destination | F5 |
|---|---|
| The user declared the endpoint a local server | allowed |
| Not declared (treated as a gateway, for example a proxy to a cloud) | refused |
| A cloud model (`name:cloud`, `name:…-cloud`, or marked `remote_host`/`remote_model` by Ollama) | refused |

Gateways and external providers need consent, which is phase F6. CFA4 cannot check the user's
declaration: a server declared local that forwards data elsewhere is not detected.

## Discovery

`Discover` asks `/v1/models` once on `127.0.0.1` at 11434 (Ollama), 1234 (LM Studio), 9931 and
8080 (llama-server), 8000 (vLLM) and 30000 (SGLang), only when the user asks, and adds nothing.
The program name is a hint: anything may listen on a port.

## Limits of this phase

* No keys: a server that asks for one is reported (`needs_key`) and cannot be used.
* No structured output schema is passed to a server; callers validate answers themselves.
* The sandbox limits TCP ports, not addresses; loopback is enforced by the address type.
* Nothing is retried or redirected; retry and fallback belong to the `ai-runner`.
* At most 2 chat requests at once per endpoint (configurable, 1 to 8).
* The engine commands (`ai.provider.*`), the Qt 6 page and storing the capability records are in
  CFA4-editor and are not part of this repository's change.
