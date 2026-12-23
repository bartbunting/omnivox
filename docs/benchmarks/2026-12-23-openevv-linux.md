# Switching between Eloquence and OpenEVV on Linux

On this Linux installation, OpenEVV started lowercase `o` about 11 ms
sooner than Eloquence. After Stop, Eloquence started the next line about
1.7 ms sooner. This comparison measures the first speech event in a warm
worker. It excludes Emacs, the keyboard and sound at the speaker.

## Results

Times are in milliseconds. Each cell gives the median and 95th percentile
of 100 requests per engine. The change compares medians with Eloquence.
Lower means sooner.

| Request and observation | Eloquence via Voxin 3.4 | OpenEVV 0.7 with corrected peaks | Change |
| --- | ---: | ---: | ---: |
| Lowercase o to first source event | 14.58 / 15.85 | 3.63 / 5.01 | −75% |
| Short sentence to first source event | 26.49 / 28.53 | 6.03 / 8.19 | −77% |
| Code to first source event | 34.98 / 36.91 | 7.53 / 9.79 | −78% |
| Stop to the next line's first source event | 17.85 / 19.15 | 19.60 / 24.73 | +10% |
| Stop to cancellation acknowledgement | 0.63 / 1.06 | 0.77 / 10.20 | +22% |

OpenEVV had a lower median for each uninterrupted case in all ten blocks.
Eloquence had a lower median for replacement speech in nine. Some OpenEVV
cancellation acknowledgements took longer. The tail estimates describe
this run only. The comparison has no pass threshold because the two
engines produce different speech and use different runtime processes.

The [worker trials](data/2026-12-23-openevv-linux/worker-0.66.csv) used
one Linux worker with null output in WSL2. Both engines used their first
US English voice, `v1`, at rate 0.66 with no added effects. The harness
checked both inventories, disabled fallback and verified the actual voice
and outcome of each request. It alternated the first engine between trials
and blocks. For each engine and case, trial zero warmed each block and the
next ten trials counted. All 880 rows are retained, including warm-ups and
outliers. There were no failed trials.

The client sampled `time.perf_counter_ns` before writing the request and
when it read `utterance_started`. For interruption it sent Stop after the
paragraph started, immediately requested “Next line” and timed both events
from the Stop write. The first event acknowledged cancellation of the old
paragraph. The other marked the start of the new line.

An [initial run](data/2026-12-23-openevv-linux/initial-0.66.csv) preceded
stricter validation of misplaced helper arguments. Its median times for
lowercase `o` were 14.95 and 4.08 ms. The corresponding times for replacement
speech were 18.16 and 20.83 ms. The table uses the repeat run alone.

## Repeat the comparison

These historical commands require the development Linux bridge and an
Emacsvox launcher with the OpenEVV library picker. Use an OpenEVV 0.7
shared library built for the helper's architecture and install licensed
Eloquence separately. In Bash from that Omnivox checkout,
set `library` to the absolute path of the corrected Linux library and
`launcher` to the Emacsvox checkout's `servers/omnivox` script. The private
launcher input below exercises the same path as the Linux file picker.

```sh
make build
scratch=$(mktemp -d)
pack=docs/benchmarks/data/2026-12-23-openevv-windows
export OMNIVOX_CONFIG_DIR="$scratch/config" OMNIVOX_VOICE_ROOT="$scratch/voices"
mkdir -p "$OMNIVOX_CONFIG_DIR" "$OMNIVOX_VOICE_ROOT"
export OMNIVOX_PROGRAM="$PWD/target/release/omnivox"
export EMACSVOX_LOCAL_OPENEVV_LIBRARY="$library"
export OMNIVOX_AUDIO_OUTPUT=null EMACSVOX_OMNIVOX_DIAGNOSTIC=1
unset OMNIVOX_ENGINE OMNIVOX_OPENEVV_LIBRARY OMNIVOX_OPENEVV_DLL EMACSVOX_LOCAL_OPENEVV_DLL
PYTHONPATH="$pack" python3 -B -u -c 'import compare; compare.CASES["key"]="o"; compare.main()' \
  "$launcher" --rate 0.66 --blocks 10 --trials 10 > "$scratch/worker-0.66.csv"
python3 -B "$pack/summarize.py" "$scratch/worker-0.66.csv"
```

