# Flite Companion Guide

The Flite companion gives you one English voice, `cmu_us_slt`. It includes
Flite v2.2 and the voice data. To try SLT, install the companion from the
same Omnivox release as your executable. For additional voices, see
[managed voice installation](../guides/voice-management.md).

## Install a release companion

Flite is intentionally separate from the generic Omnivox archive. Download the
Flite companion whose platform and architecture match the generic archive,
verify both with the release `sha256sums.txt`, and extract its one top-level
`flite/` directory beside `omnivox` or `omnivox.exe`:

```text
installation-directory/
  omnivox                 # omnivox.exe on Windows
  flite/
    omnivox-flite-helper  # .exe on Windows
    README.md
    SOURCE-PROVENANCE.json
    SHA256SUMS
    third-party-licenses/
```

The main server discovers that layout automatically. An explicit helper path
can instead be set with `OMNIVOX_FLITE_HELPER`.

Run `omnivox --engine flite --voice cmu_us_slt --check`. With device
output, you should hear a tone and the test sentence. Look for `flite` and
`cmu_us_slt` in the synthesis result.

The companion target matrix is:

| Platform | Architecture | Rust target |
|---|---|---|
| GNU/Linux | x86-64 | `x86_64-unknown-linux-gnu` |
| GNU/Linux | ARM64 | `aarch64-unknown-linux-gnu` |
| macOS | Intel | `x86_64-apple-darwin` |
| macOS | Apple Silicon | `aarch64-apple-darwin` |
| Windows | x86-64 | `x86_64-pc-windows-msvc` |
| Windows | ARM64 | `aarch64-pc-windows-msvc` |

Release support requires real helper discovery, synthesis, PCM validation,
cancellation or helper retirement, and clean shutdown on the native runner;
compiling a target alone is not treated as runtime acceptance.

The published Windows companions use the MSVC targets above. The
`x86_64-pc-windows-gnu` target is also supported for Emacsvox's pinned MinGW
development and reproducible source-build runtime; companion provenance names
that distinct build `windows-x64-gnu`.

## Build locally

The build is pinned to upstream commit
`e9e2e37c329dbe98bfeb27a1828ef9a71fa84f88`. Omnivox verifies the release
archive and complete extracted source tree before compiling it. The native
build uses the target C compiler selected by Cargo, so GCC, Clang, and MSVC
follow the same source list without Autotools.

Install the general Omnivox prerequisites plus a C compiler for the target.
Python downloads the checksum-locked source on the first build; preparation
and Cargo builds can then run from the verified cache:

```sh
make prepare-flite
python3 tools/prepare_flite_inputs.py --check
make stage-flite
```

`make build` and `make dev` also stage the release or debug companion beside
the main executable. `make install` copies that `flite/` directory into
`OMNIVOX_INSTALL_BIN`, which defaults to `~/.cargo/bin`.

The source preparer accepts `--output DIRECTORY`. The build wrapper uses
`OMNIVOX_FLITE_INPUTS_DIR` for the same cache override. The native Cargo build
never accesses the network; an advanced direct build must point
`OMNIVOX_FLITE_SOURCE_DIR` at the already verified extracted v2.2 source.

## Use the built-in voice

Select Flite initially with `--engine flite` or `OMNIVOX_ENGINE=flite`. The
physical voice ID is `cmu_us_slt`. It is a compact US English fallback with an
ASCII input guarantee. Flite provides rate, average-pitch, and volume control
and native word-start markers derived from its synthesized token and segment
relations. Under helper protocol v5, the helper publishes the complete native
word-marker table before the first progressive PCM window. Requested
synchronization anchors can therefore resolve to word boundaries without
forcing whole-utterance buffering. One continuous sinc converter spans native
callback boundaries, and cancellation or output backpressure stops the native
synthesis callback. Older helper protocol peers retain whole-result buffered
delivery. Flite does not provide sentence, phoneme, or exact user-defined
markers. eSpeak NG remains the final Unicode-capable fallback.

For a quick native acceptance check:

```sh
target/release/omnivox --engine flite --list-voices
target/release/omnivox --engine flite \
  --dump-wav cmu_us_slt flite-test.wav "Flite is ready."
python3 tools/stress_helper.py \
  target/release/flite/omnivox-flite-helper \
  --engine-id flite --iterations 25 --cancel-probe \
  --require-acss rate --require-acss average_pitch --require-acss volume
```

