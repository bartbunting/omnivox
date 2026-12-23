# Speech rate audits

## Keynote Gold

The [baseline](2026-12-23-keynote-before.json) used linear interpolation
between host and native duration settings `0 → 200`, `0.5 → 0` and
`1 → −80`. The [calibrated run](2026-12-23-keynote-after.json) uses
the same English BeSTspeech C89 build at `6c1ab44f` with its native pitch
and inflection. Both used the Linux x64 release profile. The baseline
used one repetition and the calibrated run used three.

The normal rate rose from 107.5 to 185.8 WPM. The largest difference from
[Eloquence](2026-09-03-eloquence-v1-reference.json) was under 0.5% at
the measured reference points through `0.6`. The extra `0.25` sample
checks native speed. At `0.7` the helper stops reducing durations at
`−80`. The fastest measured speed on this passage was 276.5 WPM.

| Build | Helper SHA-256 |
| --- | --- |
| Initial | `e494c13f39c538f4f55d1528bd637ebd481c6cdc65f67cec979258e8f04f6fff` |
| Calibrated | `8a34a41fa53e77bc9dff4c4f35d42be631bbe366cb5351a869cbe3b6f967b49f` |

After `make build` and `make local-helpers LOCAL_SYNTHS=keynote`, run
the following command from the checkout.

```sh
OMNIVOX_CONFIG_DIR="$PWD/target/local-helpers/$(rustc --print host-tuple)" \
  python3 tools/audit_speech_rates.py target/release/omnivox \
  --target keynote=en-us --rates 0,0.1,0.2,0.25,0.3,0.4,0.5,0.6,0.7,0.8,0.9,1,1.2,1.5,2 \
  --repetitions 3 --json-output target/rate-audit-keynote.json
```

## Klatter

The [baseline](2026-12-23-klatter-before.json) set Klatter's native target
to 187 WPM at the normal rate. The short passage ran at 117.4 WPM.
The [calibrated run](2026-12-23-klatter-after.json) measured 186.5 WPM.
The largest difference from [Eloquence](2026-09-03-eloquence-v1-reference.json)
was under 0.14% at the measured rates through `1.5`. At `2.0`, Klatter
reached 2,025 WPM against 2,242 for Eloquence. The measurements describe
duration. Listening at these speeds still needs assessment.

Both Linux x64 builds used the release profile and Klatter `7142b0b6`.
The reports identify the corpus, server and samples for each run. The
first used one repetition and the second used three.

| Build | Helper SHA-256 |
| --- | --- |
| Initial | `cf5726af0b4ffd03a9aaf88ea7ec2cd8950e71cc3f8f82af37b02594f3e49145` |
| Calibrated | `99378c15e82e052448ac95cfa6854862111758f0195692efe52c1da9116cd2f9` |

After `make build` and `make local-helpers LOCAL_SYNTHS=klatter`, run
the following command from the checkout.

```sh
OMNIVOX_CONFIG_DIR="$PWD/target/local-helpers/$(rustc --print host-tuple)" \
  python3 tools/audit_speech_rates.py target/release/omnivox \
  --target klatter=en-us --rates 0,0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8,0.9,1,1.2,1.5,2 \
  --repetitions 3 --json-output target/rate-audit-klatter.json
```

## Glottis TTS

The Linux x64 release helper used Glottis `5ff823f8` and voice `male`.
The one-run [baseline](2026-12-23-glottis-before.json) used twice the
host rate, clamped to `0.5`–`4`. At the normal setting, the short
passage ran at 113.3 WPM. The three-run [calibration](2026-12-23-glottis-after.json)
measured 186.4 WPM. It stayed within 0.16% of the
[Eloquence reference](2026-09-03-eloquence-v1-reference.json) at the
measured points through `0.9`. At `0.92` the native rate reaches its
maximum. This passage then runs at about 453 WPM.

