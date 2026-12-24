# Omnivox Project Status

The current stable release is **1.19.2** (2 December 2026, Sydney).
It fixes eSpeak cutting off capitalized Markdown headings that contain an
apostrophe. The opt-in testing formula provides 1.19.0-pre.6.
[Changelog](../CHANGELOG.md) ·
[1.19.2 publication report](benchmarks/2026-12-02-1.19.2-publication.md)

The 1.20.0 workspace includes [Clarus](engines/clarus.md),
[Keynote Gold, Klatter and Glottis TTS](engines/local-helpers.md).
The [licensing map](LICENSING.md#clarus-integration) records the reviewed
inputs. Publication still requires the native package checks, followed
by the Homebrew update. The platform defaults are unchanged.

On macOS, 1.19.0 keeps your selected voice if a legacy client requests
an unavailable one. Intel and Apple Silicon runners verified voice selection
using null audio on the pre.6 candidate. Listening with Reed and physical
headset recovery remain open. [Mac listening checklist](guides/macos-audio-devices.md#listening-checklist)

[Architecture](ARCHITECTURE.md) explains how the server works. The
[roadmap](ROADMAP.md) tracks proposed work and remaining acceptance checks.

Development `main` includes independent ordinary-worker preferences under
[ADR 0017](adr/0017-independent-host-preference-reload.md). The
[resident preference implementation](protocols/control.md#independent-local-punctuation-reload)
and paired Emacsvox command/editor integration replace the private test socket.
[Delivery evidence](benchmarks/2026-11-10-resident-reload.md) records native failure
checks, client and performance qualification separately. The
[complete host preference extension](benchmarks/2026-11-10-host-preferences.md)
adds capital pitch, chunking and saved Reset defaults with the same independent
boundary. Paired [retained recovery](benchmarks/2026-11-10-retained-recovery.md)
handles confirmed native worker failure without replacing the healthy peer.
[Receipt reconciliation](benchmarks/2026-11-10-retirement-receipts.md) restores
speech after lost replies while preserving the damaged/missing-evidence boundary.
[Minimal emergency speech](benchmarks/2026-11-10-emergency-speech.md) now bypasses
damaged or unwritable management state after proven native cleanup under
[ADR 0018](adr/0018-minimal-emergency-speech.md). A bounded
[owner-failure experiment](benchmarks/2026-11-10-owner-authority.md) confirms the
need for independent cleanup authority. The opt-in
[Linux integration](benchmarks/2026-11-10-guard-integration.md) now covers owner
loss and blocked forwarding with a surviving guard, including compiled-client
minimal recovery. Guard loss remains blocked. Integrated Linux partial-transfer
and status-backpressure checks pass. The
[Windows transport investigation](benchmarks/2026-11-10-windows-guard-qualification.md)
found that job accounting could precede actual helper completion. The bounded
[handoff experiment](benchmarks/2026-11-10-guard-handoff-and-preparation.md) and
[Rust components](benchmarks/2026-11-10-windows-owned-creation.md) led to
[integrated guarded eSpeak/Flite](benchmarks/2026-11-10-windows-creation-integration.md):
actual process ownership, native failure checks and compiled-client recovery now
pass. The [multi-engine follow-up](benchmarks/2026-11-10-windows-multi-engine.md)
extends Windows x64 coverage to WinRT, RuTTS, TGSpeechBox, Eloquence, DECtalk and
RHVoice, including six independently retained helpers in each worker.
It remains opt-in; unsupported engines use ordinary launch and lightweight reload.
Concurrent client bridge preparation now also applies to ordinary startup.
The expanded timing probes leave a Flite replacement penalty and a foreground
handover gap unresolved; functional engine coverage is not performance acceptance.
The [delivery plan](plans/lightweight-preference-reload.md) lists the remaining
engine, listening and native macOS checks. Omnivox 1.19 includes
independent preference reload.
The qualified personal Windows and WSL development launchers are separate
deployments. Updating an installed server requires staging the new executable.
The experimental guard and early-discovery switches remain opt-in.

[Omnivox 1.18.0 is published](https://github.com/bartbunting/omnivox/releases/tag/v1.18.0).
It adds individual tone gain, waveforms, Pulse width, pitch sweeps and shaped
envelopes. All 74 release jobs passed, and the Homebrew and Emacsvox installer
follow-ups completed. Windows x64 development-runtime listening acceptance is
recorded; physical timing and broader listening coverage remain open. The
[release reports](benchmarks/README.md#omnivox-1180-release-evidence) retain the
exact builds, checks and limits.

[Omnivox 1.17.0 is published](https://github.com/bartbunting/omnivox/releases/tag/v1.17.0).
It includes bundled TGSpeechBox and native voice controls, Emacspeak eSpeak
styles, named punctuation profiles and local configuration editing.

[Omnivox 1.16.1 is published](https://github.com/bartbunting/omnivox/releases/tag/v1.16.1)
with a fix for eSpeak stopping partway through speech at faster rates. Its
[candidate report](benchmarks/2026-10-08-1.16.1-candidate.md) records the local
checks and platform limits. Later releases retain this fix.

[Omnivox 1.16.0 is published](https://github.com/bartbunting/omnivox/releases/tag/v1.16.0)
with palette-aware character feedback. Its
[publication checks](benchmarks/2026-09-30-1.16-publication.md) retain all 64
passing jobs, two ARM64 helper-timeout retries and the verified 28 public assets.
The [candidate checks](benchmarks/2026-09-30-1.16-candidate.md) passed on Linux
and the full native Windows development runtime. Main now includes the
previously separate published release history.

[Omnivox 1.15.0 is published](https://github.com/bartbunting/omnivox/releases/tag/v1.15.0).
The [publication checks](benchmarks/2026-09-28-1.15-publication.md) retain the
release identity, all 64 passing jobs and verification of the 28 public assets.
The [candidate report](benchmarks/2026-09-28-1.15-candidate.md) records Linux
and native Windows checks for punctuation configuration/editor support and the
streaming onset fix. The `most` punctuation level remains deferred. Named profiles arrived in
1.17.0, and 1.19 supports local preference reload. The earlier
[1.14.0 candidate](benchmarks/2026-09-28-1.14-candidate.md) retains the successful
physical Windows headphone-switching follow-up.

## Implemented

| Area | Current capability | Maintained reference |
| --- | --- | --- |
| Admission | Bounded legacy/control input, atomic multipart timelines, generation-safe queue admission and cancellation. | [Legacy](protocols/legacy.md), [control](protocols/control.md), [timeline](protocols/presentation-timeline.md) |
| Routing | Stable physical identities, ordered logical choices, runtime fallback, exclusions, health circuits and asynchronous helper recovery. | [Architecture](ARCHITECTURE.md#voice-identity-routing-and-tuning) |
| Voice customization | Shared → actual choice → context composition; private exact/full previews; typed qualified native controls. Control envelope 1, timeline versions 1–7, markers 1–4 and helper versions 1–6 retain compatibility. | [Layered tuning](protocols/voice-choice-tuning.org), [native parameters](protocols/engine-voice-parameters.md) |
| Richer tones (1.18.0) | Negotiated standalone and timeline tones share gain, waveforms and cancellable envelopes. The version-2 capability adds Pulse width, Sawtooth, linear pitch sweeps and exponential ADSR. Native release gates and Windows development-runtime listening acceptance are recorded. Emacsvox's shared editor covers spelling, capitalization and pitch-based indentation; destination-specific and broader listening checks remain open. Classic defaults are preserved. | [Protocol](protocols/presentation-timeline.md#richer-tones-version-6), [plan](plans/richer-tones.md), [release evidence](benchmarks/README.md#omnivox-1180-release-evidence) |
| Character feedback (1.16.0) | Negotiated palette-aware isolated characters retain actual-choice tuning, character rate, cancellation and configured capital pitch. Linux and native Windows client checks pass. | [Protocol](protocols/presentation-timeline.md#palette-aware-isolated-characters), [candidate checks](benchmarks/2026-09-30-1.16-candidate.md) |
| Discovery | Concurrent helper initialization before initial inventory, verified bounded caches and on-demand exact eSpeak variants. | [Architecture](ARCHITECTURE.md#configuration-and-engine-discovery), [variants](engines/espeak-variants.md) |
| Engine configuration v1 | Strict local `config.json`/helper manifests, immutable launch snapshots, local permissions, paired startup/Apply acknowledgements and remote session retention. Blocked startup retains ownership without delaying admission; the first implementation slice passes its development acceptance checks. | [Configuration](guides/configuration.md), [acceptance audit](benchmarks/2026-09-28-engine-framework-audit.md) |
| Speech configuration v2 (1.14.0) | Configurable 1–100-word synthesis windows shared across lanes and retained on reset/recovery. Omnivox 1.18 defaults to 15 words and 1.19 defaults to 30. Linux and native Windows process checks pass. | [Contract](reference/engine-configuration.md#configuration-version-2), [acceptance](benchmarks/2026-09-28-host-chunk-configuration.md) |
| Punctuation configuration v3 (1.15.0) | Sparse names/preservation for none/some/all, unchanged ASCII defaults and common Unicode coverage. Local review/edit service and Emacs interface implemented. Linux/Windows configuration and recovery, graphical checks and the WSL-to-Windows editor pass; native macOS editor and listening acceptance remain open. | [Contract](reference/engine-configuration.md#punctuation-tables), [candidate checks](benchmarks/2026-09-28-1.15-candidate.md), [editor acceptance](benchmarks/2026-09-28-punctuation-editor.md), [two-stage plan](plans/punctuation-configuration.md) |
| Named punctuation profiles v4 (1.17.0) | Built-in inheritance and sparse overrides, immutable startup tables, negotiated discovery/selection and atomic local editing. Emacsvox retains built-in fallbacks for missing or disagreeing worker catalogues. Audible acceptance remains separate. | [Contract](reference/engine-configuration.md#configuration-version-4-named-punctuation-profiles), [plan](plans/punctuation-configuration.md) |
| Local engine configuration editor (1.17.0) | Review and revision-checked atomic saving of routing and overrides, preserving unrelated fields. Saving requires a separate speech restart for activation. | [Contract](reference/engine-configuration.md#local-engine-settings-editor) |
| Saved speech defaults (1.14.0) | Voice, rate, pitch, volumes, punctuation, CamelCase splitting and character speed; reset restores the captured file baseline. Linux and native Windows process checks pass. | [Contract](reference/engine-configuration.md#saved-speech-defaults), [decision](adr/0009-local-speech-preferences.md#keep-speech-defaults-and-host-policy-distinct), [acceptance](benchmarks/2026-09-28-saved-speech-defaults.md) |
| Capital pitch and saved output (1.14.0) | Global capital pitch with engine overrides or off; saved backend, channel and PulseAudio latency request. Linux and native Windows process checks pass. | [Capital pitch](reference/engine-configuration.md#capital-letter-pitch), [audio settings](reference/engine-configuration.md#audio-output-settings), [acceptance](benchmarks/2026-09-28-capital-pitch-and-audio-settings.md) |
| Managed voices | Reviewed Piper, Flite, MBROLA and RHVoice acquisition; disabled installation, immutable generations, explicit two-worker Apply/rollback and reviewed removal. | [Voice management](guides/voice-management.md), [formats](reference/voice-library.org) |
| Native validation | Disposable bounded native probes, before/after evidence, ownership journals and recorded-cleanup recovery. | [Validation](guides/native-voice-validation.md) |
| Synthesis | Buffered and bounded progressive PCM, source-mapped anchors, actual-attempt settings and no replay after audio commitment. | [Helper protocol](protocols/helper.md), [prepared synthesis](reference/prepared-synthesis.md) |
| Presentation | Canonical stereo 44.1 kHz PCM, trimming, effects, inserted/overlaid resources, independent speech/tone/sound streams and tracked source completion. | [Architecture](ARCHITECTURE.md#audio-and-presentation-ownership) |
| Output | Default device output, explicit null diagnostics, and opt-in native PulseAudio on Linux. Windows and macOS output in 1.19 support exact-ID devices and independent live Apply without fallback or replay. The [1.19 testing prerelease](benchmarks/2026-11-14-1.19-prerelease-publication.md) passes native Mac build and synthesis gates; physical CoreAudio switching and listening await the [Mac test checklist](guides/macos-audio-devices.md). Linux native PulseAudio selection and active disconnect/reconnect pass with two virtual sinks. | [Configuration](guides/configuration.md), [device contract](protocols/audio-devices.md), [selection plan](plans/audio-device-selection.md), [ADR 0005](adr/0005-native-pulseaudio-output.md) |
| Live local channels | Negotiated temporary speech/tone/sound routing with no worker restart. Emacsvox retains the notification override through Reset and recovery, with separate Save. Native Windows and WSL-to-Windows Eloquence/DECtalk checks pass. Windows Left/Right and independent-device listening are accepted; acoustic timing remains unmeasured. | [Contract](protocols/control.md#local-output-channel-selection), [qualification](benchmarks/2026-11-13-live-notification-routing.md), [listening](benchmarks/2026-11-13-audio-device-listening.md) |
| Remote speech | Preview authenticated loopback service over SSH forwarding; independent foreground/notification workers and reconnect without replay. | [Remote setup](guides/remote-speech.md) |
| Diagnostics | Correlated admission/synthesis/playback records, sensitive text opt-in and optional Windows crash dumps. | [Diagnostics](guides/diagnostics.md) |

## Platform and CI coverage

| Platform | Qualified core / optional-runtime boundary | Generic release artifact |
| --- | --- | --- |
| macOS ARM64 and x64 | AVSpeechSynthesizer and eSpeak; native Piper, Flite and RuTTS companion gates. Streaming native/null-output checks passed on both architectures; audible Emacs streaming acceptance remains open. | Yes; core Homebrew installation also available |
| Windows x64 | WinRT and eSpeak; RHVoice runtime acceptance; Piper, Flite, RuTTS, user-runtime Eloquence/DECtalk and TGSpeechBox have their respective native checks. | Yes |
| Windows ARM64 | WinRT and eSpeak; Flite/RuTTS companion gates. Do not infer qualification of other runtimes from x64 results. | Yes |
| Linux x64 | eSpeak; RHVoice runtime acceptance; Piper, Flite and RuTTS companions. ECI/DECtalk and MBROLA retain development qualification below. | Yes; Ubuntu 24.04 ABI baseline |
| Linux ARM64 | Flite/RuTTS companion gates; RHVoice helper compile coverage. No generic-server runtime/release job. | No |

Generic native release jobs verify relocated draft assets and eSpeak synthesis;
Windows and macOS also verify their system engine. Debian amd64 packages are
checked on Ubuntu 24.04 and 26.04. Release binaries remain unsigned. Exact gates,
source requirements and installation instructions belong to the
[deployment guide](../.github/DEPLOYMENT.md), [Debian guide](guides/debian-packages.md) and
[licensing map](LICENSING.md).

Core Homebrew installation, reinstall, packaging-revision upgrade and removal
passed on Intel and Apple Silicon. A real upgrade between upstream versions and
audible Emacs use remain outstanding. [Retained platform results](benchmarks/2026-09-27-retained-platform-results.md)
include the source and CI identities; formula updates remain explicit.

## Engine qualification and limits

| Engine | Evidence and limits |
| --- | --- |
| eSpeak NG | Packaged discovery and synthesis on generic release targets; progressive PCM and source-accurate anchors. Variant checks use actual native identities; null output does not prove listening quality. |
| WinRT | Native Windows release checks. Uncancellable calls may continue quarantined after their stale PCM is suppressed. |
| macOS | Bounded callback streaming on Intel/Apple Silicon; no native markers. Rate remains system-native pending calibration. See [macOS guide](engines/macos.md). |
| Piper | Relocated companions and real CI-model synthesis on Linux x64, Windows x64 and both Macs. Models remain separate; one resident model per helper. No native markers. See [Piper](engines/piper.md). |
| RHVoice | Real 1.14.0 C API synthesis, markers, ACSS, cancellation and shutdown on Linux/Windows x64. Compatible 1.14+ 1.x runtime remains user-installed; macOS is compile-only and Windows ARM64 has no accepted runtime. See [RHVoice](engines/rhvoice.md). |
| Flite | Native six-target companion gates, 25 SLT syntheses, relocation, ACSS, cancellation and shutdown. ASCII guarantee and word-boundary anchors; compatible external English voices only. See [Flite](engines/flite.md). |
| RuTTS | All six companion release gates passed for v1.7.1; additional Windows GNU/Linux development evidence. KOI8-R repertoire, two built-in voices, no RuLex or markers. Multi-hour memory and high-rate intelligibility need broader measurement. See [RuTTS](engines/rutts.md). |
| TGSpeechBox | Bundled in generic and Debian releases from 1.17.0. The 1.18.0 native release gates passed, including supported companion targets; this does not establish listening on every platform. Helper 6 exposes five native voice-quality controls with profile-preserving defaults. Exact requested anchors at the default progressive 44.1 kHz rate; 22.05 kHz remains buffered. See [TGSpeechBox](engines/tgspeechbox.md) and [release evidence](benchmarks/README.md#omnivox-1180-release-evidence). |
| Windows Eloquence/DECtalk | User-supplied x86 runtimes; qualified helper-6 native controls and progressive markers. Qualification is runtime-specific. See [Windows helpers](../windows-helpers/README.md) and [native evidence](benchmarks/README.md#functional-acceptance-and-additional-reports). |
| Clarus | [Bundled in 1.20](engines/clarus.md) with 120 presets across 15 language packs, per-voice settings and optional dictionary preload. |
| Klatter | [Bundled in 1.20](engines/local-helpers.md#klatter) with English speech, cancellation and word timing. |
| Keynote Gold | [Bundled in 1.20](engines/local-helpers.md#keynote-gold) using the pinned BeSTspeech C89 code and tables with cancellation and index marks. |
| Glottis TTS | [Bundled in 1.20](engines/local-helpers.md#glottis-tts) with eight English presets, cancellation and requested marks. |
| Linux ECI/DECtalk | Development checks for installed Voxin 3.4 and x64 DECtalk 4.99, including all 17 voices, ACSS, markers and local navigation. Other runtime/architecture combinations and rate calibration remain unverified. See [Linux helpers](../linux-helpers/README.md) and [parity evidence](experiments/2026-09-07-linux-helper-parity.md). |
| MBROLA | Explicit private development helper with Linux/native-Windows acquisition, synthesis and paired Apply/rollback evidence. No macOS or release qualification; no streaming or markers. See [MBROLA](engines/mbrola.md). |

## Current limitations

- Engine configuration v1 passes expanded Linux and native Windows process
  acceptance. Windows capture now omits hidden drive-directory bookkeeping, and
  historical owner records retain package references through retirement; see
  the [Windows evidence](benchmarks/2026-09-28-windows-engine-snapshot.md).
  The [first-slice audit](benchmarks/2026-09-28-engine-framework-audit.md) is complete.
  The [1.13 candidate checks](benchmarks/2026-09-28-1.13-candidate.md) add native
  external-helper process coverage on both Mac architectures. Qualification of
  individual third-party runtimes remains separate.
  The earlier startup-deadline ownership gap has been
  [fixed and regression-tested](benchmarks/2026-09-27-engine-startup-deadline.md).
- Speech Dispatcher is unimplemented.
- The optional adapter is integrated on local Orca main. Say All reports
  confirmed word positions for matching display text. POSIX and WSL-to-Windows
  worker cleanup pass. Daily listening and upstream inclusion remain open.
  See the [delivery plan](plans/orca-backend.md).
- Language selectors match exact case-insensitive tags. General language-range
  matching, automatic detection and language-preserving global fallback are not
  implemented; multilingual native coverage remains incomplete.
- Marker precision and cancellation strength vary by engine. Operations needing
  the whole waveform or unsupported anchors can remain buffered. Immediate legacy
  speech and letter commands use global policy rather than a named logical voice.
- Device output uses the pinned Rodio/CPAL stack. Windows, macOS and Linux
  native PulseAudio workers can select one output per process. Channel routing
  selects left/right/both within that output. Native PulseAudio remains
  opt-in; it cannot repair a stalled shared WSLg/RDP server.
- Remote speech remains single-session preview. Native TLS, automatic tunnels,
  shared multi-user output and arbitrary remote resource uploads are absent.
- Managed runtime availability and platform acceptance vary by provider. A
  generation acknowledgement does not prove residency, audible identity or
  memory savings. Incomplete cleanup blocks conflicting work. Stronger
  power-loss recovery and interrupted-Apply reconciliation remain outstanding.
- Native macOS removal and broader live-client/audible managed-voice acceptance
  remain open. Historical Windows GNU component success is distinct from full
  server/companion and MSVC acceptance; later combined Windows runs qualify only
  the exact scenarios in their reports.
- Normalized rates are approximate across voices. Several engines saturate before
  Eloquence; Linux ECI/DECtalk and macOS still need native rate audits.

## Validation

Use `make fmt-check`, `cargo test --locked --workspace` and applicable Clippy
checks for runtime changes. Real helper/device behavior also needs its native
runtime and relevant platform checks. The [tools guide](../tools/README.md)
documents benchmark, stress and soak harnesses; the [evidence index](benchmarks/README.md)
selects matched baselines and retains raw data and provenance.

Mixer-source consumption, null-output completion, callback success and process
liveness are not acoustic onset or stop-to-silence measurements. Test pass counts
are historical observations, not performance thresholds. Remaining physical
output and long-session work is tracked in [the roadmap](ROADMAP.md).
