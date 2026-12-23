# ADR 0022: Bundle Clarus as an isolated speech helper

- Status: Accepted for implementation on 2026-12-23. Distribution and native
  qualification remain open.
- Extends [ADR 0001](0001-engine-isolation-and-distribution.md) with the
  supply policy for Clarus. Retains its process isolation requirements.
- Related decisions cover [progressive speech](0003-progressive-audio-and-markers.md),
  [engine registration](0008-extensible-engine-registration.md) and
  [bundled TGSpeechBox](0012-tgspeechbox-default-distribution.md).

## Context

Users want an Eloquence-style voice available immediately after installing
Omnivox. A failure inside the native synthesiser must leave the worker able
to use another eligible voice. The bundled TGSpeechBox helper already meets
both needs for its own voices.

## Decision

Build a dedicated `omnivox-clarus-helper` from pinned source. Link Clarus
statically into that helper using the [native C API](https://github.com/Mudb0y/clarus/blob/main/docs/api.md).
Compile its language packs into the library. Keep Zig a build-time tool.
Exclude the deprecated ECI interface and user-supplied native library paths.

Register `clarus` separately from OpenEVV. Keep platform defaults, saved
voice choices and eSpeak-only emergency startup unchanged. Use independent
helpers for foreground and notification speech, with the existing bounded
transport, cancellation, watchdog and process retirement rules. Return audio
and requested anchors to the worker for conversion to playback, mixing and
effects. Never replay committed speech after a failure.

Stage the helper in normal development builds. Target inclusion in every
generic archive, Debian package and Emacsvox Windows bundle without separate
installation. Before distributing it, check the origins and redistribution
terms of the pinned implementation, measured rules, dictionaries and voice
tables. Preserve source, checksums, provenance and all applicable notices.
A helper boundary grants no rights to redistribute the embedded data.
Keep the payload out of published packages until this review is complete.

Verify each target with its relocated payload. Check inventory, native
synthesis, [rate calibration](0002-speech-rate-calibration.md), marks, bounded
cancellation, replacement, failure recovery and shutdown. Check ordinary
speech without the helper. Record listening and physical latency separately
from automated checks. Apply the same gates to prereleases.

## Consequences and alternatives

The dedicated process adds startup, memory and transport costs. It lets
the worker retire a stalled synthesiser and contain a crash. Linking Clarus
into the worker would couple all of that worker's voices to native failures.
Requiring a separate runtime installation would add version and setup work
without improving isolation.
