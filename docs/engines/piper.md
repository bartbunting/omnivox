# Piper Companion Guide

To use a Piper voice, you need the companion for your platform and a voice
model with its matching JSON configuration. Omnivox releases from v1.6.4
supply companions for Linux x64, Windows x64, Apple Silicon and Intel Macs.
[Install the companion](#install-a-companion-archive), then
[configure and test your model](#configure-and-test-a-model).

## Payload boundary

The main `omnivox` executable discovers Piper but does not link libpiper. The
separate companion contains libpiper, ONNX Runtime, and its matching generated
eSpeak data:

```text
installation directory/
├── omnivox or omnivox.exe
├── espeak-ng-data/             main eSpeak engine data
└── piper/
    ├── omnivox-piper-helper or omnivox-piper-helper.exe
    ├── libpiper and ONNX Runtime libraries for this platform
    └── espeak-ng-data/         private to the Piper helper
```

Keep the entire `piper/` directory together. Do not merge its eSpeak data with
the main executable's `espeak-ng-data/`. A voice model is a separate
user-supplied `.onnx` file with an adjacent `<model>.onnx.json` or
`<model>.json` configuration; it is not part of the companion.

## Build and verify

Install the platform build prerequisites from the repository
[README](../../README.md), then run:

```sh
make build-piper
PIPER_MODEL=/absolute/path/to/voice.onnx make verify-piper
```

`make build-piper` produces a Piper-enabled `target/release/omnivox` (or
`omnivox.exe`) and the isolated `target/release/piper/` directory.
`make verify-piper` rebuilds a clean companion candidate, safely extracts it
into a relocated path, checks its architecture and dynamic libraries, and—when
`PIPER_MODEL` is set—performs real synthesis.

To copy the current source build to the normal Cargo binary directory, stop
any running Omnivox process first and run:

```sh
make install-piper
```

Set `OMNIVOX_INSTALL_BIN=/absolute/destination` to choose another installation
directory. This command installs the main executable and copies the main
eSpeak payload, notices, project licensing files, and complete `piper/`
companion. It does not install a model.

## Install a companion archive

A published archive is named for its platform:

- `omnivox-VERSION-piper-linux-x64.tar.gz`;
- `omnivox-VERSION-piper-windows-x64.zip`;
- `omnivox-VERSION-piper-macos-arm64.tar.gz`; or
- `omnivox-VERSION-piper-macos-x64.tar.gz`.

Verify it against `sha256sums.txt` from the same GitHub release. Extract it into the
directory that already contains the matching Piper-enabled `omnivox`
executable. The archive has one top-level `piper/` directory, so extraction
creates the layout shown above. Do not combine a companion with a main
executable from another version or source commit; `SOURCE-PROVENANCE.json`
inside the companion records its exact Omnivox source.

The manual Piper workflow retains its builds as non-publishing engineering
artifacts. Beginning with v1.6.4, the tag workflow separately builds release
archives, downloads them back from a draft, and requires native real synthesis
before publication.

The platform-neutral `omnivox-VERSION-piper-source.tar.gz` archive contains
the committed Omnivox/libpiper source, locked Cargo sources, and the exact
source and binary inputs used across all four companions. Build it with
`make package-piper-source` and verify it with
`python3 tools/verify_piper_source.py`. It is intended to be published beside
the four native companions, not installed as a runtime payload.

## Configure and test a model

Review the model's `MODEL_CARD`, then keep its model and configuration
together. Configure server mode with an absolute path:

```sh
export OMNIVOX_PIPER_MODEL=/absolute/path/to/voice.onnx
omnivox --engine piper --list-voices
omnivox --engine piper --dump-wav "piper:VOICE_ID" piper-test.wav "Piper is configured."
```

In PowerShell:

```powershell
$env:OMNIVOX_PIPER_MODEL = "C:\absolute\path\to\voice.onnx"
omnivox.exe --engine piper --list-voices
omnivox.exe --engine piper --dump-wav "piper:VOICE_ID" piper-test.wav "Piper is configured."
```

Replace `piper:VOICE_ID` with the exact `piper:...` identifier reported by
`--list-voices`.

`--piper-model` can override the model for server and diagnostic actions,
including `--check` and `--dump-wav`. `OMNIVOX_PIPER_MODEL` remains the
persistent alternative. See
[configuration.md](../guides/configuration.md) for helper and eSpeak-data overrides.

If a configured helper, model, configuration, or native runtime is unavailable,
Piper reports its failure and eligible platform/eSpeak routes remain usable.
A helper without any discovered/configured launch definition is not registered. A
single-action `--engine piper` diagnostic fails if the exact Piper helper,
model, configuration, or runtime is unavailable, so a successful command is
evidence that Piper produced the result.

## Upgrade or remove

Stop Omnivox before replacing a companion, especially on Windows where loaded
DLLs cannot be replaced reliably. Upgrade the main executable and the complete
matching `piper/` directory together, then repeat voice discovery and WAV
synthesis before restarting Emacspeak or Emacsvox.

To disable Piper without deleting files, unset `OMNIVOX_PIPER_MODEL` and remove
any `--piper-model` option. To remove it, stop Omnivox and remove only the
installation's `piper/` directory. Preserve the main `espeak-ng-data/` and
`third-party-licenses/` directories; they belong to the generic Omnivox
payload. An unavailable Piper companion does not disable the platform-native
or eSpeak engines.

See [LICENSING.md](../LICENSING.md) for the source, native-library, and model
licensing boundaries. The engineering CI model is explicitly not included in
companion artifacts and does not constitute a general model endorsement.

## Native lifecycle verification

Omnivox applies a checked lifecycle overlay to the generated libpiper build
copy. It preserves the vendored source, catches C++ construction/inference
exceptions, cleans up partial construction and permits one resident model per
process. Companion provenance includes the overlay's source hashes. Native
crashes and calls that exceed their deadline still require helper retirement.

On Linux x64, explicitly run the native recovery test with the reviewed test
model and the freshly built runtime:

```sh
python3 tools/prepare_piper_test_model.py --check
LD_LIBRARY_PATH="$PWD/target/piper-native/1.7.0/x86_64-unknown-linux-gnu/i1/lib" \
  OMNIVOX_PIPER_TEST_MODEL="$PWD/target/piper-test-model/en_US-kristin-medium.onnx" \
  cargo test --locked -p omnivox-piper-sys --features native-tests --test lifecycle
```

The test exercises failed construction, repeated creation/destruction,
overlapping-load refusal, inference errors and successful recovery. It
produces PCM without playback. The opt-in `native-tests` feature keeps this
asset-dependent test out of ordinary workspace tests. Other platforms need
their native runtime on the corresponding test process's library search path;
Linux success does not establish Windows behavior.

## Managed helper development

The Piper helper accepts `--voice-library GENERATION.json` as an alternative
to `--model MODEL.onnx`. The generation uses the accepted
[voice-library contract](../reference/voice-library.org). The main server accepts
`--voice-library GENERATION.json` or `OMNIVOX_VOICE_LIBRARY`, verifies selected
assets, and pins the generation digest in managed helper startup. Explicit
Piper model settings retain precedence and their legacy loading behavior;
global physical-ID exclusions still apply. The
[voice management guide](../guides/voice-management.md) covers downloads,
validation and activation on supporting local installations.

The development [native validation command](../guides/native-voice-validation.md) checks each
model and its enabled speakers in a disposable process, without playback.

Managed discovery reads enabled voice metadata without loading a model. The
first synthesis loads its selected model; switching speakers reuses that model,
and switching models releases it before loading the next. A failed load excludes
all speakers of that model for this helper's lifetime and returns non-retryable
`voice_not_found`. Other models remain selectable. The adapter records changed
availability locally; the helper host's descriptor remains its startup snapshot.

This startup path expects a trusted parent to supply a verified immutable
generation. Before each managed native model load, the helper rechecks exact
file sizes and SHA-256 hashes, then validates configuration and native speaker
bounds. Installation provenance and disposable native validation remain
management work. Hash checks cannot make user-owned files immutable during concurrent
writes. Legacy `--model` startup keeps its filename-derived voice ID and
speaker zero.

The owned [speaker fixtures](../../test-fixtures/piper-speakers/README.md) exercise
native model and speaker selection without trained voice downloads or playback:

```sh
python3 tools/build_piper.py
python3 tools/verify_piper_library.py target/debug/piper/omnivox-piper-helper
LD_LIBRARY_PATH="$PWD/target/piper-native/1.7.0/x86_64-unknown-linux-gnu/i1/lib" \
  cargo test --locked -p omnivox-tts --no-default-features --features piper piper::
```

The protocol check exercises versions 1–5, including buffered and streaming
synthesis, model failure isolation and clean shutdown. Adapter tests also cover
disabled speakers, cancellation before loading, empty eligibility, changed asset
sizes, native speaker bounds and recovery through a fresh helper. Run the native
Windows build and these checks there before Windows acceptance; Linux results do
not establish Windows behavior or measured memory recovery.

## Release maintenance

The maintained libpiper source is vendored at an exact upstream revision under
`third-party/piper1-gpl`. Native build inputs are checksum-locked and prepared
before CMake runs; supported builds recheck the cache without network access.
Vendoring makes the source and build integration reviewable with each tag;
upstream updates require deliberate source, lock and licensing review.

`make package-piper-source` produces the deterministic corresponding-source and
build-input archive. It includes the exact repository tree, locked Cargo sources,
eSpeak NG, Sonic, ONNX Runtime build inputs and corresponding ONNX Runtime source.
Its verifier checks the exhaustive manifest, Git identity, locked inputs,
CI-model exclusion and offline dependency resolution. Keep this gate alongside
native relocation, real synthesis and exact downloaded-draft verification in
[the deployment workflow](../../.github/DEPLOYMENT.md).

If the upstream ONNX Runtime URL returns HTTP 404 or 410, the build tools
recover the requested archive from the published Omnivox `1.19.0-pre.2`
Piper source bundle. They verify the bundle's pinned SHA-256 and the archive's
original lockfile checksum before using it.

Linux x64, Windows x64 and both macOS architectures are the qualified companion
release targets. ARM64 Linux/Windows expansion requires its own native runtime
acceptance; a successful cross-compile is insufficient. Release binaries remain
unsigned and macOS binaries are not notarized.

A Piper companion is releasable only when all of the following are repeatable
from a clean checkout:

- every source and prebuilt native input has an immutable identity and verified
  digest, and a second build uses no undeclared network input;
- the staged archive relocates to a path containing spaces and starts without
  developer-tree library search paths;
- architecture and dynamic dependency inspection match the artifact label;
- helper hello, engine inventory, real synthesis, audio format, clean shutdown,
  crash replacement, timeout retirement, and missing/corrupt model behavior
  pass on the target platform;
- stop and keyed replacement prevent stale audio from reaching the mixer even
  when native synthesis is retired rather than cooperatively cancelled;
- cold start, first-utterance onset, long-utterance memory, and repeated restart
  measurements are recorded rather than described qualitatively;
- an unavailable Piper model leaves the platform-native/eSpeak registry and
  fallback route working; and
- the companion contains audited notices and source provenance but no voice
  model, and its exact deterministic source-and-build-input artifact passes
  verification; and
- the unified release checksum covers every generic, companion, and source
  archive, and the release notes explicitly identify Windows and macOS code as
  unsigned and not notarized.

The [retained Piper qualification report](../benchmarks/2026-09-27-retained-piper-release-results.md)
preserves the original packaging, source reproducibility and native results.
