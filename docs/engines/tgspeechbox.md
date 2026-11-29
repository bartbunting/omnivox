# TGSpeechBox

TGSpeechBox is a bundled formant-synthesis engine with a compact,
DECtalk-like sound and direct rate, pitch, inflection, volume, and profile
controls. To hear Adam speaking US English, run
`omnivox --engine tgspeechbox --voice en-us/adam --check`. With device
output, you should hear the test tone followed by speech. The synthesis
result identifies the engine and voice.

The standard build, generic release archives and Debian package include the
helper, profiles and language data. Separate companion archives remain
available for Linux, macOS and Windows on x64 and ARM64. Keep the complete
`tgspeechbox/` directory beside the Omnivox executable when installing an
archive. Bundling does not change the preferred speech engine.
The [distribution decision](../adr/0012-tgspeechbox-default-distribution.md)
records the package scope and verification requirements.

The release workflow requires native synthesis, voice-control, cancellation
and relocation checks on each platform. The
[1.18.0 publication report](../benchmarks/README.md#omnivox-1180-release-evidence)
records passing native release gates, including the supported companion targets,
and additional published-archive checks on Windows x64. These checks do not
establish audible acceptance on every platform. Bundling began in 1.17.0;
published releases through v1.16.1 contain only the separate Windows x64 companion.

## What is exposed

The accepted Windows build reports 154 physical voices: seven profiles across
22 language packs shared by TGSpeechBox and eSpeak NG.

- Profiles: Adam, Benjamin, Caleb, David, Robert, Beth, and Bobby.
- Languages: `bg`, `cs`, `da`, `de`, `en`, `en-us`, `es`, `fi`, `fr`, `hr`,
  `hu`, `it`, `nl`, `pl`, `pt`, `pt-br`, `ro`, `ru`, `sk`, `sv`, `tr`, and
  `uk`.
- Voice IDs combine both parts, for example `en-us/adam`, `de/robert`, or
  `ru/caleb`.

Adam, Benjamin, Caleb, David, and Robert are built-in parameter profiles. Beth
and Bobby are data-defined profiles loaded by the pinned frontend after
language selection. Omnivox advertises only profiles the frontend enumerates
and accepts.

The helper accepts Omnivox's portable rate, average-pitch, pitch-range, and
volume dimensions. Its Adam `en-us` calibration follows the Eloquence `v1`
reference curve through host rate `1.0`, then reaches TGSpeechBox's native
ceiling:

| Omnivox rate | TGSpeechBox speed |
|---|---:|
| `0.0` | `0.312017x` |
| `0.5` | `0.963270x` |
| `0.8` | `2.137347x` |
| `1.0` | `3.275296x` |
| `1.2`–`2.0` | `4x` (native ceiling) |

Average pitch maps to a 110 Hz native baseline, pitch range maps to native
inflection, and volume maps to output gain.

### Native voice controls

Helper 6 exposes five additional controls through the existing typed native
parameter catalogue. In Emacsvox, select a TGSpeechBox physical choice in the
voice editor and open its engine-specific settings.

| Control ID | Meaning | Range and default |
| --- | --- | --- |
| `breathiness` | Additional breath noise | 0–1; default 0 |
| `creakiness` | Additional creaky texture | 0–1; default 0 |
| `brightness` | Offset to the profile's high-shelf gain | −12 to +12 dB; default 0 |
| `jitter` | Additional irregular pitch-period variation | 0–1; default 0 |
| `shimmer` | Additional irregular amplitude variation | 0–1; default 0 |

The schema is `tgspeechbox.voice-quality.v1`. The four texture amounts compose
with each frontend frame as `base + (1 - base) * amount`; zero leaves the frame
unchanged. This retains phoneme-specific variation and the selected profile.
Brightness adds to the freshly selected profile's high-shelf gain. Defaults,
omitted settings, and ordinary speech restore zero adjustments for every
utterance, including after cancellation or a voice change. These controls have
no mappings from common stress or richness; rate, pitch, inflection and volume
continue through their existing paths.

Catalogues require no synthesis or profile loading. Draft explanations are
planned values. Applied explanations report adjustments accepted by the adapter,
not DSP readback or measured acoustic values, and retain the last 32 native plans.
Older helper 1–5 clients retain common controls and their original wire shapes.

Run the native control check against a complete staged companion:

```sh
python3 tools/test_tgspeechbox_parameters.py \
  target/debug/tgspeechbox/omnivox-tgspeechbox-helper \
  --output /tmp/tgspeechbox-parameters.json
```

It covers 44.1 and 22.05 kHz synthesis, control changes, reset, rejected settings,
stale identities, exact requested anchors and legacy helper-5 speech. Generated
PCM and adapter receipts do not establish listening acceptance.

The selected upstream revision exposes an index-aware DSP pull. For an
anchored request, Omnivox divides the original UTF-8 text only at the explicitly
requested offsets, gives the following frontend segment an opaque native index,
and reports that index as an exact requested anchor at the corresponding PCM
boundary. Anchors at the beginning or end resolve to frame zero or the final
frame. Internal non-punctuated segments use continuation intonation rather than
an artificial sentence ending. Omnivox does not claim general word, sentence,
phoneme, or native-index markers: the TGSpeechBox frontend does not map those
generated frames back to truthful source-text ranges.

## Build and verify

Omnivox uses upstream `v-310` commit
`25b0e1ae65fb87705f0870c724dc8c91f3abbeba`, the branch head captured on
9 October 2026. The separate helper contains its C++ frontend and digital
signal processing code.

`make build` and `make dev` include the native helper. On a clean source tree,
`make verify-tgspeechbox` builds, packages and checks the native companion.
Unix packages use `.tar.gz`; Windows packages use `.zip`. Native CI covers
Linux, macOS and Windows on x64 and ARM64. Release checks also exercise the
helper already inside each generic archive without replacing its files.

### Windows x64 from WSL

The first build downloads and verifies the locked TGSpeechBox archive. Later
builds reuse the verified cache and can check it without downloading again.

```sh
make prepare-tgspeechbox
python3 tools/prepare_tgspeechbox_inputs.py --check
make build-tgspeechbox-windows
python3 tools/package_tgspeechbox.py --target x86_64-pc-windows-gnu
python3 tools/verify_tgspeechbox_release.py --target x86_64-pc-windows-gnu
make verify-tgspeechbox-source
```

The complete companion is staged at:

```text
target/x86_64-pc-windows-gnu/release/tgspeechbox/
```

It contains `omnivox-tgspeechbox-helper.exe`, TGSpeechBox packs, generated
`espeak-ng-data`, helper-generated rate-specific voice inventories plus the
default-compatible `VOICE-INVENTORY.json`, licence notices, exact source
provenance, and `SHA256SUMS`. The MinGW C++ runtime is linked statically, so the
helper does not require a separately staged `libstdc++-6.dll`.

The explicit GNU-target commands create and exercise
`omnivox-VERSION-tgspeechbox-windows-x64.zip`. Native Windows CI builds with
MSVC for x64 and ARM64, with `ESPEAK_STATIC_CRT=1` and
`RUSTFLAGS="-C target-feature=+crt-static"` to include its C/C++ runtime.
`make verify-tgspeechbox-source` creates and verifies the platform-neutral
`omnivox-VERSION-tgspeechbox-source.tar.gz`, including the exact Omnivox tree,
vendored Cargo/eSpeak NG source, locked TGSpeechBox archive, and exhaustive
manifest.

To test discovery through a Windows Omnivox executable built from the active
checkout:

```sh
cargo build --locked --release --package omnivox-cli \
  --target x86_64-pc-windows-gnu

target/x86_64-pc-windows-gnu/release/omnivox.exe \
  --list-voices --engine tgspeechbox

target/x86_64-pc-windows-gnu/release/omnivox.exe \
  --check --engine tgspeechbox --voice en-us/adam
```

The interactive check prints the exact engine and voice used, synthesizes and
plays speech, and tests the Windows audio path. It must report
`engine tgspeechbox, voice en-us/adam`; process exit alone is not the complete
acceptance criterion.

For a noninteractive helper-protocol test from WSL:

```sh
python3 tools/stress_helper.py \
  target/x86_64-pc-windows-gnu/release/tgspeechbox/omnivox-tgspeechbox-helper.exe \
  --engine-id tgspeechbox --iterations 25 --cancel-probe --health-every 5 \
  --require-acss rate --require-acss average_pitch \
  --require-acss pitch_range --require-acss volume --require-streaming
```

## Runtime layout and configuration

Place the complete `tgspeechbox/` directory beside `omnivox.exe`. Omnivox
discovers `tgspeechbox/omnivox-tgspeechbox-helper.exe` automatically. An
explicit absolute helper path can override discovery:

```text
OMNIVOX_TGSPEECHBOX_HELPER
```

The helper normally reads `packs/` and `espeak-ng-data/` beside itself.
`OMNIVOX_TGSPEECHBOX_DATA` may name an absolute directory containing
`packs/phonemes.yaml`; `ESPEAK_NG_DATA` may name an absolute parent directory
containing `espeak-ng-data/phontab`. Keep the staged companion intact when
relocating it.

In server mode, `--engine tgspeechbox` or `OMNIVOX_ENGINE=tgspeechbox` makes it
the initial preference while retaining other available engines as fallbacks.
An exact diagnostic selection fails if the helper is missing or incomplete.

Server mode selects the inventory matching the configured native sample rate,
validates it, and uses it to register all 154 voices without blocking startup
on native initialization. After validating the cache, Omnivox opens and retains
the TGSpeechBox helper connection on a background thread while other engines
continue initializing. If speech arrives before pre-warming finishes, that
request waits for the same connection instead of starting a second helper. A
missing, oversized, malformed, or mismatched cache causes eager live
initialization instead. The persistent helper also retains the last
successfully configured frontend language, profile, and eSpeak voice, avoiding
the pack reload and duplicate voice selection when successive utterances use
the same physical voice.

At the default 44.1 kHz native rate, helper protocol v5 forwards each bounded
DSP pull while synthesis is still active. This removes whole-utterance capture
from the time-to-first-audio path without changing sample rate or adding a
resampling boundary. Omnivox relays ordinary speech and exact requested anchors
through bounded isolation and a single tracked playback source while applying
the same silence trimming, effects, volume, and channel routing across windows.
Capitalization tones and timed presentation actions therefore remain
progressive. Older Omnivox clients negotiate the buffered path.

TGSpeechBox normally runs its native DSP at 44.1 kHz. For controlled A/B tests,
`OMNIVOX_TGSPEECHBOX_SAMPLE_RATE=22050` selects its supported 22.05 kHz path;
canonical Omnivox output remains stereo 44.1 kHz. The setting changes the live
engine descriptor. The staged companion carries matching 44.1 and 22.05 kHz
inventories, so switching needs only the environment change and a server
restart; rebuilding is unnecessary. The 22.05 kHz mode remains buffered so the existing whole-utterance sinc conversion is not replaced
by lower-quality independent resampling at every native pull boundary.

## Licensing and removal

TGSpeechBox is MIT-licensed. The helper statically incorporates GPLv3 eSpeak
NG for Unicode-to-IPA conversion, so the combined helper is distributed under
GPLv3 and its complete notices must remain with it. The separately published
corresponding-source artifact contains the complete inputs needed for the
combined helper. See [LICENSING.md](../LICENSING.md) and
[ADR 0001](../adr/0001-engine-isolation-and-distribution.md) together with its
[rate calibration](../adr/0002-speech-rate-calibration.md) and
[requested-anchor contract](../adr/0003-progressive-audio-and-markers.md).

Remove the `tgspeechbox/` directory and unset
`OMNIVOX_TGSPEECHBOX_HELPER` to remove the engine. Omnivox continues with its
remaining engines.
