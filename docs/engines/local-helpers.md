# Try a local English synthesiser

You can try [Keynote Gold](#keynote-gold), [Klatter](#klatter) and
[Glottis TTS](#glottis-tts) without changing your usual voice.
The build creates a private configuration
directory and a separate executable for each engine. Omnivox discovers
the helpers when you select that directory. Standard builds and release
archives omit them. See the [source and data notices](../LICENSING.md#local-english-helpers).

To compare the engines before listening, see the
[Windows and Linux response times](../benchmarks/2026-12-24-local-synths.md).
The tests cover short prompts, long passages and repeated Stop commands.

## On Linux

Run these commands from the Omnivox checkout. The first helper build
downloads the [pinned Rust inputs](../../local-helpers/Cargo.toml).
For Keynote you also need a C compiler. The [build script](../../tools/build_local_helpers.py)
checks the BeSTspeech archive and extracted C source against pinned
checksums. Keep that helper local while the rights to the original
speech tables are unresolved.

```sh
make build
make local-helpers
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
make local-helpers-windows
root="$PWD/target/local-helpers/x86_64-pc-windows-gnu"
"$server" --config-dir "$(wslpath -w "$root")" --engine klatter --voice en-us --check
```

## Keep a helper available

To build just one helper, add `LOCAL_SYNTHS=keynote`, `LOCAL_SYNTHS=klatter`
or `LOCAL_SYNTHS=glottis` to either make command. Each build writes an
absolute program path into `helpers.d` under its
own platform directory. Rebuilding one helper leaves the others in place.
If a helper is missing, check the platform and rebuild after moving the
checkout. Use `--engine` for an exact diagnostic.

To add one helper to [your usual configuration](../guides/configuration.md#local-engine-configuration),
copy its JSON file into that configuration's `helpers.d` directory.
Check the executable path first. Keep the executable in place. Restart
both Emacsvox speech workers and choose the voice explicitly. To undo
the change, remove the registration you added and restart both workers.
The helper stays outside automatic voice matching by default.

## Keynote Gold

Select engine `keynote` and voice `en-us` for the English 1995
BeSTspeech synthesiser. For the original speed and pitch, try this
command on Linux after the build.

```sh
target/release/omnivox --config-dir "$root" --engine keynote --voice en-us --rate 0.25 --check
```

At `0.5`, the [rate audit](../rate-audits/README.md#keynote-gold)
measured 186 WPM. The helper reaches its fastest setting at `0.7`.
You can also adjust average pitch, pitch range and volume.

The helper streams 11,025 Hz mono audio. Stop interrupts the stream.
Requested marks use native indexes at word boundaries. The engine counts
each index when planning a phrase, so a mark near a long number or
unusual punctuation can affect phrasing. It receives plain English text
with common accents folded to ASCII. A literal `~` becomes the word
“tilde”. Text cannot issue BeSTspeech commands.

### Compare Keynote with OpenBST

The [comparison](../../tools/verify_keynote.py) checks the helper's
native samples against the upstream C example. On Linux, build `say2wav`
from [BeSTspeech C89 at 6c1ab44f](https://github.com/joshknnd1982/bestspeech-c89/tree/6c1ab44fb85969ba4eff3f3e706ecb84c2c0c1bc)
with `make`. The optional [OpenBST comparison at a151e78f](https://github.com/Mudb0y/openbst/tree/a151e78f66009bc74367974d14476061f3552346)
uses `bstspeak` from its own `make` build. With both checkouts beside
Omnivox, run this command from the Omnivox directory.

```sh
python3 -B tools/verify_keynote.py \
  "$root/omnivox-keynote-helper" ../bestspeech-c89/build/say2wav \
  --openbst ../openbst/build/bstspeak
```

Omit the final option to check Keynote alone. For Windows, substitute
the WSL path to `omnivox-keynote-helper.exe`. The two reference programs
still run on Linux. At `0.25` and `0.5` all 12 passages matched the C
example sample for sample on both platforms.

With `--openbst`, each line gives the case number, both sample counts,
equality and both SHA-256 digests. OpenBST's 1995 build matched nine of
the 12 original-speed passages. The question in case 6 differed by 23
samples. Cases 8 and 9, a time and phone number, returned no samples from
OpenBST. These results apply to this build and these inputs. Listen to
the text to judge pronunciation. OpenBST exposes pitch, top, level, voice
and rate, while the C89 interface also delivers progressive audio and
index callbacks.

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

## Glottis TTS

Select engine `glottis`. Voice `male` is the default. In upstream
order the other choices are `large-head`, `female`, `child`, `giant`,
`tiny-head`, `pulled-apart` and `shaky`. To try the third preset, run
this command after the Linux build.

```sh
target/release/omnivox --config-dir "$root" --engine glottis --voice female --rate 0.8 --check
```

Rate, average pitch, pitch range and volume apply to the chosen preset.
The [rate audit](../rate-audits/README.md#glottis-tts) found little
change above `0.92` because Glottis reaches its native fourfold limit.

Glottis produces 22,050 Hz mono audio. It identifies which speech segment
belongs to each requested word boundary. The helper waits for the first
sample of that segment to report its time. Text such as `[[voice 2]]`
cannot switch presets or insert extra timing marks.

## Check the build

```sh
make check-local-helpers
python3 -B tools/verify_local_helpers.py target/release/omnivox
```

The first command runs Rust tests and Clippy and stages the native build.
After a Windows build, you can give the second command the WSL path to
`omnivox.exe`. It checks the helper protocol, each advertised voice,
recordings, timing requests, Stop and the next word on null output.
Limit that check to one helper with `--engine keynote`, `--engine klatter`
or `--engine glottis`. Listening still requires a device.
