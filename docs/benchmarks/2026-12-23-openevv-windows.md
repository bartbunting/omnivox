# OpenEVV and Eloquence on Windows from WSL

On 23 December 2026, Eloquence 6.1 started short requests sooner on this
machine. After an interruption, OpenEVV 0.7 started the next line sooner at
rate 0.5. Eloquence led at rates 0.8 and 1.0. At the usual rate of 0.5 both
read the same passage at about 187 words per minute. These measurements
used the optional OpenEVV bridge, which has since been retired.

All timings are software observations. The Windows worker used null audio.
A first source event tells us when Omnivox started consuming speech.
The tests cannot establish what reached the speakers, how quickly sound
stopped or how intelligible a voice was.

## Interactive response

Each pair below gives the median and observed 95th percentile in milliseconds,
with 100 trials per engine in each row. The difference compares medians.
A negative difference means OpenEVV took less time.

The pinned setup used the existing development server and its original
Eloquence helper. It loaded the new helper separately for OpenEVV.
The matched setup used a fresh development server with byte-identical
copies of the new helper for both engines. Compare engines within a setup.
Both the build and test time changed between setups.

### Existing Windows installation

| Rate | Time to first source | Eloquence | OpenEVV | Difference |
| ---: | --- | ---: | ---: | ---: |
| 0.5 | Letter | 29.8 / 40.1 | 32.9 / 42.8 | +3.1 ms (+10%) |
| 0.5 | Line | 33.1 / 41.7 | 40.8 / 50.3 | +7.7 ms (+23%) |
| 0.5 | Code | 34.4 / 47.6 | 43.9 / 56.5 | +9.5 ms (+28%) |
| 0.5 | New line after Stop | 55.3 / 68.9 | 40.8 / 53.7 | -14.5 ms (-26%) |
| 0.8 | Letter | 35.2 / 41.7 | 38.2 / 46.7 | +3.0 ms (+9%) |
| 0.8 | Line | 36.3 / 45.3 | 42.1 / 53.8 | +5.8 ms (+16%) |
| 0.8 | Code | 37.8 / 46.4 | 48.2 / 58.6 | +10.5 ms (+28%) |
| 0.8 | New line after Stop | 39.6 / 47.0 | 44.9 / 57.6 | +5.3 ms (+13%) |
| 1.0 | Letter | 32.0 / 44.5 | 34.9 / 45.7 | +2.9 ms (+9%) |
| 1.0 | Line | 34.1 / 43.5 | 41.0 / 51.0 | +6.9 ms (+20%) |
| 1.0 | Code | 36.7 / 45.9 | 45.5 / 55.4 | +8.8 ms (+24%) |
| 1.0 | New line after Stop | 34.7 / 42.4 | 42.8 / 58.5 | +8.2 ms (+24%) |

### New build with the same helper for both engines

| Rate | Time to first source | Eloquence | OpenEVV | Difference |
| ---: | --- | ---: | ---: | ---: |
| 0.5 | Letter | 33.7 / 42.4 | 37.6 / 45.8 | +3.9 ms (+12%) |
| 0.5 | Line | 36.7 / 44.8 | 43.6 / 53.8 | +6.9 ms (+19%) |
| 0.5 | Code | 37.8 / 46.3 | 46.8 / 58.8 | +9.0 ms (+24%) |
| 0.5 | New line after Stop | 56.4 / 66.4 | 42.3 / 50.8 | -14.1 ms (-25%) |
| 0.8 | Letter | 32.8 / 41.6 | 36.2 / 45.8 | +3.4 ms (+10%) |
| 0.8 | Line | 34.6 / 44.2 | 40.4 / 53.8 | +5.8 ms (+17%) |
| 0.8 | Code | 36.6 / 46.1 | 44.6 / 55.7 | +8.0 ms (+22%) |
| 0.8 | New line after Stop | 39.4 / 46.2 | 43.4 / 61.2 | +4.0 ms (+10%) |
| 1.0 | Letter | 33.2 / 43.1 | 35.9 / 46.3 | +2.7 ms (+8%) |
| 1.0 | Line | 36.5 / 45.7 | 41.7 / 54.9 | +5.2 ms (+14%) |
| 1.0 | Code | 35.9 / 45.4 | 45.5 / 58.6 | +9.6 ms (+27%) |
| 1.0 | New line after Stop | 33.7 / 43.2 | 43.0 / 55.8 | +9.3 ms (+28%) |

