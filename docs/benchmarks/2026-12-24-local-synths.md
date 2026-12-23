# Keynote Gold, Klatter and Glottis on Windows and Linux

For Windows navigation, try **Keynote Gold** first. On 24 December 2026
it started the next line a median 29.3 ms after Stop, about 19 ms sooner
than Eloquence. Klatter and Clarus both took about 31 ms. Their small
difference from Keynote is easy to lose in ordinary variation. Glottis
took 35 ms. On Linux under WSL2, Klatter won the same test in all ten
blocks, at 1.9 ms overall.

The [local helpers](../engines/local-helpers.md) ran on one machine at
rate 0.66 with silent output. For start times the clock stopped when Omnivox
reported that it had begun consuming speech. Keyboard handling, Emacs, device
buffers and acoustic delay fall outside these times. Listen separately to
judge clarity and pronunciation.

## Starting and replacing speech

Each pair gives the median and 95th percentile in milliseconds for 60
requests. Lower means sooner. For the last column, the client sent Stop
immediately after a paragraph started and asked for “Next line” on the
same engine. Every previous request reported cancellation.

### Windows from WSL2

| Engine | Letter o | Sentence | Code | Stop to next line |
| --- | ---: | ---: | ---: | ---: |
| Keynote | 29.0 / 40.5 | 30.0 / 38.7 | 28.2 / 40.0 | 29.3 / 39.4 |
| Klatter | 31.3 / 40.7 | 31.3 / 39.9 | 32.5 / 41.1 | 31.1 / 39.8 |
| Glottis | 32.4 / 44.1 | 34.7 / 49.6 | 38.2 / 49.8 | 35.1 / 46.0 |
| Clarus | 30.7 / 41.0 | 31.2 / 40.0 | 35.6 / 45.8 | 31.1 / 42.4 |
| Eloquence | 31.6 / 40.6 | 33.2 / 45.0 | 34.8 / 45.5 | 48.0 / 54.7 |

After Stop, Keynote had the fastest median in seven blocks and Klatter
in three. Keynote beat Eloquence in all ten blocks and Clarus in nine.
The median cancellation acknowledgement took less than 1 ms on every
engine. Eloquence had two slower acknowledgements, 13.0 and 20.1 ms.
The table includes both corresponding replacements.

### Linux inside WSL2

| Engine | Letter o | Sentence | Code | Stop to next line |
| --- | ---: | ---: | ---: | ---: |
| Keynote | 1.40 / 1.84 | 1.63 / 2.22 | 1.59 / 2.34 | 5.86 / 10.46 |
| Klatter | 1.55 / 2.18 | 1.88 / 2.26 | 2.00 / 2.55 | 1.87 / 2.66 |
| Glottis | 2.52 / 5.86 | 3.47 / 6.71 | 4.29 / 7.77 | 3.08 / 6.71 |
| Clarus | 1.83 / 2.71 | 2.22 / 2.95 | 3.51 / 5.31 | 3.54 / 6.59 |
| Eloquence via Voxin | 14.56 / 15.58 | 26.60 / 28.48 | 34.81 / 37.83 | 17.43 / 19.15 |

Keynote started the sentence and code fastest in every Linux block.
It took longer to replace a running paragraph than Klatter or Clarus.
Both clients ran in WSL2. Only the Windows run crossed into a Windows
worker. The builds, helper processes and Eloquence runtimes also differ,
so the comparison cannot isolate the cost of crossing that boundary.

## Finishing a paragraph

These are median milliseconds from submission to completion with null
output. The two tracking columns add one event before each of the 72
words in the same text. The worker still generates and processes the
audio. A real audio device would play it at the selected speech rate.

| Engine | Windows | Windows with tracking | Linux | Linux with tracking |
| --- | ---: | ---: | ---: | ---: |
| Keynote | 141.6 | 170.6 | 49.9 | 51.7 |
| Klatter | 364.9 | 382.9 | 77.0 | 81.3 |
| Glottis | 177.9 | 176.6 | 72.9 | 75.6 |
| Clarus | 155.1 | 170.3 | 61.0 | 70.9 |
| Eloquence | 196.2 | 209.8 | 268.5 | 364.8 |

