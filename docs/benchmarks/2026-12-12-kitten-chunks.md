# Kitten Nano replacement speech and word positions

Kitten Nano's first audio-source event arrived sooner when Omnivox split the
text into eight-word requests. With the stock Kitten helper, median time for
the winning replacement fell from 2.33 to 1.21 seconds. Completion took
longer, from 2.33 to 2.99 seconds. Shortening inference calls inside the
buffered helper gave no comparable benefit. All three Kitten configurations
placed actions on the 12 requested words.

Kitten remains an experimental engine. For a further trial, the outstanding
question is whether an interrupted inference can release the helper in time
to preserve its loaded model. Eight-word requests alone left fresh speech
more than a second away after Stop.

## Warm speech

The first comparison changed the Kitten helper's inference limit from 30 to
eight words. Omnivox kept its default 30-word limit. The Piper comparator
used the same server, workloads and host settings. Each cell gives the median
milliseconds from submission to the first source event on null output.

| Configuration | One word | Dense text with actions | Winner of five replacements |
| --- | ---: | ---: | ---: |
| Kitten, 30-word helper | 154 | 2,849 | 2,257 |
| Kitten, eight-word helper | 157 | 2,836 | 2,817 |
| Piper Kristin medium | 67 | 845 | 625 |

The second comparison kept the stock helper and changed
`speech.max_chunk_words` in a private configuration. The host can start one
completed chunk while the helper synthesizes the next. The helper-only trial
buffered all its inference results before returning audio to the host.

| Workload | Host 30, first source | Host 8, first source | Host 30, completion | Host 8, completion |
| --- | ---: | ---: | ---: | ---: |
| One word | 152 ms | 181 ms | 152 ms | 181 ms |
| Dense text | 2,639 ms | 1,190 ms | 2,643 ms | 3,045 ms |
| Replacement winner | 2,325 ms | 1,214 ms | 2,329 ms | 2,989 ms |

All winning requests completed on the requested voice, and each burst
cancelled its four older dispatches. The two comparisons had separately
measured baselines. The sample medians use the midpoint of the two middle
observations. [Individual speech timings](data/2026-12-12-kitten-chunks/speech.csv)

## Stop during synthesis

After one warm-up, the probe submitted a 20-word request. It waited for the
server's synthesis-start record, waited another 100 ms, sent Stop and
immediately requested “Next line” on the same voice. Each old request
cancelled before its first source event. Each replacement completed.

| Configuration | Stop to old terminal, median | Fresh submission to first source, median | Fresh source range |
| --- | ---: | ---: | ---: |
| Kitten, both limits 30 | 0.76 ms | 1,441 ms | 1,286–1,567 ms |
| Kitten, eight-word helper | 0.90 ms | 1,346 ms | 1,202–1,578 ms |
| Kitten, eight-word host | 0.81 ms | 1,390 ms | 1,248–1,574 ms |
| Piper, 30-word host | 1.16 ms | 1,172 ms | 969–1,285 ms |

The table covers eight trials per configuration. Two additional trials per
configuration checked process lifecycle diagnostics. All eight recorded the
helper missing its cancellation deadline and restarting for fresh speech.
The Kitten trace reported a 250 ms cancellation grace period. The sample
sizes support a local comparison. Physical stop-to-silence, audible onset
and intelligibility at sustained high rates require listening.
[Individual interruption timings and restart observations](data/2026-12-12-kitten-chunks/interruption.csv)

## Word positions

The probe placed one semantic action on every word of “café 42 files then
read the next line and check 42 more”. All three Kitten configurations
reported word-boundary resolution and reached the actions on the expected
UTF-8 byte spans, in order. The two numbers began at bytes 6 and 49, on
opposite sides of an eight-word split. The probe also checked that the
emitted utterances covered the source text and used the selected Kitten voice.

## Reproduction

The optimized x86-64 Linux server came from `make build` on Omnivox
`f899999f` using Rust 1.97.1. The machine ran WSL2 kernel
`6.18.58.1-microsoft-standard-WSL2` on a Core Ultra 9 185H. Each run used
one server on logical CPUs 0–7, null output, default speech settings and the same
monotonic client clock. Kitten used the English Nano 0.8 INT8 model,
speaker 0 and two inference threads. Piper used
the published Linux 1.19.0-pre.5 companion and Kristin medium model used in
the earlier experiment. [Build and model hashes](data/2026-12-12-kitten-chunks/provenance.json)

Use the Kitten experiment's build instructions from
`git show 043b4239:tools/kitten_markers/README.md`. Prepare three private
Omnivox configuration directories with that helper registration. For the
helper-only trial, use `helper.py` from `a8c9cdc4` with its sibling Python
modules. The single change sets the inference cap to eight. For the host
trial, use the stock helper and create `config.json` with the following
contents. Use an empty configuration directory for Piper and set
`OMNIVOX_PIPER_HELPER`, `OMNIVOX_PIPER_MODEL` and `OMNIVOX_PIPER_ESPEAK_DATA`
to the companion executable, Kristin model and companion eSpeak data.

```json
{"schema": 2, "speech": {"max_chunk_words": 8}}
```

From the server checkout, select each configuration with
`OMNIVOX_CONFIG_DIR`. Set `server` to the optimized executable. Set
`engine` and `voice` to `kitten` and `expr-voice-2-m`, or to `piper` and
`piper:en_US-kristin-medium`. Give each run its own output path.

```sh
taskset -c 0-7 python3 tools/benchmark_server.py "$server" \
  --engine "$engine" --expected-engine-id "$engine" --voice-id "$voice" \
  --null-audio --mode warm --case word --case dense --case replacement \
  --warmups 1 --iterations 2 --json-output "$result"
probe=docs/benchmarks/data/2026-12-12-kitten-chunks/probe.py
taskset -c 0-7 python3 "$probe" "$server" "$engine" "$voice" --trials 2
# Run for each Kitten configuration.
taskset -c 0-7 python3 "$probe" "$server" kitten expr-voice-2-m --markers
```

The helper comparison rotated the three configurations through three blocks.
Each fresh server ran one warm-up and two measured trials per workload.
The host comparison reversed the order of its two configurations in a second
block, with three measured trials per workload in each. The interruption
comparison rotated four configurations through four blocks with two trials
per configuration. The additional restart checks ran separately. All measured
trials are included. [Interruption and word-position probe](data/2026-12-12-kitten-chunks/probe.py)