The [harness](data/2026-12-23-openevv-windows/compare.py) supplies the
sentence, code and interruption text. Use its worker mode as shown. The
optional Windows helper test expects mono samples at 11,025 Hz. The
[summary script](data/2026-12-23-openevv-windows/summarize.py) checks the
expected rows and uses nearest-rank percentiles. It also accepts either
retained timing file.

## Check the Linux helper and letter peaks

All eight OpenEVV voices streamed stereo audio at 44,100 Hz. The
[helper results](data/2026-12-23-openevv-linux/helper.csv) cover 200
completed syntheses and 40 cancellation probes. Each helper produced 366
markers. The resource samples cover startup, readiness, iteration 25 and
shutdown. This short check cannot establish long-session memory use.

```sh
for voice in v{1..8}; do
  python3 -B tools/stress_helper.py target/release/eloquence/omnivox-eloquence-helper \
    --engine-id openevv --helper-arg=--openevv --helper-arg="$library" \
    --require-streaming --require-acss rate --require-acss average_pitch \
    --require-acss pitch_range --require-acss stress --require-acss richness \
    --require-acss volume --voice-id "$voice" --iterations 25 \
    --health-every 5 --cancel-every 5 --json-output "$scratch/$voice.json"
done
```

The [letter measurements](data/2026-12-23-openevv-linux/letters.csv)
compare fresh processes using original and corrected Linux libraries.
The largest step between adjacent left-channel samples for lowercase `o`
fell from 0.584 to 0.097 on a scale where 1 is full amplitude. Both raw
outputs had 5,896 frames. After processing, the corrected file was five
frames shorter. The two capital `O` files matched byte for byte at each
stage. This reproduces the [Windows peak correction](2026-12-23-openevv-peaks.md)
in the signal. Linux listening remains unverified. The device check used
a private ALSA recorder because the shared WSLg PulseAudio server timed out.

Set `original` to the absolute path of the unmodified library. Repeat the
following in a case-sensitive directory. Compare the processed WAVs and
their `_raw.wav` counterparts. The samples are stereo 32-bit floats.

```sh
for version in 0.7 corrected; do
  lib="$library"
  if [ "$version" = 0.7 ]; then lib="$original"; fi
  for letter in o O; do
    pitch=1.0
    if [ "$letter" = O ]; then pitch=1.5; fi
    OMNIVOX_OPENEVV_LIBRARY="$lib" "$OMNIVOX_PROGRAM" --engine openevv \
      --rate 0.66 --pitch "$pitch" --voice-volume 1 \
      --dump-wav v1 "$scratch/$version-$letter.wav" "$letter"
  done
done
```

## Build identities

Ubuntu 26.04.1 LTS on x86-64 WSL2 used kernel 6.18.58.1, 22 virtual CPUs
on an Intel Core Ultra 9 185H, Rust 1.97.1 and Python 3.14.4. Omnivox was
`44552d7edc43e4913971b15ac1b1e58e45eb7767` with local Linux OpenEVV changes.
The launcher matches Emacsvox `e6eed6fd718d47799c6fda276315480e48d408fd`.
Voxin used its 1.6.3 wrapper. Each OpenEVV library was built with
`make -j6 CCACHE= so` from a fresh source archive with US English data.
The original revision was `7ffd7549e985a46ac1dcb0264c95b9111cbde304`
and the correction was `98d5fba40681b13923f55bcb15b2a404d6978db0`.

| Input | SHA-256 |
| --- | --- |
| Server | `3ba2c603301f52ab760529da47e10869df42b23e70b162da98e41c81d76c76df` |
| Shared helper | `4734159018fc4ed4c98f7d22ac5014d48c119c6b0b8a228ba7d76313640e209f` |
| Initial server | `42e6d8c4d667ebdc52607c3ab860a4fd45cbecab6830205d5d4f8aa637cd3023` |
| Initial shared helper | `193170f3f59b824a91b280366fc450b6b808588aee6b8786c747b53b56ba9454` |
| Launcher | `8321386f293c0c71792b841d73f47bad0d4143666f8485772ec91459d3149597` |
| Voxin wrapper | `902286299f9a0be38eca2dd9f0dbfebcf7d779cf69f2e3733ca58cdef415065b` |
| OpenEVV original | `68e8afc0ab397e125fbd78973e20012f7f228c71e3b6ce31af8a3d8b6a8e8b86` |
| OpenEVV corrected | `b8b7b0124f92184f7aed46ea54ef11d793c786d3d46085502f2c6f381d571494` |

The [checksums](data/2026-12-23-openevv-linux/SHA256SUMS) cover all
four measurement files.