Keynote finished the plain paragraph fastest in nine Windows blocks
and all ten Linux blocks. On Windows, Klatter took 2.6 times as long as
Keynote despite starting the short sentence within 2 ms of it. Glottis
had similar Windows medians with and without tracking. Each condition
ran separately and small differences can reflect scheduling noise.

## Repeated navigation

The [navigation client](data/2026-12-24-local-synths/navigation.py)
began a 288-word passage, then sent Stop and immediately requested the
same passage on the same engine every 100 ms. The client kept sending
without waiting for a reply. This tests sustained interruption of long
speech. The earlier next-line test replaced one paragraph with two words.

Each engine ran six bursts of ten replacements on each platform, followed
by a separate run of six bursts of 30. Each burst began with a short
untimed warm-up. The six engines rotated through all six positions.
The client checked the voice of every observed start and required the
last passage of each burst to finish.

The first two counts on each row show how many replacements started.
The times give the median and 95th percentile in milliseconds from Stop
to the next start in the longer run. If the following Stop cancelled a
request before the worker reported a start, the file retains a blank
time. The counts include these requests in the denominator. The timing
percentiles cover observed starts only.

### Windows navigation

| Engine | Short bursts, out of 60 | Long bursts, out of 180 | Median / 95th percentile, ms |
| --- | ---: | ---: | ---: |
| Keynote | 59 | 180 | 33.8 / 42.7 |
| Klatter | 60 | 180 | 35.6 / 46.0 |
| Glottis | 60 | 180 | 38.1 / 53.8 |
| Clarus | 60 | 176 | 37.7 / 47.2 |
| Eloquence | 60 | 179 | 46.2 / 67.5 |
| DECtalk | 58 | 167 | 39.5 / 55.0 |

Keynote missed one start in the [short bursts](data/2026-12-24-local-synths/windows-nav.csv).
All three local engines started every replacement within 100 ms in the
[long bursts](data/2026-12-24-local-synths/windows-nav-long.csv).
The four missing Clarus starts occurred together in one burst. Two final
DECtalk requests took 121 and 142 ms to start. Both finished. These
counts describe this workload and cannot establish a general failure rate.

### Linux navigation

| Engine | Short bursts, out of 60 | Long bursts, out of 180 | Median / 95th percentile, ms |
| --- | ---: | ---: | ---: |
| Keynote | 60 | 180 | 7.0 / 11.7 |
| Klatter | 60 | 180 | 2.9 / 6.7 |
| Glottis | 60 | 180 | 6.9 / 11.5 |
| Clarus | 60 | 180 | 8.8 / 12.7 |
| Eloquence via Voxin | 50 | 150 | 57.6 / 64.7 |
| DECtalk | 60 | 180 | 24.9 / 26.9 |

Klatter led every Linux burst block. The next Stop arrived before an
Eloquence start on 10 of 60 replacements in the
[short bursts](data/2026-12-24-local-synths/linux-nav.csv) and 30 of
180 in the [long bursts](data/2026-12-24-local-synths/linux-nav-long.csv).
All other engines started every replacement within 100 ms. Both platforms
acknowledged every cancellation in the burst tests. All 144 final passages
completed.

## Direct Windows helper measurements

Keynote produced the most audio per second of processing and used the
least CPU. Klatter produced a shorter recording yet took longer to
generate it. Even Klatter produced about 94 seconds of speech per second
of elapsed time. That leaves ample capacity for this particular reading
task. It says little about how rapidly speech starts after a keypress.

The Windows client started ten fresh processes per engine with operating
system caches in use. The first column adds launch through the voice
descriptor to the first request through its first audio chunk. The other
columns summarise 120 warm paragraphs per engine. These are medians.
The multiple divides each recording's duration by that trial's elapsed
time to completion. Higher means faster synthesis.

