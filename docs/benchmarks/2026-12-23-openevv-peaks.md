# A click in lowercase o with OpenEVV on Windows

Typing lowercase `o` produced a click with the first US English voice
in OpenEVV 0.7. Capital `O` sounded clean. The difference began inside
OpenEVV, before Omnivox received the first block of audio. A local change
to the OpenEVV sample buffer removed the abrupt excursion. The listener
confirmed that the click in lowercase `o` stopped after switching to the
corrected DLL on the affected Windows setup.

## What changed

Omnivox sends the same letter at two pitches for isolated letter review.
The test used voice `v1`, full volume, rate 0.66, and pitch 1.0 for the
lowercase letter and 1.5 for the capital. This matches the fresh Emacsvox
profile's rate of 60 and character scale of 1.1. Each letter produced 1,474
mono samples at 11,025 Hz.

| Letter | Original samples 14 to 16 | Corrected samples 14 to 16 |
| --- | --- | --- |
| Lowercase o | −25,363, +32,294, −32,351 | −25,363, −32,768, −32,351 |
| Capital O | +540, +1,949, +1,201 | +540, +1,949, +1,201 |

At sample 15, about 1.36 ms from the start, a diagnostic build on Linux
recorded −33,242 before the conversion. That is 474 below the signed
16-bit minimum. The original conversion reversed its sign. The native rate
bypasses OpenEVV's resampler, which already limits peaks. The local change
to [the ECI buffer callback](https://github.com/Mudb0y/openevv/blob/7ffd7549e985a46ac1dcb0264c95b9111cbde304/src/eci/synth/eci_synthback.c#L246-L256)
limits each 32-bit sample to the range −32,768 through +32,767 before
conversion in `stb_sendSamplesToUser`. The fix is in the separately
supplied library. The original release DLL still has this behaviour.

The largest adjacent step in the processed 44,100 Hz lowercase recording
fell from 0.584 to 0.097 on a scale where 1 is full amplitude. Leading
silence trimming differed by five frames, about 0.11 ms. The two processed
capital recordings were identical. Adding a full stop to the original
lowercase letter preserved the early discontinuity despite the longer tail.

## Matched Windows checks

The [per-request measurements](data/2026-12-23-openevv-peaks/measurements.csv)
start with the two letters above. The remaining 1,392 pairs cover eight
voices, all 26 letters and three short phrases at rates 0.66, 0.5 and 1.0
and pitches 1.0 and 1.5. The two helper processes received requests in the
same order. The sequence matters because the synthesiser carries state
between requests. No trials were excluded.

- Of 3,340,788 samples, 152 changed across 36 requests. The corrected
  samples were 126 negative and 26 positive limits. Every other sample
  matched. All 7,478 chunk boundaries and 3,364 markers agreed.
- The original contained 202 adjacent differences larger than 40,000
  sample units. The corrected run contained none. This is a diagnostic
  threshold for this comparison, not an audibility test.
- The unmodified local Windows build matched the released DLL in a
  separate 157-request control. An independent repeat of the full
  comparison matched the per-request counts and maximum steps.
- A fresh WSL Emacs session sent four alternating letters through the
  Windows worker. Both speech streams switched from Eloquence to OpenEVV
  and back. The corrected helper also completed 500 synthesis requests
  and 50 cancellation probes. All automated playback checks used null output.

## Repeat the comparison

Use the Windows 11 x64 and WSL 2 setup in the
[timing report](2026-12-23-openevv-windows.md#repeat-the-comparison) and the
[pinned server and OpenEVV helper identities](data/2026-12-23-openevv-windows/builds.json).
Both DLLs reported the same product version. The original x86 DLL had
SHA-256 `86223343eea61f55e048ce62a4af4c586195f4824cf5583401225ee57f3e3a33`.
The local DLL had SHA-256 `a3b868925b7cc131dd27d6908bca5b57157a2428c509d4054ead9d133bcef371`.

The local build used OpenEVV revision `7ffd7549e985a46ac1dcb0264c95b9111cbde304`
with the callback change above, i686 MinGW GCC 13-win32, the release
language order and the default compiled rules. From that source tree in WSL,
the build command was

```sh
langs=$(printf 'lang/%s ' enus engb dede eses esus frfr frca itit plpl jajp fifi ptbr)
SOURCE_DATE_EPOCH=1797984000 make -j7 LANGS="${langs% }" EVV_VERSION=0.7 build/eci32.dll
```

Keep the two libraries in separate directories as `eci.dll`, each with its
own `eci.ini`. From the Omnivox checkout, set `helper` to the WSL path to
`OmnivoxEloquenceHelper32.exe` and both DLL variables to absolute Windows
paths. Run the [comparison](data/2026-12-23-openevv-peaks/compare.py) with
Python 3.10 or newer.

```sh
pack=docs/benchmarks/data/2026-12-23-openevv-peaks
python3 -B "$pack/compare.py" "$helper" "$original" "$fixed" > peaks.csv
diff -u "$pack/measurements.csv" peaks.csv
```

The check requires the original defect, unchanged capital control,
identical markers and chunk boundaries, and changes confined to peaks of
the opposite sign. The comparison contains synthetic text and numeric
measurements. Binaries, session logs and listening files stay local.
