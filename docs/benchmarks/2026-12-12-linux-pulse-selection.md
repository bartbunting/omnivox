# Linux PulseAudio selection and recovery

Two local eSpeak workers ran under WSL2 with the native PulseAudio backend.
An isolated PulseAudio 17 server exposed two null sinks named `reading` and
`alerts`. Both had the same friendly description. The test selected by ID.

| Operation | Observation |
| --- | --- |
| Start both workers and apply `pulse:alerts` to notifications | The PulseAudio sink-input list showed all three streams for each process on its selected sink. Both workers completed tracked speech. |
| Change the server default to alerts and back | The reading worker followed the default. The explicitly selected worker stayed on alerts. |
| Unload the alerts sink after notification playback starts | The active request stopped. The notification streams did not move to reading. Reading completed a fresh request. |
| Restore the same sink name | The existing notification worker reconnected all three streams and completed fresh speech. |
| Select, Apply and Save in Emacsvox | Browsing left both routes intact. Apply moved notifications. Save wrote the choice to a temporary Customize file. A fresh Emacs process restored it for notifications and kept reading on the server default. |

To repeat, launch a private PulseAudio server with two `module-null-sink`
instances and select its socket with `PULSE_SERVER`. Start two workers with
`--audio-output pulse --engine espeak`. Discover the sink IDs, apply one to
the second worker and compare each worker's PID in `pactl -f json list sink-inputs`.
Switch the default with `pactl set-default-sink`. Unload and reload the
second sink's module while reading the tracked playback responses. The
[device contract](../protocols/audio-devices.md) defines the requests.

The WSLg server exposed one virtual sink. The locked Linux workspace suite
passed 1,269 tests with two ignored, and workspace Clippy passed. The audio
crate passed cross-target Clippy for both Mac architectures and Windows x64.
The fully staged Windows development runtime passed its live checks. Native
Windows executed 165 audio unit tests, 31 integration tests and the two
hardware-gated WASAPI tests.

These checks measured routing and source completion. Physical listening
and native Mac headset recovery require the respective devices.
