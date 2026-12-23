# Omnivox Documentation

If you are setting up Omnivox, start by [installing it and checking that
you can hear speech](../README.md#binary-releases). Once that works, choose the
[integration for your Emacs client](../README.md#integration-choices).

- To change your reading voice, follow the instructions for
  [Emacsvox](guides/configuration.md#emacsvox-adapter) or
  [Emacspeak](guides/configuration.md#upstream-emacspeak-adapter).
- If long lines pause in awkward places, check the
  [speech chunk size](guides/configuration.md#change-the-speech-chunk-size).
- If speech goes silent, start with the [diagnostic checks](guides/diagnostics.md).

## Current behavior and design

- [Architecture](ARCHITECTURE.md): runtime components, ownership, routing,
  cancellation, audio and failure handling.
- [Status](STATUS.md): implemented capabilities, platform qualification and limits.
- [Roadmap](ROADMAP.md): outstanding work and links to active proposals.
- [Licensing](LICENSING.md): component supply and distribution boundaries.
- [Documentation guide](DOCUMENTATION-GUIDE.md): how to write for readers using speech and where to maintain each kind of document.

## Architecture decision records

The [ADR index](adr/README.md) records durable choices and distinguishes accepted
decisions from proposals. Accepted design, implementation, platform qualification
and release publication are different states. Engine registration version 1 is
implemented; the [roadmap](ROADMAP.md#extensible-engine-registration) tracks
later extensions and remaining platform qualification.

## Operations and releases

| Task | Guide |
| --- | --- |
| Configure a speech host | [CLI, environment and adapters](guides/configuration.md) |
| Change punctuation names | [Punctuation configuration](guides/configuration.md#punctuation-pronunciations) and [two-stage plan](plans/punctuation-configuration.md) |
| Add an independently installed engine | [Helper registration walkthrough](guides/configuration.md#add-your-own-speech-engine) |
| Diagnose speech failures | [Logs, lifecycle tracing and crash dumps](guides/diagnostics.md) |
| Manage downloaded/imported voices | [Installation, enablement, Apply/rollback and removal](guides/voice-management.md) |
| Validate native voice inputs | [Disposable checks, saved evidence and operation commands](guides/native-voice-validation.md) |
| Use workstation speech remotely | [Preview setup, SSH and recovery](guides/remote-speech.md) |
| Install/build Debian packages | [Debian packages](guides/debian-packages.md) |
| Compare Windows/Linux speech under WSLg | [Development comparison workflow](guides/wsl-audio-comparison.md) |
| Test macOS output switching | [Candidate setup and listening checklist](guides/macos-audio-devices.md) |
| Build, verify or release payloads | [Deployment](../.github/DEPLOYMENT.md), [workflow reference](../.github/workflows/README.md), [developer tools](../tools/README.md) |

Published history remains in the [changelog](../CHANGELOG.md).

## Engine guides

Use these guides to find out which voices come with an engine, what you need
to install separately, and how to check synthesis on your platform.

| Engine | Guide |
| --- | --- |
| Piper | [Companion, models and release maintenance](engines/piper.md) |
| RHVoice | [User runtime and external/managed data](engines/rhvoice.md) |
| Flite | [SLT companion and external voices](engines/flite.md) |
| RuTTS | [Russian companion and text repertoire](engines/rutts.md) |
| TGSpeechBox | [Bundled formant engine](engines/tgspeechbox.md) |
| Clarus | [Try the bundled development helper and adjust consonant clarity](engines/clarus.md) |
| Keynote Gold, Klatter and Glottis TTS | [Build and try local English helpers](engines/local-helpers.md) |
| MBROLA | [Explicit development companion](engines/mbrola.md) |
| eSpeak NG variants | [On-demand combinations and exact identity](engines/espeak-variants.md) |
| macOS voices | [Native streaming and verification](engines/macos.md) |
| Eloquence and DECtalk | [Windows helpers](../windows-helpers/README.md), [Linux helpers](../linux-helpers/README.md) |

The platform helper build READMEs remain with the code they maintain.

## Protocol specifications

- [Legacy line protocol](protocols/legacy.md): Emacspeak command grammar and state.
- [Control protocol](protocols/control.md): discovery, inventory, routing,
  previews, completion and marker events.
- [Presentation timeline](protocols/presentation-timeline.md): structured spans,
  multipart transport, actions and degradation.
- [Engine helper protocol](protocols/helper.md): isolated synthesis processes.
- [Remote protocol](protocols/remote.md): authenticated preview transport.
- [Voice-choice tuning](protocols/voice-choice-tuning.org): authoritative layered
  composition and compatibility across protocol versions.
- [Native voice parameters](protocols/engine-voice-parameters.md): authoritative
  native catalogue, composition, preview and evidence contract.
- [Protocol fixtures](protocol-fixtures/): executable examples consumed by Rust
  tests. Their paths and wire contents are independent of prose reorganization.

## Implementation and format references

- [Native-call isolation](reference/native-call-isolation.md): quarantine and
  bounded capacity for uncancellable native calls.
- [Prepared synthesis](reference/prepared-synthesis.md): attempts, transactional
  audio commitment, effects, tickets and consumption evidence.
- [Text chunking](reference/text-chunking.md): preprocessing and original offsets.
- [Engine configuration](reference/engine-configuration.md): helper manifests,
  configuration versions 1–4, local editors, speech preferences, punctuation
  profiles and startup rules.
- [Rate calibration](reference/rate-calibration.md): mappings, measured reference
  curves, reproduction and interpretation.
- [Voice-library formats](reference/voice-library.org): storage, identity,
  eligibility, generations and activation.
- [Operation journals](reference/voice-operation-journals.md): persistent
  ownership, transitions, cleanup and recovery.
- [Validation evidence](reference/validation-evidence.md): saved observations,
  comparison and publication limits.

## Evidence

Use the [evidence index](benchmarks/README.md) to choose a matched performance
baseline or find native/functional acceptance. Benchmark packs, experiment
reports and [rate audits](rate-audits/README.md) retain their existing paths,
raw samples, reproduction inputs and provenance. Functional pass counts do not
establish performance or audible acceptance. Reruns create new reports.

<a id="active-proposals"></a>

## Active plans and proposals

The [roadmap](ROADMAP.md) is the entry to future work. Active delivery and
acceptance plans:

- [Richer tones](plans/richer-tones.md): shipped server support, implemented
  Emacsvox editors and remaining listening/platform acceptance.
- [Orca backend](plans/orca-backend.md): feature-branch adapter, lifecycle
  hardening and remaining desktop qualification.
- [Punctuation configuration](plans/punctuation-configuration.md): implemented
  built-in tables and named profiles, with remaining acceptance and deferred `most`.

Proposals awaiting further design or implementation authorization:

- [Language-aware voice selection](plans/language-routing.md): explicit language
  matching and fallback beyond the existing exact-match rules.
- [Speech Dispatcher feasibility](plans/speech-dispatcher.md): external playback,
  capability reductions and completion questions before implementation.
- [Session configuration and reload](adr/0011-session-configuration-and-reload.md):
  proposed coordinated preference reload and later configuration Apply.

Completed plans contribute lasting requirements to guides/references and results
to evidence, then leave the working tree. Git retains the implementation history.
