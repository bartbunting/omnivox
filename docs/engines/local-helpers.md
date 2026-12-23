# Try a local English synthesiser

You can try Klatter without changing your usual voice. The build creates
a private configuration directory and a separate executable. Omnivox
discovers the helper when you select that directory. Standard builds and
release archives omit it. See the [source and data notices](../LICENSING.md#local-english-helpers).

## On Linux

Run these commands from the Omnivox checkout. The first helper build
downloads the [pinned inputs](../../local-helpers/Cargo.toml).

```sh
make build
make local-helpers LOCAL_SYNTHS=klatter
root="$PWD/target/local-helpers/$(rustc --print host-tuple)"
target/release/omnivox --config-dir "$root" --engine klatter --list-voices
target/release/omnivox --config-dir "$root" --engine klatter --voice en-us --check
```

The list should include `en-us`. With a working output device, the
diagnostic should speak and report Klatter as the engine. Add
`--audio-output null` to run the check silently. To return to your
usual configuration, omit `--config-dir` on the next launch.

## On Windows from WSL

Use the Windows x64 GNU Rust target and MinGW cross-compiler. Set
`server` to the WSL path of your Windows Omnivox executable. The server
needs a Windows path for its configuration directory.

```sh
make local-helpers-windows LOCAL_SYNTHS=klatter
root="$PWD/target/local-helpers/x86_64-pc-windows-gnu"
"$server" --config-dir "$(wslpath -w "$root")" --engine klatter --voice en-us --check
```

## Keep a helper available

Each build writes an absolute program path into `helpers.d` under its
own platform directory. Rebuilding one helper leaves the others in place.
If a helper is missing, check the platform and rebuild after moving the
checkout. Use `--engine` for an exact diagnostic.

To add one helper to [your usual configuration](../guides/configuration.md#local-engine-configuration),
copy its JSON file into that configuration's `helpers.d` directory.
Check the executable path first. Keep the executable in place. Restart
both Emacsvox speech workers and choose the voice explicitly. To undo
the change, remove the registration you added and restart both workers.
The helper stays outside automatic voice matching by default.

## Klatter

Select engine `klatter` and voice `en-us` for US English. Adjust rate,
average pitch, pitch range and volume. The [rate measurements](../rate-audits/README.md#klatter)
use the same short passage as Eloquence. Listen to longer text before
choosing a rate for everyday reading.

Klatter returns 22,050 Hz mono audio in blocks of up to 512 samples.
Stop interrupts text preparation and playback. Word positions use the
original UTF-8 text. When Klatter reads `$12.50` as several words, each
points back to the amount. Timing requests inside a word move to a
word boundary so that adding a mark preserves pronunciation.

## Check the build

```sh
make check-local-helpers LOCAL_SYNTHS=klatter
python3 -B tools/verify_local_helpers.py target/release/omnivox --engine klatter
```

The first command runs Rust tests and Clippy and stages the native build.
After a Windows build, you can give the second command the WSL path to
`omnivox.exe`. It checks the helper protocol, each advertised voice,
recordings, timing requests, Stop and the next word on null output.
Listening still requires a device.
