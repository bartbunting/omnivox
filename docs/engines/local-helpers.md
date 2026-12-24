# Try the bundled English voices

Omnivox 1.20 includes [Keynote Gold](#keynote-gold), [Klatter](#klatter)
and [Glottis TTS](#glottis-tts). Each runs in its own process. These
commands select a voice for one run and leave your usual voice unchanged.
On Windows, use `.\omnivox.exe` from the extracted directory in PowerShell.

```sh
omnivox --engine klatter --list-voices
omnivox --engine klatter --voice en-us --check
```

The list should include `en-us`. The second command speaks a test phrase.
Add `--audio-output null` to check synthesis silently. To compare engines,
see the [Windows and Linux response times](../benchmarks/2026-12-24-local-synths.md)
for short prompts, long passages and repeated Stop commands.

## Upgrade from a local build

Keep the `keynote/`, `klatter/` and `glottis/` directories beside the
server, including the [source and data notices](../LICENSING.md#english-helpers).
Existing voice choices keep their IDs. A valid registration in
[`helpers.d`](../reference/engine-configuration.md#english-helpers)
takes precedence for that engine, even if you disabled it. If the registered
program goes missing, run `omnivox --engine klatter --audio-output null --check`
with the affected engine ID. The error names the registration file. A disabled
registration also keeps the bundled copy disabled.

To switch to the bundled copy, move the corresponding JSON file outside
`helpers.d`. Check for any explicit program override in `config.json`.
Restart both Emacsvox speech workers. These voices remain outside automatic
voice matching unless you grant permission.

## Keynote Gold

Select engine `keynote` and voice `en-us` for the English 1995
BeSTspeech synthesiser. For the original speed and pitch, try this
command.

```sh
omnivox --engine keynote --voice en-us --rate 0.25 --check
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
  target/release/keynote/omnivox-keynote-helper ../bestspeech-c89/build/say2wav \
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
this command.

```sh
omnivox --engine glottis --voice female --rate 0.8 --check
```

Rate, average pitch, pitch range and volume apply to the chosen preset.
The [rate audit](../rate-audits/README.md#glottis-tts) found little
change above `0.92` because Glottis reaches its native fourfold limit.

Glottis produces 22,050 Hz mono audio. It identifies which speech segment
belongs to each requested word boundary. The helper waits for the first
sample of that segment to report its time. Text such as `[[voice 2]]`
cannot switch presets or insert extra timing marks.

## Check the build

From the Omnivox checkout, use a C compiler for Keynote and the
[pinned inputs](../../local-helpers/Cargo.toml) for Klatter and Glottis.
The [build script](../../tools/build_local_helpers.py) checks both the
BeSTspeech archive and the extracted C source.

```sh
make build
python3 -B tools/verify_local_helpers.py target/release/omnivox \
  --bundled-target "$(rustc --print host-tuple)"
```

This checks the four new helpers including Clarus. It tests the voice
inventory, synthesis, rate, timing, Stop, replacement and recovery using
null output. Use a device to judge the sound.

## Compare a separate build

For an independent test registration run `make local-helpers` on Linux
or `make local-helpers-windows` for Windows x64 GNU from WSL. Add
`LOCAL_SYNTHS=keynote` to build only Keynote. Each build writes a private
`helpers.d` under `target/local-helpers/<target>/` with absolute program
paths. Use that directory with `--config-dir`. For a Windows executable
launched from WSL, convert the directory with `wslpath -w`.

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
