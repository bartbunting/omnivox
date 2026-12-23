# Clarus

Clarus is a multilingual formant synthesiser. Local Omnivox builds include
the voices and the helper that speaks them. You can use Clarus without
installing a speech runtime or changing your default engine.
Public packages await [redistribution review](../LICENSING.md#clarus-integration).

## Try a voice

From the Omnivox checkout, build once and check US English.

```sh
make dev
target/debug/omnivox --engine clarus --voice en-us:adult-male-1 --check
```

To compare British English at a faster rate, write a WAV file.

```sh
target/debug/omnivox --engine clarus --rate 0.8 \
  --dump-wav en-gb:adult-female-1 clarus.wav "Please read the next line."
```

Use `target/debug/omnivox --engine clarus --list-voices` to find another
voice. Each ID combines a language tag and a preset. Eight presets in
15 language packs give 120 choices. The packs cover US and British English,
German, Spanish from Spain and Mexico, French from France and Canada,
Italian, Polish, Japanese, Finnish, Brazilian Portuguese, Korean and
Mandarin Chinese for mainland China and Taiwan. Listing voices uses the
catalogue for the pinned build. The helper loads each dictionary the first
time it speaks that language.

You can change rate, pitch, pitch range and volume. US English Adult Male 1
follows the [Eloquence reference](../rate-audits/README.md#clarus)
within 2% at the measured rates through `1.5`. If consonants are hard
to distinguish at speed, try [crisp or full clarity](../reference/engine-configuration.md#clarus).
Clarity applies to all Clarus voices until you change the setting and restart.

## Build and verify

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
contains native failures. OpenEVV uses a separate engine ID and runtime.
