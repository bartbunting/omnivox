# Omnivox failure diagnostics

If Emacs goes silent, run `omnivox --check` from a terminal using the same
executable as Emacs. On Windows, use `.\omnivox.exe --check` from the archive
directory. Read the engine, synthesis and audio results. With device output,
listen for both the tone and the speech. If the check reports a failure,
the first failed stage helps locate it.

To check synthesis without opening an output device, run
`omnivox --engine espeak --audio-output null --check`. A successful result
shows that the bundled engine generated audio and Omnivox processed it.
If device output is silent, check the selected output and its volume. If
terminal speech works but Emacs is silent, check which executable and output
the client launched. For an intermittent failure, [collect the session
logs](#collecting-a-diagnostic-bundle) before restarting speech.

The Emacsvox WSL launcher writes each Omnivox session under
`$XDG_STATE_HOME/emacsvox/omnivox`, or
`~/.local/state/emacsvox/omnivox` when `XDG_STATE_HOME` is unset. A session
normally spans bounded files named `omnivox-...-partNNNNNN.log`; if the log
filter is unavailable, the launcher falls back to one unnumbered session log.
Set the launcher-only `OMNIVOX_LOG_DIRECTORY` variable to use a different Linux
directory. The launcher creates the directory with mode `0700` where possible
and log parts with mode `0600`.

Each part defaults to an approximate 16 MiB limit. Closed parts are retained
within both a 16-file and 256 MiB aggregate limit. Configure those values with
`OMNIVOX_LOG_MAX_FILE_BYTES`, `OMNIVOX_LOG_RETAINED_FILES`, and
`OMNIVOX_LOG_RETAINED_BYTES`; see [configuration.md](configuration.md) for exact
semantics. The active part of each live session is protected from pruning.

The log correlates launcher/session identity and server events using UTC
timestamps, helper request IDs, logical and physical voices, text byte counts,
frame and marker counts, elapsed time, fallback decisions, recovery probes,
native-call boundaries, and panic backtraces where those fields apply. It does
not record synthesized text by default. Set
`OMNIVOX_LOG_SYNTHESIS_TEXT=1` before launching Emacsvox to add an escaped
`synthesis_text` field for every routed engine attempt. The server emits a
startup warning whenever this sensitive mode is active. Ordinary Omnivox
logging remains at info level because existing debug messages can contain
protocol text.

When reproducing a problem with synthesis-text logging enabled, use sample
text you can share. The local log can contain anything Emacs sends for speech,
including messages or passwords. Unset `OMNIVOX_LOG_SYNTHESIS_TEXT` and restart
the speech worker when you finish. The collector removes synthesis-text records
and records process names and IDs. Review the resulting archive before sharing
it, since paths and native error messages can still identify you.

## Latency and lifecycle records

The normal info-level log records monotonic elapsed microseconds for each
speech request. Tracked and marker-aware requests use their dispatch ID as
`request_identifier`; preview requests use their control request ID. Events
inside the `speech_request` tracing span inherit that identifier, request kind,
stop epoch, and the submitted protocol generation when the request is a
structured timeline.

The lifecycle is reported at these boundaries:

| `lifecycle_stage` | Meaning |
|---|---|
| `protocol_admitted` | The bounded synthesis queue accepted the request. |
| `worker_started` | The synthesis worker dequeued it; `queue_wait_us` measures time since admission. |
| `synthesis_started` | One engine attempt began. A fallback retry produces another attempt record. |
| `synthesis_completed` or `synthesis_failed` | That engine attempt ended; `synthesis_elapsed_us` covers the native or helper call and result validation. |
| `worker_finished` | Request processing finished; the record includes time since admission and, when audio was accepted, `admission_to_audio_queued_us`. |
| `playback_terminal` | All tracked mixer sources completed or were cancelled. It summarizes `admission_to_mixer_source_us` for the first consumed speech source and total `admission_to_terminal_us`. |
| `request_retired` or `request_rejected` | Work ended before the synthesis worker could complete it. |

These durations come from one monotonic clock inside Omnivox and can therefore
be compared safely even when Emacs runs in WSL and Omnivox runs as a native
Windows process. Match them with Emacsvox's opt-in aural diagnostic records by
dispatch ID. The first mixer-source measurement is not physical acoustic
onset: operating-system, device, and hardware buffers can add latency after
the mixer requests its first sample.

### macOS buffer capture

Each macOS synthesis call also emits one info-level
`lifecycle_stage="macos_buffer_capture"` record in the same `speech_request`
span. The record contains no spoken text and is emitted after the native call
returns, including when it returns no audio. No extra logging switch or
benchmark option is required. Keep the Omnivox server logs alongside the
benchmark JSON; these native timings are not added to the client JSON.

The following offsets are monotonic microseconds **from entry into the native
bridge**, not from protocol admission or the surrounding Rust synthesis call:

| Field | Meaning |
|---|---|
| `queue_wait_us` | Bridge entry to execution on the serial synthesis queue, including argument preparation. |
| `write_started_us` | About to call Apple's `writeUtterance:toBufferCallback:` after voice selection and utterance setup. |
| `first_buffer_us`, `last_buffer_us` | Arrival of the first and last nonempty float PCM buffers accepted by the bridge. |
| `completion_signal_us` | First explicit completion or failure observed by the native capture. |
| `capture_completed_us` | The serial native capture owner acknowledges retirement. |
| `bridge_elapsed_us` | Elapsed native-request lifetime when Rust records the final timing snapshot. |

Unobserved callback offsets appear as `None`, never as zero latency.
`buffers_received` counts accepted nonempty PCM buffers. `completion_reason`
identifies the exit path: `empty_buffer` or `delegate_finished` for explicit
completion; `cancelled`, `deadline`, `invalid_pcm`, `native_exception`,
`voice_missing` or `pcm_limit` for failure. A 30-second lack of queue/native
progress is a failure, including a stalled consumer. The old
`inactivity_timeout` reason occurs only in historical buffered builds: current
capture never treats a 200 ms gap as completion. These identify how capture
ended, not successful playback; consult the surrounding synthesis and playback
records for outcome.

Two derived durations help assess streaming: `first_buffer_to_return_us` is
the time from the first accepted buffer to the final timing snapshot, and
`last_buffer_to_completion_us` isolates the wait after the last accepted buffer.
Records with `streaming=true` overlap native generation, Rust conversion and
downstream consumption. Their first-buffer-to-return duration is therefore
neither a playback wait nor a promised speedup. Initial silence, conversion,
playback scheduling and device buffering still matter. Compare actual source
start with native completion to establish progressive delivery; neither is
physical acoustic onset.

### Server benchmarks

The manual [macOS Speech Timings workflow](../../.github/workflows/README.md#manual-macos-timing-comparison)
compares a baseline and candidate on the same hosted Apple Silicon Mac, using
null output and retaining the native buffer logs alongside raw benchmark
reports. It provides software timing evidence before a tester's listening check.

Use `tools/benchmark_server.py` to collect repeatable client-observed cold and
warm distributions through the public server protocol. Cold samples start a
fresh process; warm samples reuse one process after configurable warmups. The
default cases cover a character, word, ordinary line, dense semantic-action
timeline, multipart timeline, and rapid keyed replacement. Each summary uses
nearest-rank p50, p95, and p99 values and the optional JSON report retains every
raw monotonic sample, actual engine ID, and exact physical voice when reported:

```sh
python3 tools/benchmark_server.py ../emacsvox/servers/omnivox \
  --engine flite --expected-engine-id flite \
  --mode warm --iterations 10 --warmups 2 --null-audio \
  --provenance ../emacsvox/servers/omnivox-bin/current/PROVENANCE \
  --json-output /path/to/private/flite-latency.json
```

Select individual workloads by repeating `--case`. The `multipart` workload
deliberately fragments a short presentation, so it measures assembly without
turning playback duration into a large-text benchmark. The replacement result
reports the slowest stale-dispatch terminal cancellation in each burst as well
as the winning dispatch's onset. These remain playback-source observations,
not microphone or physical audible-onset measurements.

`--null-audio` starts the server with `--audio-output null`. Generated PCM still
passes through the normal pipeline and source wrappers, so source-start markers,
semantic cues, overlays, cancellation, and tracked completion remain exercised,
but buffers are consumed faster than real time and no audio device is opened.
Use it for synthesis and transport comparisons and keep its evidence labelled
as null output. It cannot reveal device latency, playback underruns, audible
artifacts, or acoustic onset; retain a small device-output smoke run for those.

For rate normalization work, use `tools/audit_speech_rates.py` rather than
timing playback by hand. It drives exact diagnostic engines through raw WAV
synthesis, reports repeated raw and canonical duration plus WPM samples, and
can write a privacy-conscious JSON record containing a corpus hash rather than
its text. Each sample currently uses a fresh one-shot process; that makes a
sweep slower but does not enter the WAV-duration measurement. See
[rate-calibration.md](../reference/rate-calibration.md) for the calibration policy and
reference voices.

Keep engines for different languages in separate runs. Direct Windows
executables under WSL need `--windows-output-paths`; a work directory below
`/mnt/c` avoids depending on Windows access to the WSL network filesystem.

Windows Eloquence and DECtalk can be selected initially with `--engine ENGINE`
when their helper and user runtime are installed. Use
`--preferred-engine-id ENGINE` as well when the test specifically needs to
exercise public routing-policy replacement after negotiation. Keep
`--expected-engine-id ENGINE` so any fallback fails the run instead of entering
the measured distribution.

Use `--voice-id ID` together with `--expected-engine-id ENGINE` to register a
strict exact route and reject a different or unreported physical voice. RuTTS
measurements should use its lossless Russian workload profile and select each
built-in voice explicitly:

```sh
python3 tools/benchmark_server.py ../emacsvox/servers/omnivox \
  --engine rutts --expected-engine-id rutts --voice-id female \
  --text-profile rutts-ru --mode both --iterations 20 --warmups 2 \
  --json-output /path/to/private/rutts-female-latency.json
```

Use `tools/benchmark_suite.py PLAN NEW_OUTPUT_DIRECTORY` for comparisons across
engines or repeated runs. The bounded plan records a random seed and exact
routes; the suite index preserves the shuffled order and SHA-256 of every raw
report. The output directory must not already exist, preventing accidental
replacement of earlier evidence. See the [developer tool reference](../../tools/README.md)
for the plan shape.

Use `tools/stress_server.py` to repeat domain-scoped replacement with
interleaved ordered and urgent work. It periodically issues a hard stop and
then verifies recovery. Every dispatch must produce exactly one expected
terminal status; marker sequences must be contiguous; completed survivors must
reach their mixer-source and semantic callbacks; and no marker or callback may
arrive after terminal history:

```sh
python3 tools/stress_server.py ../emacsvox/servers/omnivox \
  --engine flite --expected-engine-id flite \
  --iterations 25 --stop-every 5 \
  --provenance ../emacsvox/servers/omnivox-bin/current/PROVENANCE \
  --json-output /path/to/private/flite-stress.json
```

Helper fault injection is opt-in. The tool snapshots processes before starting
its dedicated server and refuses to act unless it resolves exactly one new
helper with the requested executable name beneath that server. It kills only
that PID, verifies the explicitly configured fallback, requests an engine
recovery probe, and requires a later dispatch to return to the recovered
engine. Dispatch mode first submits a bounded long request, kills the resolved
helper while that dispatch is outstanding, hard-stops it, and verifies its
exactly-once cancellation before a separate fallback probe. For the staged
Windows Flite runtime:

```sh
python3 tools/stress_server.py ../emacsvox/servers/omnivox \
  --engine flite --expected-engine-id flite --iterations 5 \
  --fault-helper-process omnivox-flite-helper.exe \
  --fault-engine-id flite --fallback-engine-id espeak \
  --fault-mode dispatch --fault-count 3
```

Use `--fault-mode idle` for the original kill-before-dispatch behavior.
Repeated cycles re-resolve the current helper; `--fault-count` is bounded from
1 through 100. A dispatch-mode `--fault-delay-ms` is optional and capped at
five seconds.

Schema-v2 stress reports preserve completed dispatches' physical voices. Use
`--voice-id ID` with `--expected-engine-id ENGINE` for strict voice testing,
`--preferred-engine-id ENGINE` for registered-only Windows helpers, and
`--text-profile rutts-ru` when exercising either RuTTS voice. A fault probe
records the fallback voice separately, then requires the recovered helper to
return to the requested exact voice. Dispatch-mode reports also preserve the
cancelled fault dispatch's timing, marker count, and physical voice when it had
already reached the mixer.

For a long server run, add `--resource-sample-every N`. From a WSL launcher,
also use `--resource-process-name omnivox.exe` so the tool resolves one new
native Windows root and follows only its descendants. Reports contain aggregate
and per-executable resource samples plus full-run and steady-state summaries;
they retain basenames and process IDs but omit executable paths. Resource
sampling is disabled by default because process inspection can perturb latency.

## Collecting a diagnostic bundle

If speech stops in an Emacsvox WSL session, collect evidence before restarting it:

```sh
cd /path/to/omnivox
tools/collect_diagnostics.sh
```

The command prints the generated archive path. It includes bounded excerpts
from logs written during the previous 24 hours, source and runtime versions,
relevant WSL and Windows process inventory, Windows Application events, and a
listing of available crash dumps. It does not include dump contents. Before
archiving, it removes synthesis-text records, replaces explicit checkout/log
paths and common user-home paths, records process names and IDs without command
lines, and reduces Git state to a dirty-file count. Runtime checksums retain
only file basenames. The archive is created with mode `0600`; inspect it before
sharing it because arbitrary native error messages can still contain private
data that no automatic filter recognizes.

Pass an output path as the first argument when `/tmp` is unsuitable:

```sh
tools/collect_diagnostics.sh /path/to/private/omnivox-diagnostics.tar.gz
```

If the sibling Emacsvox checkout is not at `../emacsvox`, point the collector
at it explicitly:

```sh
EMACSVOX_SOURCE_DIRECTORY=/path/to/emacsvox tools/collect_diagnostics.sh
```

## Native helper crashes

Managed exceptions and protocol failures appear in the session log. A native
failure inside `ECI.DLL` or `DECtalk.dll` can terminate the 32-bit helper
without running managed exception handlers. Windows Error Reporting can retain
a full dump for that case.

First obtain the script's Windows path from the Omnivox checkout in WSL:

```sh
cd /path/to/omnivox
wslpath -w "$PWD/tools/configure_windows_crash_dumps.ps1"
```

Then start PowerShell with **Run as administrator**, paste the printed path at
the prompt below, and run the script:

```powershell
$script = Read-Host "Windows path to configure_windows_crash_dumps.ps1"
& $script
```

The script keeps at most five dumps per helper in
`%LOCALAPPDATA%\Emacsvox\Omnivox\dumps`. Add `-IncludeServer` to cover the
64-bit Rust process too. Preview registry changes with `-WhatIf`.

Full dumps can contain spoken text, voice settings, paths, and unrelated
process memory. Keep them private. After reproducing the failure, disable the
per-application policy with:

```powershell
& $script -Disable
```

Pass `-IncludeServer` during removal if it was supplied during setup. Windows
requires administrator privileges and `HKEY_LOCAL_MACHINE` configuration for
WER LocalDumps; per-process settings override global settings. See Microsoft’s
[WER settings documentation](https://learn.microsoft.com/en-us/windows/win32/wer/wer-settings).

If administrator access is unavailable, skip LocalDumps. The ordinary session
log and `tools/collect_diagnostics.sh` still capture the request, native-call
boundary, helper exit or forced termination, fallback, recovery, process list,
and available Windows Application events. That is normally enough to identify
whether the Rust server, its helper transport, or a native engine failed; only
native stack and memory inspection require a dump.

## Expected failure behaviour

Helper transport failures invalidate the child, open the engine circuit, and
retry the same chunk through the configured fallback route. This includes
ordinary speech without a named logical voice. A retryable native synthesis
failure also retires the helper so a potentially damaged Eloquence or DECtalk
session is never reused.

If a helper does not finish a requested cancellation within 250 milliseconds,
Omnivox terminates it so the synthesis worker cannot remain blocked behind a
native call. Cancellation belongs to the superseded request and does not by
itself make the engine unhealthy. A cooperative progressive helper drains and
discards the cancelled response, then remains loaded for the next live request;
the log records `Draining cancelled progressive TTS helper response`. A helper
that exceeds the deadline is reaped, and the next request negotiates a fresh
process. A genuine runtime failure still uses the circuit breaker; after
cooldown, one request reconnects the helper and acts as a recovery probe. Voice
identifiers reported by eSpeak are matched case-insensitively against its
inventory so backend language-tag normalization cannot prevent fallback.

If the Rust synthesis worker itself panics, Omnivox writes a forced backtrace
and exits with status 70. Emacs retires that failed process and initializes a
replacement when speech is next requested, rather than leaving a live control
channel with a dead synthesis queue.
