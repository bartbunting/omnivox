# ADR 0023: Bundle Keynote Gold, Klatter and Glottis TTS

- Status: Accepted for implementation on 2026-12-24.
- Extends [engine isolation and distribution](0001-engine-isolation-and-distribution.md).
- Refines the [registration](0008-extensible-engine-registration.md) rule on
  reserved IDs for three existing local helpers.
- Related decisions cover [progressive speech](0003-progressive-audio-and-markers.md),
  [rate calibration](0002-speech-rate-calibration.md) and
  [bundled Clarus](0022-bundled-clarus.md).

## Context

People who already use these English voices have saved engine and voice IDs.
The first builds needed a separate installation and an absolute path in a
local manifest. Requiring that setup on every machine makes the voices hard
to try and makes a relocated installation depend on the original build tree.
Ignoring an existing manifest could also enable a voice the user disabled.

## Decision

Ship one executable per engine alongside Omnivox in the generic archives,
Debian package and Emacsvox Windows bundle. Use the existing helper protocol,
with independent processes per speech lane and the same limits on cancellation,
recovery and shutdown. Keep the identity of each preset and retain the existing
platform defaults. Keep emergency startup limited to eSpeak.

Resolve each bundled program relative to the selected installation. For
`keynote`, `klatter` and `glottis`, honour an existing valid local manifest as
an external registration in place of the bundled definition. Preserve its
arguments, restrictions and disabled state. Never register both copies or
silently retry a different program under the same ID. Other reserved IDs keep
their existing protection. Recovery uses the captured launch choice.

Pin the implementations and embedded data. Supply matching source, build
instructions, checksums, provenance and component notices. Record clearance
against the reviewed inputs in the [licensing map](../LICENSING.md).
Recheck the code and data before changing pins. An engine without distribution
clearance stays user-supplied.

Verify the relocated packages on each target before publication. Check the
exact voice inventory, synthesis, timing, cancellation, replacement and shutdown.
Keep ordinary speech available after an optional engine fails. A cross-build
alone does not qualify a target.

## Consequences and alternatives

Each installation grows and each worker has more helpers to initialise.
Keeping the engines in separate processes contains native faults and lets
users choose their voices without installing a compiler. Separate downloads
would reduce package size but keep the extra setup. Renaming the registrations
would break saved choices. Running these engines inside the worker would
expose other voices to native faults.
