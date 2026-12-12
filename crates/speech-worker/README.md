# cfa4-speech-worker

AI-MOVE-2a (`docs/plans/CFA4-AI-MODULES-ATHELYEZES-001`): the core of the speech worker. `Worker::handle` answers the
`cfa4-ai` worker protocol (v3, `cfa4-sdk`) for the implementation `whisper-transcribe`: audio in (`pcm-f32`, mono, 16 kHz),
the `Transcript` out as JSON. Audio and output go through the `BufferIo` trait and models through `Loader`.

Not here yet (next slices): the shared-memory mapping (needs `unsafe`, so it belongs in `crates/platform`, R2.3), the
process loop and manifest, the Whisper `Loader` with the model manager, the equivalence test against the in-process
path (2b). The editor keeps its own copy until phase 4.
