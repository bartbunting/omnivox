# GitHub Actions Workflow

[`build.yml`](build.yml) is the authoritative generic, Flite, RuTTS, Piper, and
TGSpeechBox release matrix, plus the core Debian package.
[`piper-native.yml`](piper-native.yml) is a manual, non-publishing validation
workflow for the optional Piper companion. User-facing artifact and
installation details are in [../DEPLOYMENT.md](../DEPLOYMENT.md).
[`macos-timings.yml`](macos-timings.yml) is a manual, non-publishing software
latency comparison on an Apple Silicon macOS 26 runner.

The workflows use Node 24 action releases: checkout v7, setup-python v7,
cache v6, and upload-artifact v7. The release workflow also uses
download-artifact v8 and action-gh-release v3. Artifact uploads retain the
default archived layout; downloads fail if the service digest does not match.
Native build caches include the hosted runner image version in both exact and
restore keys. Cached CMake paths must not cross runner-image upgrades.
Windows builds force-include `tools/msvc-compat.h` through MSVC's `CL` option.
The pinned eSpeak headers call `__has_include_next`, which MSVC does not define.
The header supplies a false result only on MSVC, selecting the upstream headers'
existing Windows branches. Other compilers keep their builtins; dependency
versions and sources remain unchanged.

## Native macOS voice validation

[macOS Streaming Acceptance](macos-streaming.yml) runs the native callback/queue
regressions, adapter tests, Clippy and a silent system-voice streaming probe on
Intel and Apple Silicon. Push a `ci/macos-streaming-*` branch or dispatch it
manually. It publishes no release and does not establish audible acceptance.
See the [streaming guide](../../docs/engines/macos.md) for bounds and limitations.

[macOS Voice Validation](voice-validation-macos.yml) runs the development voice
validator checks on native Intel and Apple Silicon runners. It checks process
cleanup and the sampled memory-footprint cutoff, stages the main executable and
Piper/Flite companions, and runs silent native validation plus cancellation,
deadline, supervisor-exit and unconfirmed-pipe probes. Voice inputs are generated
Piper fixtures and a temporary export of bundled Flite SLT; no trained voice is
downloaded. Run it manually or push a verification branch named
`ci/macos-voice-validation-*`. It uploads its probe log and publishes no
release. See the [validator guide](../../docs/guides/native-voice-validation.md) for limits and
the current acceptance status.

## Manual macOS timing comparison

Run **macOS Speech Timings** with the candidate branch selected and
`baseline_ref` set to a branch, commit, or tag in this repository (default
`v1.10.0`). GitHub requires a manually dispatched workflow to exist on the
default branch before it appears in the Actions UI. This workflow does not
tag, package, or publish a release.

Both revisions build from separate checkouts on the same runner, using Rust
1.97.1, locked dependencies, and matching release flags. The build wrapper
stages each binary's matching eSpeak data. The candidate's benchmark client
drives both servers; an incompatible baseline fails visibly.

Before measurement, five unmeasured WAV syntheses prepare US Samantha by name.
The hosted macOS 26 image initially advertises super-compact Samantha, whose
identity disappeared during the first few calls in the unmodified 1.10.0 trial.
The preparation logs and successive inventories retain that first-use evidence.
The harness then selects one exact Samantha ID present in both builds' fresh
inventories, preferring `com.apple.voice.compact.en-US.Samantha` and otherwise
accepting `com.apple.voice.super-compact.en-US.Samantha`. It records the selected
ID in `selected-voices.json`, the job summary, and every raw benchmark report.
This selection is frozen throughout measurement; a later identity change fails
the comparison. Preparation time is outside both cold and warm measurements.

The comparison uses null output, the selected US Samantha and exact US eSpeak
voices, and character, word, and line workloads. Each of two passes takes five
cold and five warm samples per case, with two warmups per warm case. Build and
engine order reverse on the second pass. A cold sample starts a fresh server
process; it does not reset Apple's voice services or filesystem caches. Missing
voices and unexpected fallback fail the run rather than substituting a voice.
If super-compact is selected, it is a different physical voice from the tester's
compact Samantha. Keep that difference alongside the recorded inventories when
interpreting the comparison.

