# Omnivox

Omnivox speaks text from Emacsvox or Emacspeak on macOS, Windows and Linux.
It also plays tones and auditory icons. It runs as a separate process, so you
can check speech from a terminal before configuring Emacs.

## Binary releases

- **macOS (Apple Silicon or Intel).** With Homebrew installed, run
  `brew install bartbunting/omnivox/omnivox`, then
  `"$(brew --prefix omnivox)/bin/omnivox" --check`.
  To upgrade, run `brew update` and `brew upgrade omnivox`, then restart
  speech in Emacs. [Homebrew setup and removal](.github/DEPLOYMENT.md#macos-with-homebrew)
- **Ubuntu 24.04 or 26.04 on amd64.** Install the release's Debian package,
  then run `omnivox --check` as your usual desktop user.
  [Debian package installation](docs/guides/debian-packages.md#release-packages)
- **Windows x64 or ARM64, Linux x64, or macOS without Homebrew.** Download
  the archive for your platform and its checksum manifest from the same
  release. Verify the checksum, then extract the whole archive into its own
  directory. From there, run
  `.\omnivox.exe --check` in PowerShell or `./omnivox --check` in a shell.
  [Stable release downloads](https://github.com/bartbunting/omnivox/releases/latest) ·
  [Verify and install an archive](.github/DEPLOYMENT.md#installing-an-archive)

With device output, you should hear a tone and speech. If either is missing,
check the printed results before starting Emacs. [Speech diagnostics](docs/guides/diagnostics.md)

To try a testing release alongside the stable Mac installation, use the separate
`omnivox-pre` formula. [Prerelease installation](.github/DEPLOYMENT.md#prereleases)
The deployment guide lists the [platforms, optional companions and corresponding
source](.github/DEPLOYMENT.md#published-artifacts) for each distribution.
For changes between versions, see the [changelog](CHANGELOG.md).

## Integration choices

**Emacsvox** comes with its own Omnivox launcher and Lisp adapter. It uses
structured speech for voice palettes, the Voice Workbench, tracked playback
and timed actions. Follow the [Emacsvox speech server guide](https://github.com/bartbunting/emacsvox/blob/master/docs/manual/chapters/speech-backends.org).
For a Windows server built from WSL, use the
[Emacsvox staging procedure](#emacsvox-on-windows-under-wsl).

**Upstream Emacspeak** uses the `omnivox-voices.el` supplied with the Omnivox
release or in this repository's `elisp/` directory. It sends the
[Emacspeak line protocol](docs/protocols/legacy.md) through Emacspeak's
`dtk-*` interfaces. [Set up the Emacspeak adapter](#standalone-emacspeak-integration)

## Current engines

| Platform | Default/native engine | Other available engines |
|---|---|---|
| macOS | AVSpeechSynthesizer | eSpeak NG and bundled TGSpeechBox; optional Piper, RHVoice, Flite, and RuTTS helpers |
| Windows | WinRT SpeechSynthesizer | eSpeak NG and bundled TGSpeechBox; optional Eloquence, DECtalk, Piper, RHVoice, Flite, and RuTTS helpers |
| Linux | eSpeak NG | optional Piper, RHVoice, Flite, and RuTTS helpers; bundled TGSpeechBox; development Eloquence/Outloud and DECtalk companions |

The Windows Eloquence and DECtalk engines run in separate 32-bit helper
processes and require user-supplied proprietary runtimes. Windows release
archives beginning with v1.7.1 include the helpers, their GPL notice, and exact
corresponding source; Omnivox and Emacsvox do not distribute those runtimes.
When their helpers and runtimes are present,
they can be selected as the initial server preference or as an exact diagnostic
engine with `--engine eloquence` or `--engine dectalk`. The
[helper source and build](windows-helpers/README.md) live in this repository;
Emacsvox consumes those outputs when staging its WSL Windows bundle. Piper,
Flite, and RuTTS are source-built companions; RHVoice loads a user-installed
runtime. Their native code never enters the main server process. The
[RHVoice guide](docs/engines/rhvoice.md) covers runtime installation and verification.
Speech Dispatcher remains a design proposal, not an implemented backend.

[Clarus](docs/engines/clarus.md) comes with local `make dev` and `make build`
builds. Try `target/debug/omnivox --engine clarus --check` after `make dev`.
Its helper includes all 15 language packs. The default engine stays the same.
Public packages await [redistribution review](docs/LICENSING.md#clarus-integration).

On Windows you can also [compare OpenEVV with Eloquence](windows-helpers/README.md#openevv).
With the development server and its matching helper, set `OMNIVOX_OPENEVV_DLL`
to the absolute Windows path of your OpenEVV 0.7 x86 DLL. The two engines
run separately. Enabling OpenEVV leaves your default speech unchanged.

Linux development builds also stage separate
[Eloquence/Outloud and DECtalk helpers](linux-helpers/README.md), which load
user-installed libraries and voice data. DECtalk and Eloquence through Voxin
3.4 have passed local WSLg synthesis, cancellation, and Dired checks. Voxin's
standard user installation is discovered automatically; its licensed runtime
and voice data remain outside Omnivox builds.

Current supported `make build` and `make dev` stage the portable RHVoice helper
and the source-built Flite SLT and RuTTS companions, and enable discovery of
RHVoice, Flite, RuTTS, and Piper companions. They do not link those engines
into the main server. `make build-piper` stages Piper's separate native payload
when wanted.

Server mode registers all available built-in engines for runtime routing and
fallback. Windows retains WinRT and eSpeak plus configured proprietary
helpers; macOS retains AVSpeechSynthesizer and eSpeak; Linux retains eSpeak.
A staged RHVoice, Flite, or RuTTS helper registers on any desktop platform; a
Piper-enabled server registers Piper when a model is configured. `--engine`
changes the initial preference without hiding the other registered engines.
Registration makes an engine available to routing;
it does not promise that engines synthesize in parallel.

TGSpeechBox is a bundled formant engine with seven profiles and 22 languages.
The standard build and generic archives include its helper, language packs and
phonemizer data. It runs in a separate process and provides portable rate,
pitch, pitch-range and volume controls plus five native voice-quality controls.
Its measured rate curve follows the Eloquence reference until the native
ceiling, and exact requested anchors support progressive capitalization tones
and timed actions. See the [TGSpeechBox guide](docs/engines/tgspeechbox.md)
for build instructions and platform qualification limits.

Speech rate is normalized with measured per-engine curves so an ordinary
logical-voice change does not also cause a large avoidable speed change.
Engines still saturate at their real native limits, and individual voices can
vary. See the [speech-rate calibration guide](docs/reference/rate-calibration.md) for the
reference voices, repeatable WAV-duration audit, and current macOS limitation.

The eSpeak backend is compiled from source. Supported local builds stage the
matching generated voice data beside the executable, and generic GitHub release
archives include that `espeak-ng-data` directory and its third-party notices.
Keep those directories together when relocating a build. `ESPEAK_NG_DATA` can
still select another compatible data parent explicitly. Emacsvox's Windows
release path independently stages and records its pinned runtime inputs.

## Highlights

- Bounded, nonblocking protocol admission and synthesis handoff.
- Deterministic logical-voice resolution across engines and physical voices,
  with runtime fallback, health circuits, and recovery probes.
- Empirically calibrated, monotonic speech-rate mapping across measured
  engines, with truthful saturation at native limits.
- Canonical stereo 44.1 kHz PCM processing, silence trimming, volume and
  channel control, and post-synthesis filtering, chorus, reverb, and echo.
- Structured Aural timelines with speech spans, inserted or overlaid audio and
  tones, semantic events, persistent effects, multipart transport, and tracked
  terminal status.
- Domain-scoped replacement: admission of a newer keyed presentation
  atomically cancels queued, synthesizing, and buffered work in the same
  replacement domain without clearing ordered, urgent, or unrelated output.
  Failed admission leaves the older work intact. Active speech uses a short
  de-click fade.
- Playback-synchronized word, sentence, phoneme, native-index, semantic, and
  degradation events where the selected engine can provide them.
- Generation-aware isolation for native synthesis calls that cannot be
  interrupted safely, and killable helper processes where process isolation
  permits stronger cancellation.
- Bounded audio-resource decoding and immutable shared PCM for timeline reuse.
- Persistent privacy-conscious diagnostics; synthesis text is excluded unless
  the user explicitly opts in, while operational metadata remains available.

See [STATUS.md](docs/STATUS.md) for current limitations and
[ARCHITECTURE.md](docs/ARCHITECTURE.md)
for ownership and data flow.

## Prerequisites

These tools are needed for source builds, not for the Homebrew or release-archive
installation above.

- [rustup](https://rustup.rs/). The checked-in `rust-toolchain.toml` selects
  the exact supported Rust release.
- Python 3, used by the supported build wrapper to stage the eSpeak NG data
  generated by Cargo's locked dependency build.
- A C/C++ toolchain, CMake, and Clang/libclang available to bindgen for the
  eSpeak NG backend build.
- On Linux, `pkg-config` and ALSA development headers (`libasound2-dev` on
  Debian/Ubuntu or `alsa-lib-devel` on Fedora) for the rodio/cpal audio backend.
- Platform build tools: Xcode command-line tools on macOS or Visual Studio
  build tools on Windows.

For native MSVC builds, set the compatibility include in the same PowerShell
session before building or testing:

```powershell
$header = (Resolve-Path tools/msvc-compat.h).Path
$env:CL = '/FI"' + $header + '"'
```

This supplies the missing `__has_include_next` feature probe used by the pinned
eSpeak headers, selecting their existing Windows fallback. MinGW builds do not
need this setting. The release CI uses the same header and compiler option.

Normal Cargo entry points are locked because `Cargo.lock` is part of the
application release contract. Do not substitute an unpinned Rust toolchain or
unlocked dependency resolution when diagnosing the repository.

## Build and validation

```sh
make build       # locked release build plus adjacent eSpeak runtime data
make dev         # locked debug build plus adjacent eSpeak runtime data
make fmt-check   # non-mutating format check
make test        # locked default-member tests
make lint        # locked default-member/all-target Clippy with warnings denied
make linux-helpers  # Linux interfaces only; runtimes remain user supplied
make windows-helpers-test  # source-contract checks for Windows helpers
make windows-helpers-startup-test  # missing-runtime test on Windows/WSL
```

The full workspace check, including non-default workspace members, is:

```sh
cargo test --locked --workspace
```

Build the optional Piper helper and Piper-enabled server together with:

```sh
make build-piper
```

The standard build already stages the Flite v2.2 companion with its sole
compiled-in `cmu_us_slt` voice. To prepare or build only that companion:

```sh
make prepare-flite
python3 tools/prepare_flite_inputs.py --check
make build-flite
```

The first preparation downloads the exact checksum-locked upstream source;
subsequent builds can use the verified cache offline. Optional local English
Clustergen `.flitevox` files are accepted through `OMNIVOX_FLITE_VOICES` and
are never downloaded or redistributed. The [Flite companion guide](docs/engines/flite.md)
covers release installation, the six-target build matrix, capabilities,
verification, licensing, and removal.

The standard build also stages RuTTS v6.3.3 with its built-in male and female
Russian voices. It is self-contained and built without the separate RuLex
dictionary stack:

```sh
make prepare-rutts
python3 tools/prepare_rutts_inputs.py --check
make build-rutts
```

The [RuTTS companion guide](docs/engines/rutts.md) covers release installation,
Unicode-to-KOI8-R routing, manual stress annotations, the six-target build
matrix, verification, licensing, and removal.

`make build` and `make dev` include TGSpeechBox. To build and verify only its
native release payload from a clean checkout:

```sh
make verify-tgspeechbox
make verify-tgspeechbox-source
```

The [TGSpeechBox guide](docs/engines/tgspeechbox.md) also documents Windows x64
GNU builds from WSL, profiles, calibrated controls, requested anchors,
verification, licensing and removal.

The Piper native build uses the vendored `v1.7.0` C API from the maintained
[`OHF-Voice/piper1-gpl`](https://github.com/OHF-Voice/piper1-gpl) project. It
requires CMake 3.26, a C++17-capable compiler, and currently requires network
access on the first build to download target-specific, checksum-locked eSpeak
NG, Sonic, and ONNX Runtime 1.22.0 inputs. Repeated native builds verify that
cache and can run offline. `make build-piper` stages an isolated
`target/release/piper/`
directory with the helper, native libraries, matching eSpeak data, notices,
provenance, and checksums. `make package-piper` creates a deterministic native
companion candidate: `.tar.gz` for Linux/macOS and `.zip` for Windows.
`make verify-piper` verifies the extracted runtime. Set `PIPER_MODEL` to a
licence-reviewed local model to add real end-to-end synthesis. Linux x64,
Windows x64, and both macOS architectures now pass native staging,
deterministic archive verification, and CI-only real synthesis. The exact CI
voice is locked and reviewed for CI-only use, remains excluded from release
artifacts, and is not presented as a user recommendation.
`make package-piper-source` creates the deterministic corresponding-source and
locked-build-input candidate; `python3 tools/verify_piper_source.py` checks it
against the committed Git tree and resolves the included Cargo sources
offline. The tag workflow builds and re-verifies all four companions and that
source artifact. Piper companion archives are published beginning with v1.6.4.
Release binaries are not code-signed or notarized. Native Piper code remains
confined to the helper executable.

Running Piper requires a compatible `.onnx` model and its adjacent
configuration, named either `<model>.onnx.json` or `<model>.json`. Model
compatibility and licensing depend on the model source; Omnivox does not
currently distribute or endorse a model catalogue. The
[Piper companion guide](docs/engines/piper.md) covers build, installation,
configuration, verification, upgrade, and removal.

The test suite changes frequently, so documentation does not embed a test
count. A passing suite establishes correctness coverage; it is not a latency
measurement.

`tools/build.py` runs the distributable build step because Cargo has no
reliable post-build hook: it runs a locked Cargo build, identifies the actual
`espeak-rs-sys` output reported by Cargo, and stages its data and notices in the
same profile directory as the executable, together with `LICENSE` and
`LICENSING.md`. Direct `cargo build` remains useful for compiler diagnostics
but does not create that complete runtime payload.

## Debian packages

Beginning with 1.8.0, releases include an amd64 Debian package for Ubuntu 24.04
and 26.04. Build a local development package with `make package-deb`. See the
[Debian guide](docs/guides/debian-packages.md) for installation, Ubuntu compatibility, payload
boundaries, and verification.

## Remote Emacs (preview)

Omnivox 1.8.0 introduces the preview `omnivox --serve` service on the
workstation, with remote Emacsvox connecting through an authenticated SSH
reverse forward. Engines and audio stay local; foreground and notification
speech have separate workers. See the [remote setup guide](docs/guides/remote-speech.md).

## Emacsvox on Windows under WSL

Omnivox contains the Eloquence and DECtalk helper source and build targets. The
Emacsvox repository provides the reproducible Windows bundle, pinned helper build
inputs, runtime provenance, and content-addressed launcher selection:

```sh
cd /path/to/emacsvox
make windows-omnivox
```

The release target requires clean tracked worktrees. For local testing of
active changes, use `make windows-omnivox-dev`; it records both repositories'
tracked-diff hashes in the staged provenance. In Emacsvox, select the server
with `M-x omnivox`. Restart Emacsvox after staging a new content-addressed
runtime; existing speech-server processes continue running the executable
with which they started.

The full release contract is in the Emacsvox document
`servers/omnivox-release/README.org`.

## Standalone Emacspeak integration

If you built Omnivox from source, install the binary and its runtime files:

```sh
make install
```

`make install` keeps `espeak-ng-data` and `third-party-licenses` beside the
installed executable. It defaults to `~/.cargo/bin`; set
`OMNIVOX_INSTALL_BIN` when Cargo installs binaries elsewhere.

Make `omnivox` discoverable on `PATH` or place it in Emacspeak's `servers`
directory. When Omnivox should own auditory-icon playback, add a line containing
only `omnivox` to `/path/to/emacspeak/servers/.servers`:

```text
omnivox
```

The adapter requires `emacspeak-preamble`, so the Emacspeak `lisp` directory
must already be on `load-path`. Load the adapter after that prerequisite is
available but before `emacspeak-setup` completes:

```elisp
(add-to-list 'load-path "/path/to/omnivox/elisp") ; source checkout
;; For the archive layout in the deployment guide, use:
;; (add-to-list 'load-path "~/.emacs.d/lisp/omnivox")
(require 'omnivox-voices)

;; Omnivox uses a 0--100 rate scale; larger values are faster.
(setq omnivox-speech-rate 60
      omnivox-voice-id "")       ; Empty means the engine default.

(setq dtk-program "omnivox")
(require 'emacspeak-setup)
```

These `dtk-*` names belong to upstream Emacspeak. Emacsvox intentionally uses
the generic `tts-*` namespace and its own Omnivox adapter. The compatibility
module tracks current Emacspeak APIs; the project does not yet claim a minimum
Emacs or Emacspeak version, so test it with the checkout you intend to deploy.

### eSpeak NG face voices

To hear Emacspeak face changes with eSpeak NG, select the engine and an
explicit eSpeak voice before loading `emacspeak-setup`. For example, this
selects American English on a Mac or Linux host:

```elisp
(setenv "OMNIVOX_ENGINE" "espeak")
(setq omnivox-voice-id "espeak:gmw/en-US")
```

Restart the speech server after changing its startup engine. Use a voice ID
from that engine's inventory on your host. Manual definitions made with
`omnivox-define-voice` take precedence over the default ACSS styles.

## Command-line use

To try a voice without changing your Emacs session, list the voices for the
engine you want, then run a one-off speech check. For example, on macOS or
Linux with the bundled eSpeak data:

```sh
omnivox --engine espeak --list-voices
omnivox --engine espeak --voice espeak:gmw/en-GB-x-rp --rate 0.6 --check
```

The check prints the voice used for synthesis. With device output you can
listen to it. To inspect a recording instead, run this in a writable directory:

```sh
omnivox --engine espeak --rate 0.6 --dump-wav espeak:gmw/en-GB-x-rp sample.wav "Test voice selection."
```

This writes `sample.wav` and the engine output before processing in
`sample_raw.wav`. On Windows, copy the exact ID from the Windows voice list.
Run `omnivox --help` for other startup options, including channel and volume.

Piper additionally uses `--engine piper --piper-model /path/to/model.onnx`,
with the matching JSON configuration beside the model. Diagnostic actions
select an explicit engine exactly and fail if it is unavailable; `--check` and
`--dump-wav` honor the voice, rate, pitch, voice-volume, and Piper-model flags.
Without an action option, Omnivox runs the stdin speech-server protocol.
`--audio-output null` runs the complete synthesis, processing, marker, and
tracked-completion path without opening an audio device. It consumes PCM as
quickly as possible, so it is useful for automation and benchmarks but does
not validate real-time playback, underruns, or acoustic onset.

See [configuration.md](docs/guides/configuration.md) for the complete CLI and environment
reference.

## Diagnostics

`omnivox --check` exercises engine and audio initialization. The Emacsvox WSL
launcher also writes private, rotated log parts for each session. To collect a
bounded bundle without memory-dump contents or process command lines:

```sh
tools/collect_diagnostics.sh
```

See [docs/guides/diagnostics.md](docs/guides/diagnostics.md) before enabling full synthesis
text or Windows crash dumps; both can contain private spoken content. The
collector strips synthesis-text records and common private paths, but its
output still requires review before sharing.

Useful distinctions when investigating responsiveness:

- normal session logs correlate protocol admission, synthesis queue wait,
  engine calls, audio queueing, mixer-source onset, and terminal playback by
  dispatch ID using process-local elapsed times;
- a protocol write or tracked terminal record is not proof of physical audio;
- playback marker events report mixer-source consumption and may precede the
  audible device output by its buffer latency;
- cold engine/model startup must be separated from warm interactive latency;
- replacement cancellation varies by engine, although stale PCM is never
  admitted after cancellation.

## Documentation

The [documentation index](docs/README.md) groups maintained references,
protocol specifications, operational guides, active plans, and historical
material. Start with [STATUS.md](docs/STATUS.md) for current support and
limitations, or [configuration.md](docs/guides/configuration.md) for configuration.

## Licensing

Omnivox-authored source is available under the [MIT License](LICENSE), except
where a file carries another notice. The
[component licensing map](docs/LICENSING.md) explains the separately licensed
Emacspeak adapter, eSpeak NG, optional Flite, RuTTS, and Piper integrations,
proprietary runtimes, and other dependencies.

Distributed executables statically incorporate GPL-3.0-or-later eSpeak NG and
must be conveyed in compliance with the applicable terms for that combined
binary. Supported builds package the eSpeak NG data and applicable GPL,
Unicode, NetBSD, and Sonic notices in `third-party-licenses`; preserve that
directory when redistributing the payload.
