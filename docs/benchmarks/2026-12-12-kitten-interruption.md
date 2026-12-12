# Kitten speech after interrupting a short synthesis request

The stock Kitten helper handled six of six interruptions without restarting
when Omnivox sent one word per synthesis request. Fresh speech began in a
median 254 ms after submission. At the default 30 words, each interruption
restarted the helper and fresh speech began in 1,536 ms. A two-word limit
produced both outcomes.

The shorter requests carry a cost. The winner of a five-request navigation
burst started in 183 ms at one word per request and took 3,559 ms to finish.
The 30-word setting took 2,548 ms to start and 2,552 ms to finish. Keep
Kitten experimental and test whether multiword synthesis can yield promptly
while retaining connected speech and word timing.

## Interruption and replacement

The probe sent Stop 100 ms after the server reported starting synthesis of a
20-word request. It immediately submitted “Next line”. All 18 matched old
requests cancelled before their first source event. Each replacement
completed on Kitten's selected voice. At a one-word limit, the first source
event covers “Next” and the terminal record covers both words.

| Host limit | Helper restarts | Stop to old terminal | Fresh first source | Fresh completion |
| --- | ---: | ---: | ---: | ---: |
| 30 words | 6 of 6 | 0.83 ms | 1,536 ms | 1,537 ms |
| 2 words | 2 of 6 | 1.10 ms | 642 ms | 642 ms |
| 1 word | 0 of 6 | 0.88 ms | 254 ms | 471 ms |

The two-word runs that kept the helper produced fresh speech in 484–718 ms.
The two restarts took 1,271 and 1,762 ms. In four further checks per setting,
the Linux helper's PID and process start time agreed with every logged restart
or continued use. The probe compared the server's Kitten child after warm-up
and after each completed replacement.
[Interruption samples](data/2026-12-12-kitten-chunks/short-host-interruption.csv)
and [process identity checks](data/2026-12-12-kitten-chunks/short-host-process.csv)

## Whole requests and word positions

| Host limit | Dense first source | Dense completion | Replacement first source | Replacement completion |
| --- | ---: | ---: | ---: | ---: |
| 30 words | 3,079 ms | 3,085 ms | 2,548 ms | 2,552 ms |
| 2 words | 612 ms | 5,133 ms | 673 ms | 5,109 ms |
| 1 word | 125 ms | 3,241 ms | 183 ms | 3,559 ms |

Each burst cancelled four older requests. At each limit the word-position
probe reached all 12 requested UTF-8 spans, including the two occurrences of
“42” after “café”. These runs measured source consumption on null output.
Natural phrasing, audible latency and longer listening remain open.
[Individual speech timings](data/2026-12-12-kitten-chunks/short-host-speech.csv)

## Reproduction

Use the same server, stock helper, model, CPU affinity and probes as in the
[eight-word comparison](2026-12-12-kitten-chunks.md#reproduction). Configure
`speech.max_chunk_words` as 1, 2 or 30 in each private host configuration.
Leave the Kitten helper's inference cap at 30. Run the interruption probe
with two trials and the word-position probe once for each setting.
With each configuration selected, run
`python3 docs/benchmarks/data/2026-12-12-kitten-chunks/check_process.py "$server"`
twice to repeat the Linux process check.

For the burst and dense workloads run `tools/benchmark_server.py` with
`--case dense --case replacement --mode warm --warmups 1 --iterations 2`
and the same exact-voice and null-output arguments. Three blocks rotated the
settings in the order 30/2/1, 2/1/30 and 1/30/2. Another test process briefly
shared CPUs during the first 30-word control block. Both CSVs retain those
observations under `overlap`. A fourth control block supplied the replacement
samples under `matched`. The tables give sample medians from six matched
observations per setting and workload.
