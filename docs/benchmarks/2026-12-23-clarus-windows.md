# Clarus, Eloquence and OpenEVV on Windows from WSL

On 23 December 2026, Clarus started a replacement line about 12 ms sooner
than Eloquence and 11 ms sooner than OpenEVV on this machine. It led after
Stop in all six blocks. For rapid navigation I would try Clarus first.
Eloquence and Clarus were close for ordinary short prompts. Eloquence
finished processing the uninterrupted paragraph fastest in all six blocks.

## Interactive response

These times measure software events in a running Windows worker at rate
0.66 with null output. They exclude time at the audio device. Each pair
gives the median and 95th percentile in milliseconds over 60 trials.
Lower is faster.

| Action | Clarus | Eloquence | OpenEVV |
| --- | ---: | ---: | ---: |
| Start lowercase o | 31.4 / 40.9 | 32.2 / 42.5 | 36.0 / 47.3 |
| Start a sentence | 32.6 / 41.6 | 34.0 / 46.2 | 42.0 / 52.2 |
| Start a line of code | 34.6 / 45.6 | 34.6 / 45.6 | 45.4 / 56.9 |
| Start a paragraph | 34.4 / 45.2 | 38.0 / 49.5 | 51.4 / 64.4 |
| Stop to cancellation acknowledgement | 0.9 / 1.3 | 0.9 / 1.4 | 1.1 / 22.3 |
| Stop to start of the next line | 32.1 / 41.0 | 44.4 / 54.0 | 43.0 / 53.6 |
| Finish processing 72 words | 214.4 / 255.8 | 193.6 / 226.0 | 237.8 / 279.9 |

The median acknowledgement came within about a millisecond for all three.
The larger difference came when starting the replacement speech. For
Clarus, even the 95th percentile for that start fell below the other two
medians. The small differences between Clarus and Eloquence on the letter
and sentence are within the variation between blocks.

## Windows helper performance

Starting a fresh Clarus helper cost about 194 ms more than Eloquence before
the first audio arrived. Once running, Clarus sent the first chunk fastest.
These are direct helper measurements. Omnivox keeps helpers running, so
the first-use cost has a different impact from repeated navigation.

The first three rows give medians over six fresh processes per engine,
with operating system caches already in use. The remaining rows summarise
120 warm paragraphs per engine. CPU and memory use the median of six
block measurements.

| Measurement | Clarus | Eloquence | OpenEVV |
| --- | ---: | ---: | ---: |
| Launch to descriptor | 260 ms | 200 ms | 210 ms |
| First request to first chunk | 151 ms | 17 ms | 28 ms |
| Launch plus first request to first chunk | 412 ms | 218 ms | 238 ms |
| Warm request to first chunk | 1.3 ms | 3.7 ms | 7.6 ms |
| Warm request to complete paragraph | 105.1 ms | 83.2 ms | 102.4 ms |
| Generated audio duration | 13.76 s | 13.57 s | 13.49 s |
| Audio generated per second of elapsed time | 131 s | 163 s | 132 s |
| CPU time per paragraph | 89.5 ms | 84.4 ms | 102.7 ms |
| Private memory | 12.2 MiB | 24.1 MiB | 31.1 MiB |
| Working set | 32.2 MiB | 37.6 MiB | 41.8 MiB |

Eloquence had the highest throughput. Clarus and OpenEVV were close on
this measure. Clarus used about half the private memory of Eloquence.
The working set includes shared pages and varied from 16.1 to 32.2 MiB
for Clarus. Its private memory stayed between 12.2 and 12.4 MiB.

The helpers do different amounts of work per second of audio. Clarus
returns stereo at 44,100 Hz. The other two return mono at 11,025 Hz.
All use 16-bit samples, so Clarus sends eight times as many bytes per
second of speech. These measurements include the helpers' audio handling
and cannot isolate the cost of the underlying synthesis libraries.

## What was timed

The [WSL client](data/2026-12-23-clarus-windows/compare.py) kept one Windows
worker running with null audio at rate 0.66. It requested US English
`en-us:adult-male-1` with default clarity for Clarus and `v1` for Eloquence
and OpenEVV. It disabled fallback and checked the actual voice and completion
for every request. The inputs were lowercase `o`, an eight-word sentence, a
line of code and a 72-word paragraph. All three engines read identical text.

The client measured from writing each request to receiving
`utterance_started` as Omnivox began consuming audio. Paragraph completion
ends at the worker's completed event. For the interruption test the client
sent Stop immediately after observing the paragraph start, then requested
“Next line” on the same engine. It measured both intervals from Stop and
required the previous request to report cancellation. Keyboard input,
Emacs processing, device buffers, physical sound and intelligibility are
outside this test.

The [WSL measurements](data/2026-12-23-clarus-windows/windows.csv) include
six blocks. Engine order rotated through all six permutations. Each case
had one warm-up followed by ten measured trials per block. A second pass
ran the Windows helpers directly over WSL, checked the non-silent PCM,
verified frame counts and recorded first chunk and completion. These direct
times include sending all the audio over the WSL pipe. During ordinary
operation the audio stays in Windows.