| Engine | Launch plus first chunk, ms | Warm first chunk, ms | Warm completion, ms | Audio, seconds | Times real time |
| --- | ---: | ---: | ---: | ---: | ---: |
| Keynote | 146 | 0.54 | 10.9 | 14.36 | 1,320 |
| Klatter | 174 | 2.67 | 135.8 | 12.80 | 94 |
| Glottis | 160 | 2.19 | 47.8 | 13.16 | 275 |
| Clarus | 385 | 1.01 | 29.7 | 13.76 | 464 |
| Eloquence | 235 | 3.51 | 77.0 | 13.57 | 176 |

The [Windows probe](data/2026-12-24-local-synths/LocalTiming.cs) used
helper protocol 5 and local Windows pipes. It checked the selected voice,
decoded all 16-bit mono audio, verified a non-zero signal and compared
the byte count with the reported frame count. Klatter and Glottis used
22,050 Hz. The others used 11,025 Hz. Completion includes encoding, pipe
transfer and client decoding. It excludes the Omnivox worker, its text
processing and the rest of its audio pipeline.

| Engine | Helper CPU ms per paragraph | Private memory, MiB | Working set, MiB |
| --- | ---: | ---: | ---: |
| Keynote | 6.5 | 2.4 | 18.4 |
| Klatter | 136.7 | 5.4 | 24.1 |
| Glottis | 46.9 | 2.5 | 19.7 |
| Clarus | 29.3 | 11.1 | 31.5 |
| Eloquence | 76.8 | 23.9 | 37.4 |

For each process the probe divided the CPU time across the 12 warm
paragraphs by 12 and sampled memory after the last one. The table gives
the median of ten such readings for the helper alone. The working set
includes shared pages. Windows CPU counters are coarse for fast helpers.
Keynote's block averages ranged from 2.6 to 9.1 ms per paragraph.
The [native trials](data/2026-12-24-local-synths/native.csv) include
trial zero, cumulative CPU since the warm-up and each memory reading.

## Trials and reproduction

The [comparison client](data/2026-12-24-local-synths/compare.py) reused
the synthetic prompts from the [earlier Windows comparison](2026-12-23-clarus-windows.md).
All engines ran again on this build. The client registered exact voices
with fallback disabled. It checked availability, the actual voice and
each terminal outcome. The IDs were `keynote/en-us`, `klatter/en-us`,
`glottis/male`, `clarus/en-us:adult-male-1` and `eloquence/v1`. Navigation
also included `dectalk/paul`. Other presets and rates can behave differently.

The [Windows](data/2026-12-24-local-synths/windows.csv) and
[Linux](data/2026-12-24-local-synths/linux.csv) runs each used one
persistent worker with ten blocks. For each prompt the client rotated
and reversed the engine order so that each engine took every position
twice over the ten blocks. Trial zero warmed each case in each block.
The next six trials counted. All observations remain in the CSV files,
including warm-ups and outliers. The separate one-block pilots checked
the setup. The tables exclude these pilots. The different runs took place
in sequence on an active workstation. Other applications and scheduling
can affect individual blocks.

A WSL2 client sampled `time.perf_counter_ns` before each request write.
A separate reader thread timestamped the worker's first
`utterance_started` and terminal records. Interruption times start at
the Stop write. The [summary script](data/2026-12-24-local-synths/summarize.py)
checks the trial IDs and reports medians, nearest-rank 95th percentiles
and block medians. To recalculate the published results without speech
software, run this from the Omnivox checkout.

```sh
pack=docs/benchmarks/data/2026-12-24-local-synths
python3 -B "$pack/summarize.py"
```

### Builds

The release-profile x86-64 binaries used Omnivox
`d842e482f270e6f868bf5006372317f1074165bd` and Rust 1.97.1.
The Windows GNU development runtime `cbc31ebae4e66778` recorded
Emacsvox `c71eb2a53a1bcd317909c2d19a77acb8049ebb53` and empty diffs for
both projects. The [binary digests](data/2026-12-24-local-synths/payloads.sha256)
identify the two servers and the helper executables by platform.
Windows used the local x86 Eloquence and DECtalk helpers. Linux used
Voxin 3.4 for Eloquence. The [local builds](../engines/local-helpers.md)
used BeSTspeech C89 `6c1ab44f`, Klatter `7142b0b6` and Glottis
`5ff823f8`. Clarus used `cca7e887` with default voice settings.
The previous Windows report used a stereo Clarus helper. This one
returns native mono, so the older helper timings describe a different
audio path.

