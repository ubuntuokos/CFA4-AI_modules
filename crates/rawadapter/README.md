# cfa4-rawadapter

The camera RAW adapter protocol (plan CFA4-PROCODEC-002, section 11.1). A vendor SDK (Blackmagic RAW and others)
is never loaded into the CFA4 process: an adapter program links the SDK and CFA4 talks to it over the adapter's
standard input and output. A crash, a hang, a malformed message or an oversized frame in the adapter is an
`AdapterError` in CFA4, never a crash of CFA4.

- `protocol`: messages, framing and bounds, used by both sides.
- `adapter`: `Adapter` trait and `serve`, the adapter side's loop.
- `host`: `RawClip`, CFA4's side (spawn, handshake, requests, kill).
- `cfa4-raw-mock-adapter`: a test adapter that synthesises a clip (`mock://WxH/FPS/FRAMES`) and injects faults.

## Wire format, version 1

Every message is `u32 length` (counts the type byte and the payload), `u8 type`, payload. Integers are little
endian. A string is `u16 length` and UTF-8 (at most 4096 bytes). At most 256 settings. The host refuses a
message over its limit (default 1 GiB) before reading it. Frames are at most 32768 x 32768 pixels, 8 to 16 bits.

| Type | Direction | Message |
|---|---|---|
| 0x01 | host to adapter | Hello: version, host name |
| 0x02 | host to adapter | Open: path, settings (key / value strings) |
| 0x03 | host to adapter | GetFrame: index, proxy flag |
| 0x04 | host to adapter | Close: the adapter exits |
| 0x81 | adapter to host | HelloAck: version, adapter name, adapter version |
| 0x82 | adapter to host | Opened: clip info (size, bits, rate, frames, time code, reel, clip, colour label) |
| 0x83 | adapter to host | Frame: index, size, bits, interleaved RGB u16 samples (exactly width x height x 6 bytes) |
| 0x8F | adapter to host | Error: code, message, fatal flag |

The host sends Hello first and refuses any version it does not speak. Frames travel over the pipe in version 1
(no shared memory: the workspace has no `unsafe` outside `crates/platform`, ADR 0001); a faster transfer
would be a later protocol version.

## Licence boundary

This crate and the protocol are CFA4's. An adapter that links a vendor SDK is a separate program with its own
licence (the Blackmagic RAW adapter is GPL-3.0-or-later with a GPL-3 section 7 permission; the user installs
the SDK). No vendor code, header or media is in this repository.