| Build | Helper SHA-256 |
| --- | --- |
| Initial | `ad2de4af9cedf60d4295c944a0c1fb8c43ad10674f464fe85ec13f407f12257d` |
| Calibrated | `f7ab45ff1f7c6463b0b195408f85fd631eebd50f267f2ed8efd8cd794a0c8fca` |

After `make build` and `make local-helpers LOCAL_SYNTHS=glottis`, run
the following command from the checkout.

```sh
OMNIVOX_CONFIG_DIR="$PWD/target/local-helpers/$(rustc --print host-tuple)" \
  python3 tools/audit_speech_rates.py target/release/omnivox \
  --target glottis=male --rates 0,0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8,0.9,0.92,1,1.2,1.5,2 \
  --repetitions 3 --json-output target/rate-audit-glottis.json
```

## Clarus

The [baseline](2026-12-23-clarus-before.json) uses one repetition with
the initial linear mapping `20 + 110 × rate`. The [calibrated run](2026-12-23-clarus-after.json)
uses three repetitions. Both use the same standard 22-word passage as
the [Eloquence reference](2026-09-03-eloquence-v1-reference.json).
The Linux x64 helper used the [pinned inputs](../../omnivox-clarus-helper/source-inputs.json)
and natural clarity. The reports identify the server executable. The
helper SHA-256 digests are recorded separately.

| Build | Helper SHA-256 |
| --- | --- |
| Initial debug | `8a51d492d6378b78eb2d2f49dc2608156c0fa947cd9dbdd9e664ba89945df81d` |
| Calibrated release profile | `bccb1a7eac1500796d4bc36de7b2e21b8404da3f52f410761e8b347c65a53a87` |

After deferring dictionary loading, the release profile helper with SHA-256
`dfc8045db4fcaaa91e4e7ad2a3d768fdeba44bd5e32f54ab0d7b910d874a7baa`
reproduced every recorded duration in the calibrated run.

After `make build`, reproduce the calibrated run with the following command.

```sh
python3 tools/audit_speech_rates.py target/release/omnivox \
  --target clarus=en-us:adult-male-1 \
  --rates 0,0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8,0.9,1,1.2,1.5,2 \
  --repetitions 3 --json-output target/rate-audit-clarus.json
```

At host rate `0.1`, calibration reduced the difference from 3.8% to 0.2%.
The largest difference through `1.5` was 1.95% or less. At `2.0`, the native
maximum yielded 1,703 WPM against 2,242 for Eloquence. These figures describe
the duration of this passage. They do not measure intelligibility.

## Retained TGSpeechBox rate audit

These reports support the TGSpeechBox calibration accepted in ADR 0002. All
three use the standard 22-word English corpus from `tools/audit_speech_rates.py`
and canonical post-pipeline WAV duration.

- `2026-09-03-tgspeechbox-before.json` is the one-repetition baseline from the
  provisional exponential mapping at pinned TGSpeechBox `v-310@f5ec247`.
- `2026-09-03-eloquence-v1-reference.json` is the matching one-repetition
  Windows Eloquence `v1` target curve.
- `2026-09-03-tgspeechbox-after.json` is the three-repetition acceptance from
  the calibrated Adam `en-us` table at the default 44.1 kHz native rate.

The baseline and acceptance covered host rates
`0,0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8,0.9,1,1.2,1.5,2`. The acceptance command
was:

```sh
python3 tools/audit_speech_rates.py target/release/omnivox \
  --target tgspeechbox=en-us/adam \
  --rates 0,0.1,0.2,0.3,0.4,0.5,0.6,0.7,0.8,0.9,1,1.2,1.5,2 \
  --repetitions 3 \
  --json-output target/rate-audit-tgspeechbox-after.json
```

The calibrated result differs from Eloquence by at most 0.05% through host
rate `1.0`. At `1.2`, TGSpeechBox reaches its measured `4x` ceiling of 690.944
WPM and remains there through host rate `2.0`.
