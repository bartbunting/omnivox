# Response time with the built-in OpenEVV bridge

On this Windows installation, the [corrected OpenEVV DLL](2026-12-23-openevv-peaks.md)
started lowercase `o` about 3 ms later than Eloquence. It started a new
line after Stop about 3 ms sooner. The same worker used both engines with
their first US English voice at rate 0.66. This compares the two engines.
It does not isolate the cost of the peak correction.

## Results

Times are in milliseconds. Each cell gives the median and 95th percentile
of 100 trials. Lower means sooner.

| Request and observation | Eloquence 6.1 | OpenEVV 0.7 with corrected peaks |
| --- | ---: | ---: |
| Lowercase o to first source event | 34.5 / 42.8 | 37.5 / 47.1 |
| Short sentence to first source event | 34.0 / 46.2 | 42.6 / 52.6 |
| Code to first source event | 36.7 / 46.9 | 46.0 / 54.6 |
| Stop to the next line's first source event | 46.0 / 54.9 | 43.3 / 54.1 |
| Stop to cancellation acknowledgement | 0.9 / 1.7 | 1.2 / 17.9 |

OpenEVV took longer to acknowledge some cancellations. Its median time
to the next line was lower in six of ten blocks. The WSL client timed
each request from the write to receipt of the corresponding event. The
Windows worker used null audio. The measurements exclude keyboard
handling, Emacs and speaker output.

## Repeat the comparison

Use the [same Windows and WSL setup](2026-12-23-openevv-windows.md#repeat-the-comparison)
and [voice-switching harness](data/2026-12-23-openevv-windows/compare.py).
This run selected the [built-in bridge](../../windows-helpers/README.md#openevv)
through `OMNIVOX_OPENEVV_DLL` and replaced the harness's letter A with
lowercase o. The helper tests use the same DLL and helper binary.

In Bash from the Omnivox checkout, set `runtime` to the staged Windows
directory as seen from WSL and `dll` to the corrected x86 DLL as seen from
WSL. Set `launcher` to the Emacsvox checkout's `servers/omnivox` script.
Set `scratch` to a fresh test directory on the Windows drive as seen from WSL.

```sh
pack=docs/benchmarks/data/2026-12-23-openevv-windows
mkdir -p "$scratch/config" "$scratch/voices"
export OMNIVOX_CONFIG_DIR="$(wslpath -w "$scratch/config")"
export OMNIVOX_VOICE_ROOT="$(wslpath -w "$scratch/voices")"
export OMNIVOX_PROGRAM="$runtime/omnivox.exe"
export OMNIVOX_OPENEVV_DLL="$(wslpath -w "$dll")"
export OMNIVOX_AUDIO_OUTPUT=null EMACSVOX_OMNIVOX_DIAGNOSTIC=1
PYTHONPATH="$pack" python3 -B -u -c 'import compare; compare.CASES["key"]="o"; compare.main()' \
  "$launcher" "$runtime/OmnivoxEloquenceHelper32.exe" "$OMNIVOX_OPENEVV_DLL" \
  --rate 0.66 --blocks 10 --trials 10 > formal-0.66.csv
python3 -B "$pack/summarize.py" formal-0.66.csv
```

The [measurements](data/2026-12-23-openevv-bridge/formal-0.66.csv) retain
all 1,340 rows, including warm-ups and outliers. Trial zero is the warm-up
for each case in each block and counts only for helper startup. The
[summary script](data/2026-12-23-openevv-windows/summarize.py) checks every
expected row and uses nearest-rank percentiles. Each engine ran first on
alternate trials. Every worker trial checked the exact voice ID and result.

The local development build was `f7876ddfbdc1a97d`. It used Omnivox
`81f125a2136e2f84e9e2de4a93d7d2a027c4f57b` with pending routing and
OpenEVV changes and Emacsvox `3f93ce3b3fb2a528ae66b9fed7e5e8ece429588c`
with local launcher changes. These revisions alone do not identify the binaries.

| Input | SHA-256 |
| --- | --- |
| Windows server | `b6c762441275e2f1ca04b597f58fbf4ea02dd9d1b1b4c57a8c8a64ceb5f5ca06` |
| Shared x86 helper | `193c8dd6c5a8cfc9951ded8e49f9732744501a3789277be35270e038437dabe7` |
| OpenEVV DLL | `a3b868925b7cc131dd27d6908bca5b57157a2428c509d4054ead9d133bcef371` |