The `macos-speech-timings-*` artifact retains the OS and toolchain identity,
source commits, binary hashes, inventories, build logs, raw benchmark JSON,
per-process server logs, run order and status, and a Markdown comparison. The
job summary shows pooled p50/p95 source-start timings and their changes. Failed
runs preserve partial evidence and suppress the aggregate comparison. Native
first/last buffer and completion timings remain in the candidate server logs;
see [macOS buffer capture](../../docs/guides/diagnostics.md#macos-buffer-capture).

Timings are observations without a fixed latency gate. Hosted load, installed
voices, and macOS service state differ from a user's Mac. Null output isolates
software synthesis and source consumption; it cannot establish acoustic onset,
device latency, Bluetooth behavior, or the audible benefit of streaming.
Native build and timing results are separate from a tester's listening check.

## Jobs

### `format`

Runs on `ubuntu-latest`, installs Rust/rustfmt 1.97.1, and executes:

```sh
cargo fmt --all -- --check
make docs-check
make deb-package-test release-asset-test
```

The documentation check runs its focused regression tests and resolves targets
and anchors in tracked Markdown and Org, including current-branch GitHub links
to this repository. It does not make network requests. Cross-repository checks
use the optional `make docs-check-paired` target with an Emacsvox checkout.

### `build`

Builds locked release binaries for five targets:

| Matrix name | Runner | Target |
|---|---|---|
| `linux-x64` | `ubuntu-24.04` | `x86_64-unknown-linux-gnu` |
| `macos-arm64` | `macos-15` | `aarch64-apple-darwin` |
| `macos-x64` | `macos-15-intel` | `x86_64-apple-darwin` |
| `windows-x64` | `windows-latest` | `x86_64-pc-windows-msvc` |
| `windows-arm64` | `windows-11-vs2026-arm` | `aarch64-pc-windows-msvc` |

Windows ARM64 build, test, Flite/RuTTS companion, and release-verification
jobs explicitly select the Visual Studio 2026 image. This makes the compiler
transition intentional before the generic `windows-11-arm` label migrates.

The Linux x64 artifact establishes Ubuntu 24.04 as its glibc and C++ runtime
build baseline. macOS and Windows use a native runner for each architecture.
Every artifact contains the main executable, the portable RHVoice helper,
`elisp/omnivox-voices.el`, the
matching generated `espeak-ng-data`, `LICENSE`, `LICENSING.md`, and third-party
notices. It does not contain the RHVoice runtime or voice data. The build
wrapper derives eSpeak data from the exact `espeak-rs-sys` output reported by
Cargo.

Windows artifacts also contain the compiled 32-bit Eloquence and DECtalk
bridge helpers, their GPL notice, and exact corresponding source. Their
proprietary runtimes, dictionaries, and voices remain user supplied. Each
Windows runner verifies IA32 helper startup, missing-runtime reporting,
protocol responsiveness, and clean shutdown before upload.

The main executable enables optional Piper helper discovery on every target.
This does not link libpiper into the server or add the companion to a generic
artifact; the tag-only and manual Piper jobs own that native payload.

The workflow verifies the data, project licensing files, and third-party
notices in all five artifacts. It also runs eSpeak voice discovery from the
packaged data on every native build runner and native WAV synthesis on both
macOS build runners.

### `test`

Runs `cargo test --locked` and
`cargo clippy --locked --all-targets -- -D warnings` on:

- Linux x64;
- macOS ARM64;
- macOS x64;
- Windows x64; and
- Windows ARM64.

The Linux job exercises the Rust tests and Clippy, but does not claim
audio-device playback coverage or compatibility with distributions older than
the Ubuntu 24.04 build baseline.

### `build_piper_release`

Tag builds add native Piper jobs for Linux x64, Windows x64, macOS ARM64, and
macOS x64. Each job performs the same locked-input, native Clippy, relocation,
25-synthesis, cancellation, real-synthesis, and fallback checks as the manual
workflow. The CI model remains outside every uploaded artifact.

Windows x64 Piper builds use the Visual Studio 2022 runner (`windows-2022`)
so the installed libclang can parse the MSVC headers for bindgen. The draft
release job verifies the packaged companion on `windows-2025`.

### `build_tgspeechbox_release`

Tag builds add one Windows x64 GNU job for the experimental TGSpeechBox
companion. It prepares the checksum-locked upstream snapshot, regenerates the
22.05 and 44.1 kHz inventories, lints the target crates, packages the relocated
payload, and exercises 25 syntheses plus streaming, cancellation, health, and
all four advertised ACSS dimensions.

### `build_flite`

Every push, pull request, and release build compiles, tests, lints, stages,
packages, relocates, and exercises the SLT-only Flite companion on six native
runners: Linux x64/ARM64, macOS Intel/Apple Silicon, and Windows x64/ARM64.
Each helper performs 25 syntheses, reports rate/pitch/volume support, accepts an
in-flight cancellation, remains responsive, and shuts down cleanly. The
archive contains Flite's full licence and exact source provenance but no
external `.flitevox` files.

### `build_rutts`

Every push, pull request, and release build compiles, tests, lints, stages,
packages, relocates, and exercises the RuTTS companion on the same six native
runners as Flite. Each helper performs 25 male and five female syntheses,
reports rate/pitch/intonation/volume support, exercises cancellation, remains
responsive, and shuts down cleanly. The archive contains RuTTS's full MIT
licence and exact source provenance; it contains both built-in Russian voices
but no RuLex library or dictionary.

### `package_flite_source`

The tag-only source job creates and verifies
`omnivox-VERSION-flite-source.tar.gz`. It contains the exact tagged Omnivox
tree, checksum-locked upstream Flite v2.2 archive, provenance, and an exhaustive
manifest. Verification reconstructs the prepared Flite source offline.

### `package_rutts_source`

The tag-only source job creates and verifies
`omnivox-VERSION-rutts-source.tar.gz`. It contains the exact tagged Omnivox
tree, checksum-locked upstream RuTTS v6.3.3 archive, provenance, and an
exhaustive manifest. Verification reconstructs the prepared RuTTS source
offline and confirms that RuLex is excluded.

### `package_piper_source_release`

The tag-only source job creates and verifies the platform-neutral
`omnivox-VERSION-piper-source.tar.gz`. It contains the recorded Git tree,
versioned Cargo sources, and seven unique locked native source/build-input
archives used by the four companions.

### `package_tgspeechbox_source`

The tag-only source job creates and verifies
`omnivox-VERSION-tgspeechbox-source.tar.gz`. It contains the exact tagged
Omnivox tree, vendored Cargo and eSpeak NG sources, and the checksum-locked
TGSpeechBox snapshot. Verification repeats the exhaustive-manifest, offline
input-preparation, and offline-Cargo checks.

### `build_deb`

Builds the core amd64 Debian package on Ubuntu 24.04 using the pinned Rust
toolchain and locked normal build. Tag builds require a clean matching source
tag and produce `omnivox_VERSION-1_amd64.deb`; ordinary branch and pull-request
builds use development versions. Both paths test the package in disposable
Ubuntu 24.04 and 26.04 containers, including unprivileged non-silent synthesis,
installed checksums, reinstall, a synthetic revision upgrade, purge, and user
configuration preservation. Only the candidate package and its checksum are
uploaded. Optional engine runtimes and models remain outside the package.

### `package_release`

Runs only for refs beginning `refs/tags/v` and depends on successful format,
generic build/test, six Flite builds, six RuTTS builds, four Piper builds, and
the TGSpeechBox Windows x64 build, the Debian build, and all four source jobs.
It rejects a tag
that does not match the compiled Linux binary version, restores Unix executable
modes after the Actions artifact round-trip, creates five generic archives,
adds all companion and source archives and the Debian package, and writes one
exhaustive SHA-256 file.
Companion jobs upload only the exact workspace-version archive, and the package
job rejects anything other than the 26 documented archives, one amd64 `.deb`,
and that checksum manifest.

### `create_draft_release`

Uploads the packaged archives and checksums to a draft GitHub release, then
checks the remote draft for the same exact 28-asset set. The release is not
public at this stage.

### `verify_release`

Each native runner downloads its exact archive plus `sha256sums.txt` from the
draft release. `tools/verify_release.py` verifies the checksum, safely extracts
the archive into a path containing spaces, checks the payload and executable
architecture, and runs from an unrelated working directory without runtime
path overrides.

Linux x64 executes eSpeak voice discovery and WAV synthesis. Windows x64 and
ARM64 execute both eSpeak and WinRT voice discovery and WAV synthesis. macOS
ARM64 and x64 execute eSpeak and AVSpeechSynthesizer.

### `verify_piper_release` and `verify_piper_source_release`

Each Piper runner downloads its exact companion, matching generic archive, and
unified checksum file from the draft. It safely extracts both, verifies native
layout and checksums, and performs real Piper synthesis plus
exact missing/corrupt-model failure and an independent eSpeak fallback probe.
The source verifier downloads the exact large source asset and repeats
Git-tree, manifest, input-lock, model-exclusion, and offline Cargo checks from
a checkout of the release tag.

### `verify_flite_release` and `verify_flite_source_release`

Six native runners download their exact Flite assets from the draft, recheck
layout, architecture, payload hashes, relocation, ACSS reporting, 25 real SLT
syntheses, cancellation, and shutdown. The source verifier downloads the exact
source artifact and repeats its manifest, Git-tree, source-lock, and offline
preparation checks from the release tag.

### `verify_rutts_release` and `verify_rutts_source_release`

Six native runners download their exact RuTTS assets from the draft and
recheck layout, architecture, payload hashes, relocation, ACSS reporting,
male/female synthesis, cancellation, and shutdown. The source verifier
downloads the exact source artifact and repeats its manifest, Git-tree,
source-lock, RuLex-exclusion, and offline-preparation checks from the release
tag.

### `verify_tgspeechbox_release` and `verify_tgspeechbox_source_release`

The Windows x64 runner downloads the TGSpeechBox companion and matching generic
archive, repeats the helper checks, then verifies exact engine routing, the
154-voice inventory, and raw and canonical WAV synthesis. The source verifier
downloads the exact source artifact and repeats its Git-tree, manifest,
source-lock, offline-preparation, and offline-Cargo checks from the release tag.

### `verify_deb_release`

Downloads the exact `.deb` and unified checksum manifest from the draft release
and repeats installation tests on Ubuntu 24.04 and 26.04. Verification code is
checked out from the release tag; both jobs require the package and binary
versions and recorded source commit to match that tag. The package identifies
the already-gated Piper source archive, which also contains the complete core
server, Cargo dependencies, and eSpeak NG/Sonic sources. Manual draft recovery
uses the same Debian checks as ordinary tag-triggered releases.

### `publish_release`

Publishes the draft only after every generic, Debian, Flite, RuTTS, Piper, TGSpeechBox,
and source verification passes and the remote asset set is checked again
immediately before publication. Any failure leaves the release as a draft for
inspection.

The release does not package voice models, external Flite voices, RuLex,
proprietary DLLs, or proprietary dictionaries. Windows generic archives do
package the Eloquence and DECtalk bridge helpers, their GPL notice, and source.
Generic archives contain the RHVoice helper but not an RHVoice runtime or
voice data.

### Piper native validation

The manual `piper-native.yml` workflow builds and atomically stages the
optional companion on Ubuntu 24.04 x64, Windows 2025 x64, macOS 15 ARM64, and
macOS 15 Intel. Each job prepares the platform's checksum-locked native
inputs, builds on the matching architecture, applies native layout and binary
checks, rechecks the input cache without network access, creates the native
`.tar.gz` or `.zip`, verifies it after safe extraction into a relocated path,
downloads and verifies the locked CI-only model, and runs real synthesis
through a Piper-enabled server. A persistent helper-session test performs 25
syntheses with varied supported settings, validates protocol/audio framing,
cancels one long in-flight synthesis without accepting stale output, confirms
the helper remains responsive, records observable memory, and requests clean
shutdown. The job then uploads the verified companion candidate plus its
checksum for inspection.

This provisional workflow does not publish release assets or a voice model.
The model remains outside the staged directory, companion archive, and upload
patterns. Its lock records the model card's public-domain LibriVox and
trained-from-scratch declarations and approves the exact revision only for CI
acceptance; passing this engineering test does not approve the model for
redistribution. This workflow remains useful for validating Piper without a
release tag.

## Triggers

```text
push to main       format + generic/test + Flite/RuTTS companion gates
pull request main  format + generic/test + Flite/RuTTS companion gates
v* tag             generic/Flite/RuTTS/Piper/source + draft + verify + publish
manual main ref    format + generic/test + Flite/RuTTS companion gates
manual v* tag ref  all build/package/draft/verify/publish gates
manual Piper flow  native companion package and verification; never publishes
```

`workflow_dispatch` is a fallback for manually running the same workflow. Run
it against `main` for the ordinary CI gates or against a `v*` tag to exercise
the complete release path. If a draft was created but verification could not
finish, dispatch against `main` with `draft_version` set to the version without
its leading `v` (for example, `1.5.0`). The workflow skips the build matrix,
downloads that existing draft's generic, Flite, RuTTS, Piper, and source assets, reruns every
native verification, and publishes only if every verifier passes. Generic and
Piper checks use the verifier code from the dispatched ref, allowing a verifier
defect to be repaired without replacing immutable release assets; the source
check remains pinned to the release tag so its Git-tree comparison stays exact.
The final exact-asset gate also applies to this recovery path.

## Caching

Build and test jobs cache the Cargo registry and target directory using keys
that include the target/matrix name and `Cargo.lock` hash. Generic, test,
Flite, and RuTTS compiled-cache keys and restore prefixes also include the
runner image label, so Windows ARM64 cannot reuse pre-VS2026 native binaries.
Registry downloads remain reusable across that compiler transition. The
workflow does not cache a separate Cargo Git directory.

## Maintenance rules

- After publishing, `publish_release` writes the required Homebrew update and
  exact-version verification commands to its Actions summary. Follow the
  [release completion checklist](../DEPLOYMENT.md#release-completion-checklist)
  through successful native Mac checks, merge and verification of the merged
  formula before reporting the stable release complete. The workflow does not
  automatically change the tap.
- Keep the Rust action version synchronized with `rust-toolchain.toml`.
- Keep this summary and `.github/DEPLOYMENT.md` synchronized with the literal
  matrices and release archive loop in `build.yml`.
- Add a platform to documentation only after the workflow actually builds and,
  where claimed, tests it.
- Preserve `--locked` in build, test, and Clippy commands.
- Treat runner/toolchain changes and new release payloads as explicit release
  contract changes.