The [Windows probe](data/2026-12-23-clarus-windows/NativeTiming.cs) read
the same paragraph through local Windows pipes. Each block used a fresh
helper, one warm-up and 20 timed paragraphs. The client drained the encoded
audio without playing it. Completion includes synthesis, encoding and local
pipe transfer. The real-time multiple divides each output duration by its
elapsed time. The [native measurements](data/2026-12-23-clarus-windows/native.csv)
also include cumulative helper CPU time after warm-up. Dividing by 20 at
the end of each block reduces the effect of coarse Windows CPU counters.
Memory is the final sample in each block. Both measures cover the helper
process alone. They exclude the worker and the measurement client.

Trial zero stays in both files for startup and first-use measurements.
The native launch interval ends when the helper reports its descriptor.
First use starts at the first paragraph request and ends at the first
audio chunk. The sum excludes the client's preparation between these steps.
Warm statistics exclude trial zero.
All measured trials count, including outliers. These figures describe one
machine, voice selection, rate and workload. Other applications were running.

## Repeat the comparison

Use the [Windows and WSL setup](2026-12-23-openevv-windows.md#repeat-the-comparison)
with a local Emacsvox development build including Clarus. Supply Eloquence 6.1
and the [corrected OpenEVV 0.7 DLL](2026-12-23-openevv-peaks.md) separately.
From the Omnivox checkout in WSL, set `dll` to the Linux path of the Windows
OpenEVV DLL. The commands assume a sibling Emacsvox checkout. Run the two
tests in sequence. The native probe needs Windows PowerShell with Add-Type.

```bash
pack=docs/benchmarks/data/2026-12-23-clarus-windows
out=$(mktemp -d)
launcher=../emacsvox/servers/omnivox
winruntime=$(cat ../emacsvox/servers/omnivox-bin/current/windows-runtime.path)
runtime=$(wslpath -u "$winruntime")
export OMNIVOX_PROGRAM="$runtime/omnivox.exe"
export OMNIVOX_OPENEVV_DLL="$(wslpath -w "$dll")"
export EMACSVOX_OMNIVOX_DIAGNOSTIC=1 OMNIVOX_AUDIO_OUTPUT=null
python3 -B -u "$pack/compare.py" "$launcher" \
  "$runtime/OmnivoxEloquenceHelper32.exe" "$OMNIVOX_OPENEVV_DLL" \
  --rate 0.66 --blocks 6 --trials 10 > "$out/windows.csv"
src=$(wslpath -w "$pack/NativeTiming.cs")
powershell.exe -NoProfile -NonInteractive -Command \
  "\$ErrorActionPreference='Stop'; Add-Type -TypeDefinition ([System.IO.File]::ReadAllText('$src')); [NativeTiming]::Run('$winruntime','$OMNIVOX_OPENEVV_DLL',6,20)" \
  > "$out/native.csv"
cp "$pack/summarize.py" "$out"
python3 -B "$out/summarize.py"
```

To check the retained results without any speech software, run
`python3 -B docs/benchmarks/data/2026-12-23-clarus-windows/summarize.py`.
The [summary script](data/2026-12-23-clarus-windows/summarize.py) checks
the full set of trial IDs and uses nearest-rank percentiles.

## Build details

The Windows x86-64 GNU development build `efd7ab7b25c6e61c` used Rust 1.97.1,
Emacsvox `aebd8638f3044281aac15f1e7870ce1df22fb208` and Omnivox
`08ed1af7b89b18571c656986bb8891076c505185` with pending Linux OpenEVV work.
The Omnivox diff digest was
`5263d4f06afa4f52c9d0a2598be5559bf5781663e58c4bac3e17839dd800c810`.
Emacsvox had an unrelated documentation edit with diff digest
`7b55ce0c8c4d3cd7f178cb7d57474bfde9b03a3a0fcd9adbde2d09e22a553ac0`.
The commits alone cannot recreate this local build. The x64 Clarus helper
used Clarus `cca7e8878479d2bbd3abaaedf2e59380eaabd10c` built with Zig 0.17.1.

| Component | SHA-256 |
| --- | --- |
| Windows server | `81590e11a469b0207678eb6705e24220ba0da380541305cd8fa29d8854ef2576` |
| Clarus helper | `57cc0d551fd78586e446f0f1ed639e486010dae8277c348ef06e22d28cae3ad1` |
| Shared x86 helper | `193c8dd6c5a8cfc9951ded8e49f9732744501a3789277be35270e038437dabe7` |
| OpenEVV DLL | `a3b868925b7cc131dd27d6908bca5b57157a2428c509d4054ead9d133bcef371` |

An earlier MinGW 12 build listed all voices but crashed at the first
render in `clarus_scratch_mark`. All reported timings use the corrected
build with GNU emulated thread-local storage. Its Clarus helper passed
500 separate syntheses and 500 cancellation probes, with 1,500 markers
checked, before the timed runs. To repeat that check, use the same runtime.

```bash
python3 -B tools/stress_helper.py "$runtime/clarus/omnivox-clarus-helper.exe" \
  --engine-id clarus --iterations 500 --require-streaming --cancel-every 1 \
  --health-every 25 --require-acss rate --require-acss volume \
  --require-acss average_pitch --require-acss pitch_range
```
