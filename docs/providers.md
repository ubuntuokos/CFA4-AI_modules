# AI providers (CFA4-AG-UI-INTEGRATION-001, F5 and F6; ADR 0027)

The built-in llama.cpp worker (`llm-worker`) is unchanged. This page is about the OpenAI-compatible
servers the user runs themselves (Ollama, LM Studio, llama-server, vLLM, SGLang), gateways such as
a proxy the user runs (FCC), and providers reached over HTTPS.

## Parts

| Part | What it does |
|---|---|
| `cfa4-provider` | Data only: endpoints, their classes, data classes, consent, fallback order, cost estimate |
| `cfa4-provider-host` | The confined process that makes the connections, and `ProviderRuntime`, the `InferenceRuntime` for one endpoint |

The engine starts the host with `HostProcess::spawn` (a private 0700 directory and the endpoint
list; no key and no other secret) and talks to it over a Unix socket: one request per connection,
JSON lines. Closing the connection cancels the request. To change the endpoints, start a new host.

## What may be sent where

An address on this computer is plain HTTP; anything else can only be written as `https://`.

| Destination | Condition |
|---|---|
| Declared local server | none; private data (by stated origin) is never sent |
| Gateway (an address on this computer that is not declared local) | consent |
| Cloud model (`name:cloud`, `name:…-cloud`, or marked remote by Ollama) | consent |
| Provider over HTTPS | consent, and a host started `external` |

* Private data (secrets, files outside the project, another project's memory, unknown origin) is
  never sent. Images, video and sound never leave the computer. The sending side states the origin.
* A consent is per project, endpoint, address and data class (user text, project text).
* CFA4 cannot check the declaration: a server declared local that forwards data is not detected.
* The sandbox limits TCP ports, not addresses; which host is reached is decided by the host process.

## Keys

The host gets keys from a `KeySource`, which the program with the secret broker implements
(CFA4-editor). The key goes into the `Authorization` header only; it is not in the configuration,
in arguments or in an error message. Without a key source an endpoint that needs a key is refused.

## TLS

Certificates and names are verified against the system store (rustls, aws-lc-rs). A redirect is a
failure.

## What is kept

The `ai` schema (version 16) keeps the consents (`ai.provider_consent`: revoked, not deleted) and
one usage row per request (`ai.provider_usage_record`: tokens and estimated cost, unknown stays
unknown). No key and no content is stored (`cfa4-ai-store`).

## Fallback, cost

`ProviderHost::chat_with_fallback` goes through the user's order, only to endpoints that may
receive the same data, and only when the failed request did not run (not sent, or refused by the
server) and no text has arrived. Each switch is returned. Cost is an estimate from the price the
user typed in. The token limit of §6.5 belongs to `ai.task_budget`
(CFA4-MODEL-RUNTIME-MANAGER-001), which is not in the code yet.

## Discovery

`Discover` asks `/v1/models` once on `127.0.0.1` at 11434 (Ollama), 1234 (LM Studio), 9931 and
8080 (llama-server), 8000 (vLLM) and 30000 (SGLang), only when the user asks, and adds nothing.
The program name is a hint: anything may listen on a port.

## Limits

* No structured output schema is passed to a server; callers validate answers themselves.
* At most 2 chat requests at once per endpoint (configurable, 1 to 8).
* The engine commands (`ai.provider.*`), the key source, the Qt 6 page are in CFA4-editor.