Eloquence started the short line sooner in at least nine of ten blocks at
every rate on both setups. After Stop, OpenEVV led in all ten blocks at
0.5. Eloquence led in at least nine blocks at 0.8 and 1.0. This result
depends on the rate, the text and the point of interruption.

The interruption test sent a 72-word paragraph. As soon as the client
observed the first source event, it sent Stop and immediately submitted
“Next line” on the same engine. The replacement numbers start at Stop.
The previous request had to report cancellation and its replacement had
to complete on the requested voice.

Across the six runs the old request's median time to cancellation was
0.8 to 0.9 ms for Eloquence and 1.0 to 1.1 ms for OpenEVV. The 95th
percentile reached 10.1 ms for Eloquence and 19.0 ms for OpenEVV.
A quick cancellation response did not always predict which replacement
would start first.

## Cost of registering OpenEVV

A separate [startup test](data/2026-12-23-openevv-windows/startup.csv)
launched the pinned worker through WSL, requested capabilities and inventory,
then spoke the same line with Eloquence. The only configuration difference
was the OpenEVV manifest. Each pair used two fresh processes and alternated
the order. Pair zero warmed the caches and is excluded.

In 17 of 20 measured pairs, the first Eloquence source event arrived later
with OpenEVV registered. Median launch to first source was 789 ms without
the registration and 886 ms with it. The median of the individual paired
differences was 117 ms. The worker stays running when switching voices.
This test excludes Emacs startup and voice library preparation.

## Speech speed

The rate audit measured the duration of the same 22-word passage after
the audio pipeline. Three runs returned identical durations for each
engine and setting. The figures are words per minute. The extreme settings
measure the length of the output and say little about comprehension.

| Rate | Eloquence | OpenEVV |
| ---: | ---: | ---: |
| 0.3 | 120.2 | 121.2 |
| 0.5 | 186.5 | 188.2 |
| 0.8 | 369.0 | 378.0 |
| 1.0 | 565.6 | 568.3 |
| 1.5 | 1,424.0 | 1,516.5 |
| 2.0 | 2,241.9 | 2,232.4 |

OpenEVV provisionally used the same mapping as Eloquence. Native speed
is 20 plus 110 times the requested rate, rounded to the nearest integer. The
[reference voice](../reference/rate-calibration.md) is US English `v1`.
These results cover that voice and passage only. The first attempt to write
WAVs through the WSL share timed out at 120 seconds on the first file.
The complete [audit](data/2026-12-23-openevv-windows/rates.json) used a
Windows-local temporary directory. File writing is outside the latency tests.

### Pauses between short prompts

OpenEVV's [default pause mode](https://github.com/Mudb0y/openevv/blob/v0.7/docs/api.md)
shortens the pause at an unpunctuated ending. In the pinned server, at
rate 0.5, [“Next line”](data/2026-12-23-openevv-windows/plain.json)
lasted 795 ms with Eloquence and 558 ms with OpenEVV before the audio
pipeline. Omnivox trimmed silence and the resulting durations were 551 ms
and 557 ms. With a [final full stop](data/2026-12-23-openevv-windows/fullstop.json),
the output durations were 551 ms and 577 ms. The difference in raw duration
alone would overstate the difference in reading speed.

## Helper performance

Both direct tests used helper protocol 5, one channel of signed 16-bit PCM
at 11,025 Hz and no requested anchors. First audio measures the first nonempty
PCM chunk. Completion includes transmission through WSL. Each utterance had
to contain nonzero samples and the reported frame count had to match the
bytes received. The same median and 95th percentile convention applies.

