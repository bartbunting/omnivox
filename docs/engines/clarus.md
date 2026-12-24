# Clarus

Omnivox 1.20 includes Clarus, a multilingual formant synthesiser, with all
15 language packs. You can use it without installing a speech runtime or
changing your default engine. Keep the [licences and data notices](../LICENSING.md#clarus-integration)
in the `clarus/` directory.

## Try a voice

Try the first US English voice. On Windows, run `.\omnivox.exe` from the
extracted directory in PowerShell.

```sh
omnivox --engine clarus --voice en-us:adult-male-1 --check
```

To compare British English at a faster rate, write a WAV file.

```sh
omnivox --engine clarus --rate 0.8 \
  --dump-wav en-gb:adult-female-1 clarus.wav "Please read the next line."
```

Use `omnivox --engine clarus --list-voices` to find another
voice. Each ID combines a language tag and a preset. Eight presets in
15 language packs give 120 choices. The packs cover US and British English,
German, Spanish from Spain and Mexico, French from France and Canada,
Italian, Polish, Japanese, Finnish, Brazilian Portuguese, Korean and
Mandarin Chinese for mainland China and Taiwan. Listing voices uses the
catalogue for the pinned build. By default, the helper loads each dictionary the
first time it speaks that language.

For mixed text, put a second voice in your saved choices. For example, put
a Japanese voice after US English to read Japanese names in an English
sentence. Desktop Omnivox tries the next choice for letters the first pack
would skip, then returns to English. If you need a specific reading for
shared Chinese and Japanese characters, [choose a reading language](../protocols/presentation-timeline.md#reading-language-version-8).

You can change rate, pitch, pitch range and volume. US English Adult Male 1
follows the [Eloquence reference](../rate-audits/README.md#clarus)
within 2% at the measured rates through `1.5`. For faster reading, try the
controls below.

## Native voice controls

In Emacsvox, edit a voice choice that names Clarus. Open **Engine-specific
settings** with `e` and expand **Voice-Quality**. Press Return on a setting
to set a value. Use `P` to preview, `B` to compare with the original and
`d` to return to the engine default. The same controls work independently
for different voice choices. A new voice edit needs no engine restart.

- **Wideband audio** adds synthesised frequencies above 5.5 kHz using
  22,050 Hz mono output. Leave it off for the original 11,025 Hz sound.
- **Consonant clarity** offers Natural, Crisp, Full and Auto. Auto uses
  Natural below rate 0.70, Crisp from 0.70 and Full from 0.95. These are
  experimental settings based on the requested Omnivox rate. Actual words
  per minute vary with text and language.
- **Head size** adjusts resonance. Higher values give a deeper sound
  without changing the pitch setting.
- **Roughness** controls how coarse the voice sounds.
- **Breathiness** controls how much breath noise the voice has.

The last three accept whole numbers from 0 to 100. Each preset has its
own starting values. Choose a value with Return before using the arrow
keys. Reset restores the preset, including after another style has spoken.
Zero is a real setting.

## Prepare one preferred language

To reduce the first-use delay, set the [helper arguments](../reference/engine-configuration.md#clarus)
to `["--preload", "en-US"]`, substituting your preferred language tag, and
restart Omnivox. Each helper unpacks that language in the background. The
first utterance can still wait if the language is loading. This does not
change the selected voice or make other packs load early. With no preload
setting, each language loads on first use.

## Build and verify

The helper streams [native mono audio](../protocols/helper.md) and timing
marks to the worker. The worker converts them to 44,100 Hz stereo for playback.
At the standard rate this sends one eighth as much PCM as sending stereo
playback audio. Wideband sends one quarter for the same duration.

The first build downloads the [pinned inputs](../../omnivox-clarus-helper/source-inputs.json)
and checks their SHA-256 digests. Zig 0.17.1 runs from `target/clarus-inputs/`.
The helper contains the compiled library and language packs. Playback needs
neither Zig nor a separate Clarus installation.

Use `make build` for an optimised server and helper in `target/release/`.
Run `python3 tools/verify_clarus.py target/release/omnivox` to check the
relocated installation, notices, clarity settings and eSpeak fallback.
`make install` copies the helper alongside your local installation.
Keep the complete `clarus/` directory beside the executable, including
the licences and notices. For helper-only work, run the following checks.

```sh
make build-clarus
python3 tools/build_clarus.py --check
cargo test --locked -p omnivox-clarus-helper
python3 tools/stress_helper.py target/release/clarus/omnivox-clarus-helper \
  --engine-id clarus --iterations 100 --require-streaming --cancel-every 5
```

`make prepare-clarus` prepares just the library and header for Cargo.
`make build-clarus-windows` cross-compiles the Windows x64 GNU helper from
Linux with the matching Rust target and MinGW tools.

The [helper decision](../adr/0022-bundled-clarus.md) describes how Omnivox
contains native failures.