On Windows, use the `.exe` helper path. Omnivox attaches its cancellation check
to Flite v2.2's native audio-stream callback, so `--cancel-probe` can stop an
active protocol-v5 synthesis without waiting for the complete waveform.

## Add local `.flitevox` voices

Set `OMNIVOX_FLITE_VOICES` to a platform path list of absolute `.flitevox`
files. Use `:` between paths on Linux and macOS and `;` on Windows:

```sh
export OMNIVOX_FLITE_VOICES="/opt/voices/one.flitevox:/opt/voices/two.flitevox"
```

```powershell
$env:OMNIVOX_FLITE_VOICES = 'C:\Voices\one.flitevox;D:\Voices\two.flitevox'
```

Omnivox does not scan directories or fetch these files. Paths must resolve to
regular files, and the files must contain Flite v2.2 Clustergen voices whose
language is `eng` or `usenglish`; those are the only external voice language
initializers compiled into this SLT-only companion. A loaded voice is reported
as `flitevox:INTERNAL_NAME`. A rejected path or duplicate internal name marks
the engine degraded while preserving the built-in SLT voice.

Treat `.flitevox` files as native engine input. A malformed file can terminate
the isolated helper, after which Omnivox can fall back and recreate it. Only
install files from a source you trust, and review each voice's licence before
redistribution. Optional voice files are never included in Omnivox releases.

## Managed helper development

The helper accepts `--voice-library GENERATION.json` using the accepted
[voice-library contract](../reference/voice-library.org). With no arguments it
retains built-in SLT and the existing `OMNIVOX_FLITE_VOICES` behavior. Managed
startup consumes only the generation's Flite fields and ignores that environment
path list. The main server resolves explicit overrides before helper startup
and passes the expected generation digest to managed helpers.

Managed loading registers SLT only when `builtin_slt` is true and loads exactly
the projected external files. It rechecks sizes and SHA-256 hashes immediately
before native loading and requires each file's native voice ID to match its
recorded physical ID. A failed or changed file
rejects the complete selection and releases earlier external loads. Labels
and optional language metadata come from the generation. Synthesis requires
the exact physical ID; a native-name alias cannot select an excluded voice.

False `builtin_slt` with an empty file list initializes no native voices and
has no default. Main-server library startup omits that helper entirely and
reports it as excluded by configuration. The development
[native validation command](../guides/native-voice-validation.md) checks external voices one at a
time with SLT omitted. The helper expects the parent to supply verified
immutable inputs. Rehashing a file cannot prevent concurrent writes.
The [voice management guide](../guides/voice-management.md) describes how
the local service records installation and the client activates a generation.

Run the native adapter and owned helper checks without playback:

```sh
cargo test --locked -p omnivox-flite-helper
python3 tools/build_flite.py
python3 tools/verify_flite_library.py target/debug/flite/omnivox-flite-helper
```

Adapter tests export the already bundled SLT data to a temporary `.flitevox`
file in a fresh owned process, then test external selection, native identity,
both synthesis paths, partial-load cleanup and legacy compatibility. They
also inspect the native SLT registration slot in a fresh process. No extra
voice is downloaded or distributed. The protocol check covers versions 1–5
with SLT enabled and disabled. Both checks pass on Linux x64 and on a Windows
x64 GNU build executed through WSL. This verifies helper behavior, not the
complete two-lane activation workflow, the MSVC release build or measured RAM
recovery. Repeat on the intended runtime before deployment.

The Windows GNU development checks use the installed cross toolchain:

```sh
python3 tools/build_flite.py --target x86_64-pc-windows-gnu
cargo test --locked -p omnivox-flite-helper --target x86_64-pc-windows-gnu
python3 tools/verify_flite_library.py target/x86_64-pc-windows-gnu/debug/flite/omnivox-flite-helper.exe
```

## Provenance, licensing, and removal

Each binary companion includes its payload checksums, exact target and source
hashes, the Omnivox commit, the Flite source lock, Omnivox licensing map, and
Flite's complete upstream `COPYING` text. The separate Flite source artifact
contains the pinned upstream archive and the exact Omnivox build integration
needed to reproduce the helper.

Flite uses a BSD-like licence with attribution and naming conditions. The
Omnivox wrapper remains MIT-licensed; neither licence overrides the terms of a
user-supplied voice file.

To remove Flite, unset `OMNIVOX_FLITE_HELPER` and
`OMNIVOX_FLITE_VOICES`, delete the adjacent `flite/` directory, and restart
Omnivox. The main server and its other engines continue to work without the
companion.