| Rate | Helper measurement | Eloquence | OpenEVV | Difference |
| ---: | --- | ---: | ---: | ---: |
| 0.5 | Line, first audio | 2.8 / 4.3 | 6.6 / 11.1 | +3.7 ms (+132%) |
| 0.5 | Line, complete | 14.8 / 24.9 | 17.3 / 30.4 | +2.4 ms (+16%) |
| 0.5 | Paragraph, first audio | 3.8 / 5.6 | 8.7 / 14.6 | +4.9 ms (+130%) |
| 0.5 | Paragraph, complete | 117.2 / 192.4 | 124.1 / 215.0 | +6.9 ms (+6%) |
| 0.8 | Line, first audio | 2.5 / 3.6 | 6.1 / 8.8 | +3.5 ms (+139%) |
| 0.8 | Line, complete | 9.6 / 12.2 | 13.6 / 19.1 | +4.0 ms (+42%) |
| 0.8 | Paragraph, first audio | 3.3 / 4.3 | 8.0 / 11.1 | +4.7 ms (+140%) |
| 0.8 | Paragraph, complete | 70.1 / 80.4 | 92.4 / 135.6 | +22.3 ms (+32%) |
| 1.0 | Line, first audio | 2.7 / 3.5 | 5.9 / 8.1 | +3.2 ms (+119%) |
| 1.0 | Line, complete | 8.2 / 11.5 | 12.7 / 16.3 | +4.5 ms (+55%) |
| 1.0 | Paragraph, first audio | 3.6 / 5.0 | 8.5 / 10.9 | +4.9 ms (+136%) |
| 1.0 | Paragraph, complete | 58.4 / 78.8 | 89.6 / 106.5 | +31.2 ms (+53%) |

At 0.5 the paragraph produced about 19.5 seconds of audio on each engine.
Both generated it in under 125 ms at the median. The throughput difference
increased at 1.0, where Eloquence took 58 ms and OpenEVV took 90 ms for
about 6.4 seconds of audio.

The separate helper launch measurement covers process creation from WSL
through the descriptor response. Pooling the three rates gives 30 launches
per engine because rate is set only after startup. The median was 258 ms
for Eloquence and 239 ms for OpenEVV. The observed 95th percentiles
were 333 and 344 ms. These samples include interop and process startup.

## Reliability and resource use

Each helper completed 500 mixed requests, 50 additional cancellation probes
and regular health pings. Each produced 7,333 markers. The harness checked
chunk order, frame totals, marker positions and requested anchors. It
varied voice controls and used the same synthetic inputs for both engines.

| Windows process measurement | Eloquence | OpenEVV |
| --- | ---: | ---: |
| Private memory after 100 requests | 24.2 MiB | 31.3 MiB |
| Private memory after 500 requests | 24.5 MiB | 31.5 MiB |
| Working set after 500 requests | 38.9 MiB | 43.8 MiB |
| CPU time from ready to last sample | 13.5 s | 17.0 s |

These are single short runs. Windows CIM sampled the process every 100
requests. Memory grew by under 0.3 MiB on each side from request 100 to 500.
The [samples](data/2026-12-23-openevv-windows/stress.json) retain handle
and thread counts as well. The process IDs and redundant summaries were
removed. The runs include cancellation work and resource sampling, so use
the separate helper timings for throughput.

In a fresh WSL Emacs 31.0.90 with compiled Emacsvox, the pinned server
returned the exact physical identity for all eight pairs in the preview
sequence. Applying Eloquence, OpenEVV and then Eloquence again changed
both main and notification speech to the requested engine and `v1`.
The default diagnostic voice was unchanged after registration. A separate
test pointed the OpenEVV registration at the original Eloquence DLL.
The helper rejected that registration and Eloquence still worked.

## Repeat the comparison

The test machine ran Windows 11 Enterprise, build 26200, on a Core Ultra 9
185H with 22 logical processors, 63.5 GiB usable memory and the Balanced
power plan. The WSL 2 client used Python 3.14.4. Other applications were
running. The timed passes followed compilation and disk cleanup.

