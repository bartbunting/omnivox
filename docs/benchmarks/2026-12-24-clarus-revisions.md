# Clarus startup and memory on 24 December 2026

Keep the [1.20 Clarus revision](../engines/clarus.md) for responsive first
speech. The newer build saved about 36 MiB for two Linux helpers after three
languages, but delayed the first English audio by 40 to 52 ms at the median.
With English already loaded, the median time to start another line was below
one millisecond on both revisions.

[The upstream comparison](https://github.com/Mudb0y/clarus/compare/cca7e8878479d2bbd3abaaedf2e59380eaabd10c...af1a64370aafe32d94f5b3b640eb7b8af3c07d9d)
covers 83 commits. They change how Clarus packs and loads language data,
including English spellings, Japanese readings and Mandarin dictionaries.
The newer helper executable was 8.6% smaller on Linux and 3.7% smaller on
Windows. Recheck startup and retained memory together on the next update.

## First English sentence

These are medians in milliseconds from starting a new helper to receiving
the first audio packet. The last column counts pairs in which the pinned
build delivered audio sooner.

| Helper | Rate | Pinned | Newer | Pin faster |
| --- | ---: | ---: | ---: | ---: |
| Windows from WSL2 | 0.50 | 412.1 | 462.9 | 29 of 30 |
| Windows from WSL2 | 1.00 | 410.9 | 450.7 | 27 of 30 |
| Linux inside WSL2 | 0.50 | 116.3 | 164.0 | 30 of 30 |
| Linux inside WSL2 | 1.00 | 117.4 | 169.8 | 30 of 30 |

The Windows clock includes starting an executable across the WSL boundary.
Timing only the first synthesis request, after the helper had listed its
voices, also favoured the pin in every pair. At rate 0.50 those medians were
126.8 and 186.5 ms on Windows, and 114.4 and 162.3 ms on Linux. Omnivox
normally keeps a running helper. These timings exclude Emacs, worker
routing, audio device buffers and the time to hear sound.

## Speech in a running helper

Medians in milliseconds at rate 0.50 start when the client sends the
request. The paragraph row ends at completion. All other rows end at the
first audio packet.

| Request | Windows pinned | Windows newer | Linux pinned | Linux newer |
| --- | ---: | ---: | ---: | ---: |
| Letter o | 0.73 | 0.77 | 0.37 | 0.37 |
| Repeated line | 0.88 | 0.95 | 0.46 | 0.47 |
| Whole paragraph | 38.17 | 40.98 | 21.82 | 23.89 |
| First Japanese sentence | 259.1 | 260.9 | 235.2 | 230.4 |
| First Mandarin sentence | 131.4 | 148.7 | 117.6 | 134.8 |

Both builds produced the same frame counts and SHA-256 hashes for every
timed prompt at each rate, including the return to English. Linux and
Windows agreed as well. The prompts cover three languages and one voice
per language. Other pronunciations and listening quality remain untested
by this comparison.

## Memory with two Linux helpers

Each value is the median combined proportional set size in MiB across
six trials. Proportional set size counts a process's share of resident
pages. Both helpers stayed open and spoke the same prompts in sequence.

| Point in each trial | Pinned | Newer |
| --- | ---: | ---: |
| After listing voices | 1.9 | 2.0 |
| After English | 14.6 | 10.8 |
| After Japanese | 61.1 | 32.6 |
| After Mandarin | 78.7 | 42.9 |
| Back in English | 78.7 | 42.9 |

The client read each process's `smaps_rollup` after synthesis. The
samples exclude temporary peaks during loading. No pages were swapped.
Windows memory usage requires a separate measurement.

## Reproduce the comparison

The [timing harness](data/2026-12-24-clarus-revisions/compare.py) sends
the seven synthetic prompts directly over helper protocol 5, using
`adult-male-1`, mono 11,025 Hz PCM, natural clarity and no preload.
Both builds run once for each rate in a pair. Build order alternates by
pair and rate order reverses every two pairs. Pair zero warms the file
cache and remains in the data. All 30 subsequent pairs count, including
outliers. The 95th percentile uses the nearest rank.

The [Linux trials](data/2026-12-24-clarus-revisions/linux.tsv),
[Windows trials](data/2026-12-24-clarus-revisions/windows.tsv) and
[Linux memory observations](data/2026-12-24-clarus-revisions/memory.tsv)
use `current` for the pin and `candidate` for the newer revision. To
check completeness and recalculate the tables, run this from the
Omnivox root with Python 3.

```sh
d=docs/benchmarks/data/2026-12-24-clarus-revisions
python3 -B "$d/summarize.py" "$d/linux.tsv" "$d/windows.tsv" "$d/memory.tsv"
```

The host used an Intel Core Ultra 9 185H, x86-64 WSL2 and Python 3.14.4.
Omnivox commits `8159aea0` and `1e33b041` have identical helper,
library and build sources. Use `1e33b041` for both builds. The
[executable hashes](data/2026-12-24-clarus-revisions/payloads.sha256)
identify the four measured files. Compile with Rust 1.97.1 in release
mode and Zig 0.17.1 with `ReleaseSmall` and baseline CPU settings.
Use the same [build recipe](../../tools/build_clarus.py) including the
MinGW thread-local storage flag on Windows.

- The pinned source is `cca7e8878479d2bbd3abaaedf2e59380eaabd10c`.
  Build the usual helper with the committed input lock.
- The experimental source is `af1a64370aafe32d94f5b3b640eb7b8af3c07d9d`.
  Export that Git tree into a separate test checkout. Its tree digest
  from `build_clarus.tree_digest` is
  `143fa340d71d8952a7a33075a14b560da3b093cfe355210a4057dc658cffa137`.
  The comparison used the exported tree directly with
  `build_clarus.prepare` and marked the archive digest unavailable in
  the test copy of the input lock. Keep experimental inputs out of
  release packages. Build only `omnivox-clarus-helper` with
  `cargo build --release --locked` for each target below.

Supply the two Linux executables as `LINUX_PIN` and `LINUX_NEW`
for `x86_64-unknown-linux-gnu`. Set `WIN_PIN` and `WIN_NEW` to the
`x86_64-pc-windows-gnu` executables on the Windows drive, using WSL
paths. The Linux run used logical CPUs 2, 4, 6 and 8. Choose available
CPUs on the test host. Write new results outside the retained data.

```sh
results=$(mktemp -d)
taskset -c 2,4,6,8 python3 -B "$d/compare.py" "$LINUX_PIN" "$LINUX_NEW" > "$results/linux.tsv"
python3 -B "$d/compare.py" "$WIN_PIN" "$WIN_NEW" > "$results/windows.tsv"
python3 -B "$d/memory.py" "$LINUX_PIN" "$LINUX_NEW" > "$results/memory.tsv"
python3 -B "$d/summarize.py" "$results"/*.tsv
```