### Repeat the worker tests

Use an Emacsvox checkout beside Omnivox. Select the Windows runtime in
the WSL launcher and register the three Windows helpers in its usual
`helpers.d` directory. Build the Linux server and its three local helpers.
Both platforms also need working Clarus and licensed Eloquence installations.
The navigation tests need DECtalk. Run each command to completion before
starting another benchmark.

```bash
pack="$PWD/docs/benchmarks/data/2026-12-24-local-synths"
out=$(mktemp -d)
launcher="$PWD/../emacsvox/servers/omnivox"
unset OMNIVOX_CONFIG_DIR OMNIVOX_PROGRAM OMNIVOX_ENGINE OMNIVOX_VOICE
unset EMACSVOX_OMNIVOX_CONFIG_FILE
export EMACSVOX_OMNIVOX_DIAGNOSTIC=1 OMNIVOX_AUDIO_OUTPUT=null
export OMNIVOX_VOICE_ROOT="$(wslpath -w "$out/windows-voices")"
python3 -Bu "$pack/compare.py" "$launcher" > "$out/windows.csv"
python3 -Bu "$pack/navigation.py" "$launcher" > "$out/windows-nav.csv"
python3 -Bu "$pack/navigation.py" "$launcher" --steps 30 > "$out/windows-nav-long.csv"

(
  export OMNIVOX_CONFIG_DIR="$PWD/target/local-helpers/x86_64-unknown-linux-gnu"
  export OMNIVOX_VOICE_ROOT="$out/linux-voices"
  linux="$PWD/target/release/omnivox"
  python3 -Bu "$pack/compare.py" "$linux" > "$out/linux.csv"
  python3 -Bu "$pack/navigation.py" "$linux" > "$out/linux-nav.csv"
  python3 -Bu "$pack/navigation.py" "$linux" --steps 30 > "$out/linux-nav-long.csv"
)
```

### Repeat the direct helper tests

Use the same Bash session. The Windows probe expects the three
registrations in the default Windows configuration directory. Check
the program paths in those files before running it. This command
compiles the probe in Windows PowerShell and reads the local helper
paths from the registrations.

```bash
server=$(EMACSVOX_OMNIVOX_PROBE_ONLY=1 "$launcher")
export NATIVE_TIMING="$(wslpath -w "$pack/LocalTiming.cs")"
export NATIVE_RUNTIME="$(wslpath -w "$(dirname "$server")")"
export WSLENV="${WSLENV:+$WSLENV:}NATIVE_TIMING:NATIVE_RUNTIME"
powershell.exe -NoProfile -NonInteractive -Command '
$ErrorActionPreference = "Stop"
$folder = Join-Path $env:APPDATA "omnivox\helpers.d"
function Get-LocalSynthProgram([string]$id) {
    $manifest = Join-Path $folder ($id + ".json")
    $entry = Get-Content -Raw -LiteralPath $manifest | ConvertFrom-Json
    $file = [IO.Path]::GetFileName($entry.program)
    if ($entry.engine_id -ne $id -or $file -ne ("omnivox-" + $id + "-helper.exe")) {
        throw "Unexpected manifest"
    }
    return $entry.program
}
Add-Type -TypeDefinition ([IO.File]::ReadAllText($env:NATIVE_TIMING))
[LocalTiming]::Run($env:NATIVE_RUNTIME,
    (Get-LocalSynthProgram "keynote"), (Get-LocalSynthProgram "klatter"),
    (Get-LocalSynthProgram "glottis"), $false)' > "$out/native.csv"
cp "$pack/summarize.py" "$out/"
python3 -B "$out/summarize.py"
```

The last command checks the new files in `$out`. A missing engine or
voice stops the client. Check that exact engine with `--audio-output null`,
`--engine` and `--check` before repeating the failed run.