[Build and runtime identifiers](data/2026-12-23-openevv-windows/builds.json)
include the executable, helper, US English data and runtime SHA-256 hashes.
Both servers were local x86-64 Windows GNU builds of Omnivox 1.19.2 using
Rust 1.97.1. The newer tree also had pending routing changes. The commit IDs
alone cannot recreate the local binaries. The x86 Windows releases of
Eloquence 6.1 and [OpenEVV 0.7](https://github.com/Mudb0y/openevv/releases/tag/v0.7)
were supplied independently. No speech runtimes or recordings are included.

Use the historical Windows helper and setup instructions from Omnivox
revision `36d74013` with the separately supplied OpenEVV 0.7 x86 DLL.
In WSL, run the following from the Omnivox tree using Bash. Set `runtime`
to the Windows-local directory of the matching build, `pinned` to the
original Windows executable and `dll` to the native Windows OpenEVV DLL
path. The new helper must match the OpenEVV registration. For the audit set
`win_temp` to a writable directory on the Windows filesystem as seen by WSL.

```bash
pack=docs/benchmarks/data/2026-12-23-openevv-windows
launcher=../emacsvox/servers/omnivox
helper="$runtime/OmnivoxEloquenceHelper32.exe"
out=$(mktemp -d)
export EMACSVOX_OMNIVOX_DIAGNOSTIC=1 OMNIVOX_AUDIO_OUTPUT=null
run_pinned() {
  OMNIVOX_PROGRAM="$pinned" python3 -B -u "$pack/compare.py" "$launcher" \
    --rate "$1" > "$out/pinned-$1.csv"
}
run_matched() {
  OMNIVOX_PROGRAM="$runtime/omnivox.exe" python3 -B -u "$pack/compare.py" \
    "$launcher" "$helper" "$dll" --rate "$1" > "$out/matched-$1.csv"
}
run_pinned 0.5
run_matched 0.5
run_matched 1.0
run_pinned 1.0
run_pinned 0.8
run_matched 0.8
python3 -B "$pack/summarize.py" "$out"/*.csv
```

Each of these six CSV files covers one Windows worker with both engines. The
[comparison harness](data/2026-12-23-openevv-windows/compare.py)
registers two exact logical voices and checks the physical identity in
each source event. The worker tests use the literal letter A, an eight-word
line, a line of code and the interruption described above. These are
timeline requests, independent of keyboard handling and Emacs Lisp.
A mismatch or unexpected terminal status stops the run.

The WSL client uses `perf_counter_ns` just before writing each request
and when its reader thread receives a complete response line. Each block
has one warm-up for each case and engine, followed by ten measured pairs.
The worker stays open across ten blocks. The first engine alternates by
trial and block. Direct measurements launch one fresh helper per engine
per block and reverse launch order on alternate blocks.

All trial zero rows are retained. Only startup uses them in the summaries.
The other rows include every timed observation, including slow outliers.
The [summary script](data/2026-12-23-openevv-windows/summarize.py)
checks completeness and uses nearest-rank p95. These are exploratory
measurements on one system, with no release threshold or tail guarantee.

Use the matched build for the additional checks. The stress probe uses
one process per engine. The duration audit starts a fresh worker for each
sample. In the measured sequence the stress and duration checks ran
before the timed passes.

```bash
for engine in eloquence openevv; do
  args=()
  if [[ $engine == openevv ]]; then
    args=(--helper-arg=--openevv --helper-arg "$dll")
  fi
  python3 -B tools/stress_helper.py "$helper" --engine-id "$engine" \
    "${args[@]}" --voice-id v1 --iterations 500 --cancel-every 10 \
    --resource-sample-every 100 --require-streaming \
    --require-acss rate --require-acss average_pitch --require-acss pitch_range \
    --require-acss stress --require-acss richness --require-acss volume \
    --json-output "$out/$engine.json"
done
TMPDIR="$win_temp" OMNIVOX_PROGRAM="$runtime/omnivox.exe" \
  python3 -B tools/audit_speech_rates.py "$launcher" \
    --target eloquence=v1 --target openevv=v1 \
    --rates 0.3,0.5,0.8,1.0,1.5,2.0 --repetitions 3 --windows-output-paths \
    --json-output "$out/rates.json"
```

For the [registration check](data/2026-12-23-openevv-windows/startup.py),
create two empty directories on Windows. In one, put only the working
OpenEVV manifest in `helpers.d`. Supply their absolute native Windows
paths as `empty` and `registered`. Run this after the timed passes.

```bash
OMNIVOX_PROGRAM="$pinned" python3 -B -u "$pack/startup.py" \
  "$launcher" "$empty" "$registered" > "$out/startup.csv"
for sample in plain fullstop; do
  text="Next line"
  if [[ $sample == fullstop ]]; then text="Next line."; fi
  TMPDIR="$win_temp" OMNIVOX_PROGRAM="$pinned" \
    python3 -B tools/audit_speech_rates.py "$launcher" \
      --target eloquence=v1 --target openevv=v1 --text "$text" \
      --rates 0.5,0.8,1.0 --repetitions 2 --windows-output-paths \
      --json-output "$out/$sample.json"
done
```

To check the [retained files](data/2026-12-23-openevv-windows/SHA256SUMS)
and recalculate from the original measurements, run the following.

```bash
(cd "$pack" && sha256sum --check SHA256SUMS)
python3 -B "$pack/summarize.py" "$pack"/*.csv
```
