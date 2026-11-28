# Windows output stream recovery checks

WASAPI can stop consuming audio while Windows still lists the selected endpoint.
The worker now handles a fatal CPAL callback on the individual stream and uses
the existing output owner to reopen the selected destination.

## Windows results

| Check | Observation |
| --- | --- |
| Injected stream failure with an available explicit endpoint | Interrupted playback was cancelled. The owner reopened the same ID and the replacement queue played only fresh samples. |
| Stream failed while preparing a live device change | Apply was rejected and the working route retained its queued audio. |
| Callback with a full event queue | The failure flag survived queue saturation. Underrun and scheduling notifications left the stream healthy. |
| Native endpoint with silent PCM | The owner reopened the real Windows endpoint after an injected endpoint notification, cancelled old playback and completed fresh playback. The native identity and live selection test also passed. |

The first three checks use injected failures. The native tests used a real output
with zero-valued samples. Physical unplug/reconnect, Bluetooth profile changes,
and listening during recovery remain open.

## Reproduction

The base commit is `4a56cdb6924ccfc0905bc00988ad11abcb5e3ecd`.
The tested Windows executable has SHA-256
`5e442c13c1bbc73690d0b5072c5e435861b2a7193adfa5b14227b74854d1415e`.
The [Windows check archive](data/2026-11-21-windows-stream-recovery/windows-checks.tar.gz)
contains the audio source patch, build log and test outputs. The integration
copy uses a placeholder home directory and omits archive account names.

Build with `cargo +1.97.1 test --locked -p omnivox-audio --lib --target x86_64-pc-windows-gnu --no-run`.
Run the resulting Windows executable through WSL interop with the repository as
the working directory. Use `--test-threads=1` for the regular suite and
`device::windows::tests:: --ignored --test-threads=1 --nocapture` for the two
real-output checks. Both runs passed, with 165 and two tests respectively.

The first invocation used a Windows temporary directory as its working
directory. One loader test could not resolve its compile-time WSL fixture path.
Running the identical binary from the repository resolved the fixture.
