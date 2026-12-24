# Engine and speech configuration

Omnivox can run an independently installed speech helper without being rebuilt.
A helper manifest tells it which program to run; the main configuration controls
engine choices and local overrides. Settings take effect at the next deliberate
restart. A worker recovering from failure keeps its original settings.

This reference specifies the version-1 contract accepted in
[ADR 0008](../adr/0008-extensible-engine-registration.md) and the version-2
speech extension in [ADR 0009](../adr/0009-local-speech-preferences.md).
Version 3 adds punctuation tables and version 4 adds named profiles within the
same captured-preference policy.
Start with the
[configuration guide](../guides/configuration.md#local-engine-configuration)
for setup. The [acceptance audit](../benchmarks/2026-09-28-engine-framework-audit.md)
records automated and process coverage, including its platform limits.
Reading language travels with a [version 8 presentation](../protocols/presentation-timeline.md#reading-language-version-8).

## Purpose and scope

Provide one framework for adding speech engines through isolated helper
processes. A helper can be distributed with Omnivox, installed as a separate
companion, or maintained independently. The runtime it uses can be bundled with
the helper or supplied separately by the user, subject to the applicable
component and distribution policies. These are independent choices.

Adding a conforming external helper must not require recompiling Omnivox or
assigning it another engine's identity. A maintained helper should use the same
registration, inventory, routing and lifecycle machinery. Moving a helper
between distribution arrangements should preserve saved engine and voice IDs.

This framework covers registration, configuration, discovery, selection,
synthesis and failure isolation. Engine installation, managed voice acquisition,
licensing/activation services and automatic language detection have separate
contracts. A registration cannot grant itself any of those capabilities.

The existing [helper protocol](../protocols/helper.md) remains the
process boundary. Accepted ADRs continue to govern
[engine isolation](../adr/0001-engine-isolation-and-distribution.md),
[rate calibration](../adr/0002-speech-rate-calibration.md),
[progressive audio](../adr/0003-progressive-audio-and-markers.md),
[remote ownership](../adr/0004-workstation-service-and-worker-ownership.md),
[voice eligibility](../adr/0007-managed-voice-lifecycle.md),
[native parameters](../adr/0006-voice-selection-and-customization.md), and
[startup fallback](../adr/0007-managed-voice-lifecycle.md).

## Components and responsibilities

| Component | Responsibilities |
| --- | --- |
| Registration loader | Validated local launch definitions and configuration provenance. |
| Engine registry | Stable identities, availability, current descriptors and helper lifecycle. |
| Routing policy | Engine eligibility, ordered voice choices, language preferences and fallback. |
| Helper protocol host | Negotiation, bounded messages, synthesis admission, framing and cancellation publication. |
| Engine adapter | Native loading, threading, text conversion, voice discovery, controls, PCM capture and native cleanup. |
| Omnivox audio pipeline | Conversion, effects, mixing, playback and completion. |
| Client | User interaction, saved preferences and language context; coordinated configuration of its speech workers. |

One unrelated runtime occupies one helper process. Each speech worker owns its
helper instances; foreground and notification speech retain independent state
and cancellation. Process isolation contains faults but is not an operating
system sandbox. Registering an executable authorizes it to run as the user.

The framework has three distinct data sources:

- **Registration:** where and how to start an adapter.
- **Descriptor:** what the selected running adapter can actually do.
- **Policy:** when that adapter and its voices may be selected.

Configuration must not invent voices, declare successful runtime validation,
claim streaming or marker support, or override negotiated capabilities.

## Unified registration model

All engine sources use one internal registration model:

1. Compiled in-process adapters supply a factory and retain their existing
   process boundary.
2. Shipped helper definitions supply launch metadata tied to the installed
   distribution or companion.
3. User manifests supply explicit local external-helper definitions.

Server startup, inventory, exact previews, diagnostic voice listing and recovery
must consume the same resolved definitions. Avoid separate engine-name switches
that make an engine work in server mode but disappear from diagnostics.

A shipped definition may resolve a packaged executable relative to its verified
installation root. A user manifest must name a fully absolute executable path
on the speech host. Neither source discovers helpers from the working directory,
unrestricted `PATH`, speech input or network searches.

Version 1 reads registration when preparing startup. It supports
adding engines without rebuilding Omnivox, with restart to activate changes.
Live reload is a later lifecycle extension requiring atomic replacement,
in-flight request retirement, removal semantics and coordination between
workers. Saving a manifest must not itself restart speech.

## Configuration version 4: named punctuation profiles

Omnivox 1.17.0 accepts schema 4 with optional
`speech.punctuation_profiles`. Existing schemas and the three built-in levels
retain their meanings. Each profile inherits the **resolved saved** `none`,
`some` or `all` table and applies its own sparse `overrides`:

```json
{"schema":4,"speech":{"punctuation_profiles":{
  "prose":{"base":"some","overrides":{"’":"apostrophe","$":null}},
  "proofreading":{"base":"all","overrides":{"※":"reference mark"}}
}}}
```

There may be at most 32 profiles. IDs contain 1–32 ASCII lowercase letters,
digits, underscores or hyphens, start with a letter, and cannot be `none`,
`some` or `all`. Inheritance from another profile is rejected. The existing
512-entry resolved-table and 64-byte spoken-name bounds apply to every profile.
Null preserves a character; omission inherits the base. Unknown fields,
duplicate decoded keys and null outside character overrides remain invalid.
This does not introduce a fourth built-in `most` level.

Startup schemas 7–10 freeze all resolved profiles with the built-in fallback and
complete character table. Retained-startup recovery does not reread definitions.
A worker advertising `host_preferences_v1` can independently reload punctuation
through the [control contract](../protocols/control.md#independent-local-punctuation-reload).
Workers advertise `punctuation_profiles_v1` and answer
`get_punctuation_profiles_v1` with `type: "punctuation_profiles_v1"` and a
`profiles` array of `{id, fallback, sha256}`. The digest is SHA-256 of the compact
JSON serialization of the resolved `{fallback, table}` (sorted character keys).
Clients using the older cross-worker contract compare the whole descriptor, not
IDs alone. Independent-reload workers may use their own current descriptor.

`set_punctuation_profile_v1` accepts a `profile` string and returns
`punctuation_profile_selected_v1` with that ID. Unknown IDs return
`invalid_configuration` without changing selection. The negotiated legacy
command `tts_set_punctuation_profile ID` selects the same state and is allowed
inside a validated `emacsvox_tx`; unknown profiles reject the whole frame before
generation commitment. Ordinary level/sync commands and reset clear the named
selection. Each admitted request retains its selection and immutable tables.
Isolated letter preparation remains independent of prose profiles.

The local service advertises `punctuation_profiles_configuration_version: 1`.
Punctuation review adds saved sparse `profiles`; `effective.profiles` contains
resolved tables. Save optionally accepts `profiles_json` alongside
`punctuation_json`, validating and publishing both in one schema-4 document.
Omitting `profiles_json` preserves saved profiles, including when an older
editor saves built-in tables. Save never activates either worker.

Emacsvox offers the foreground catalogue for independent-reload workers; older
workers require agreeing catalogues. Saved mode/buffer values retain
`(profile ID FALLBACK)`. A missing local profile uses the saved built-in fallback;
differing supporting-worker hashes do not disable foreground profiles. No custom
ID enters the old three-value punctuation grammar. Restart, Apply and successful
reload refresh catalogues per connection.

## Configuration version 3

Version 3 adds configurable punctuation tables under the existing host-preference
policy. It accepts all version-2 fields unchanged. Helper manifests remain
version 1. This extension is available from Omnivox 1.15.0; earlier versions reject schema 3.

### Punctuation tables

`speech.punctuation` optionally contains `none`, `some` and `all` objects. Each
maps a single Unicode scalar to a spoken name or JSON `null`. A name is expanded
with a space on each side. `null` preserves the original character for native
pronunciation and prosody; it does not delete it or guarantee silence. An omitted
entry inherits that level's shipped default. An omitted level inherits its
complete shipped table. Overrides in one level do not change the other levels.

```json
{
  "schema": 3,
  "speech": {
    "punctuation": {
      "some": { "'": "apostrophe", "’": "apostrophe", "$": null },
      "all": { "!": "exclamation mark" }
    }
  }
}
```

Keys must be exactly one non-whitespace, non-control scalar after JSON decoding.
Names must contain 1–64 UTF-8 bytes, with no control characters or leading or
trailing whitespace. Each resolved level, including inherited entries, is limited
to 512 entries. The 128 KiB configuration-file limit still applies. Reject unknown
levels, malformed names/keys, duplicate decoded keys and null in place of an
object. Null is permitted only as a character's value. Names are literal text,
not templates or native-engine markup, and are not recursively expanded.
Normal CamelCase splitting and chunking follow expansion.

The selected level remains `speech.defaults.punctuation` plus the existing client
command override. Tables are host policy: both workers capture identical resolved
tables before engine construction; admitted requests share them immutably. Reset
restores the saved level and retains the tables. Recovery and rollback keep their
captured tables. Independent punctuation reload can replace a worker's tables
without modifying its startup record; requests retain their admitted snapshot.
Deliberate restart or Apply captures file edits. Exact `--dump-wav`
diagnostics and isolated-character speech retain their existing direct paths.
No engine or helper replacement is required for punctuation reload.

All ASCII defaults are unchanged. New captures also cover the common Unicode
forms below, even when an older configuration schema or no file is used. Unknown
characters pass through unchanged. This is a defined default table, not a claim
to name every character in Unicode. Any additional scalar can be configured.
Earlier private startup schemas retain their historical ASCII-only behavior;
[schema 6](engine-startup-snapshot.md#complete-record) freezes all resolved tables.

In the following lists, a minimum of `none` means the name is spoken at all three
levels, `some` means `some` and `all`, and `all` means only `all`. Below the minimum,
the character is preserved. These minimums describe shipped defaults only.

| ASCII characters and names | Minimum level |
| --- | --- |
| `$` dollar; `%` percent | `none` |
| `!` bang; `"` quote; `#` pound; `(` left paren; `)` right paren; `*` star; `+` plus; `-` dash; `/` slash | `some` |
| `:` colon; `;` semicolon; `<` less than; `=` equals; `>` greater than; `\` backslash; `^` caret; U+0060 backquote; `~` tilde | `some` |
| `&` ampersand; `'` apostrophe; `,` comma; `.` dot; `?` question; `@` at; `[` left bracket; `]` right bracket; `_` underline; `{` left brace; U+007C pipe; `}` right brace | `all` |

| Unicode characters (code points) | Name | Minimum level |
| --- | --- | --- |
| `‘` `’` `ʼ` (U+2018, U+2019, U+02BC) | apostrophe | `all` |
| `‚` (U+201A) | low single quote | `all` |
| `‛` (U+201B) | reversed single quote | `all` |
| `“` `”` (U+201C, U+201D) | quote | `some` |
| `„` (U+201E) | low double quote | `some` |
| `‟` (U+201F) | reversed double quote | `some` |
| `«` `»` (U+00AB, U+00BB) | left guillemet; right guillemet | `some` |
| `‹` `›` (U+2039, U+203A) | left single guillemet; right single guillemet | `all` |
| `‐` (U+2010) | hyphen | `some` |
| `‑` (U+2011) | nonbreaking hyphen | `some` |
| `‒` (U+2012) | figure dash | `some` |
| `–` (U+2013) | en dash | `some` |
| `—` (U+2014) | em dash | `some` |
| `―` (U+2015) | horizontal bar | `some` |
| `…` (U+2026) | ellipsis | `all` |
| `•` (U+2022) | bullet | `all` |
| `·` (U+00B7) | middle dot | `all` |
| `′` `″` (U+2032, U+2033) | prime; double prime | `all` |
| `−` (U+2212) | minus | `some` |

Omnivox 1.17.0 and later support named profiles through
[configuration version 4](#configuration-version-4-named-punctuation-profiles),
including capability negotiation and client selection.

### Local punctuation editor

The private local stdio service advertises `punctuation_configuration_version: 1`
in its `host` reply. Emacsvox checks this before enabling its editor. Older
services omit the field. These operations are absent from speech/control and
remote socket protocols; no client-selected path or executable is accepted.
The service uses its native configuration root selected from its environment,
matching ordinary local startup. The bundled local launcher supplies that
environment on WSL-to-Windows as well as local POSIX targets.

Requests use the existing correlated local-service envelope:

```json
{"request_id":1,"command":"punctuation-review"}
{"request_id":2,"command":"punctuation-save","expected_sha256":"REVIEW_TOKEN","punctuation_json":"{\"some\":{\"’\":\"apostrophe\"}}"}
```

Both succeed with `type: "punctuation_configuration"` and a `review` object:

| Member | Meaning |
| --- | --- |
| `path` | Native configuration file path, for review only. |
| `sha256` | Opaque 64-character lowercase hex revision bound to the resolved path, exact file bytes including absence, and shipped defaults. |
| `defaults` | All three shipped tables, without user overrides. |
| `overrides` | Saved sparse `speech.punctuation` object; empty if absent. |
| `effective` | All three resolved saved tables. These do not attest live worker settings. |

Review validates configuration but does not create its root, configuration file
or editor lock. Save accepts one complete replacement overrides object, with the
same strict bounds as public configuration. It validates before writing, upgrades
the file to at least schema 3 and preserves every unrelated setting, including
existing named profiles. Supplying the version-4 `profiles_json` field replaces
profiles in the same atomic save and uses schema 4. JSON whitespace and
ordering may change. A changed file, changed target, malformed configuration or
busy editor returns the existing local `error` reply. No engine is constructed.
Neither operation changes speech state or starts/stops a worker.

Save requires an ordinary configuration file; file symlinks/reparse points are
rejected. A redirected configuration root is resolved normally. A missing default
root is created on Save; an explicitly configured root must already exist. New
files are private on Unix and existing file permissions are retained. Cooperating
editor writers use the permanent `.punctuation.lock` file. A same-directory
temporary file is synced, the exact original bytes are rechecked, and rename
publishes one complete document. Temporary files are removed after ordinary
failure; interruption can leave a uniquely named `.punctuation-*.tmp` file.
Readers ignore both kinds of auxiliary file. Do not remove the permanent lock
while an editor may be saving.

The byte check detects external edits observed before publication; an unrelated
editor ignoring the lock can still race the final check and rename. Do not edit
the same file concurrently outside this service. A lost reply or post-rename
sync error may mean Save completed: retain the draft and refresh/review before
retrying. No blind retry, automatic restart or global activation follows Save.
The UI offers the established explicit two-worker restart separately.

### Local engine settings editor

The Omnivox 1.17.0 local service advertises `engine_settings_version: 1` in its
`host` response. `engine-settings-review`, `engine-settings-save` and
`engine-settings-add` are local management operations only; they are unavailable
on speech/control or remote transports and during an activation transaction.

Review returns `type: "engine_settings"` with `review.path`, the same opaque
file revision `sha256` used by the punctuation editor, `settings` containing
only `routing` and `engine_overrides`, registered `engines`, and registration
`diagnostics`. Each engine reports its ID, in-process status, registration enabled
state, external program if any, and the name (not value) of a nonempty helper
program environment override. This describes saved configuration, not live state.

Save takes `expected_sha256` and `settings_json`, a JSON string containing exactly
those two settings objects. It validates configuration and registered override IDs,
preserves unrelated speech/audio preferences, and shares the punctuation editor's
atomic writer and conflict rules. Review and Save construct no speech engines.

Add takes `expected_sha256` and `manifest_json`, a strict version-1 helper
manifest. The program must be an existing native-host file, the ID must be
non-reserved and unregistered, and `enabled` must be false. The service writes
`helpers.d/ENGINE_ID.json` without replacing an existing file; normal manifest
count and size bounds apply. Registration does not execute or qualify the helper.
Runtime validation requires explicit Apply and a sample. The revision covers
`config.json`, not a transaction across independently edited helper manifests.

Emacsvox retains independent drafts and negotiates this capability before any
editor request. Save never activates settings. Explicit Apply uses the existing
managed voice review/preflight/rollback operation for both workers; any pending
managed voice selections are included in that review. Live inventory and exact
samples remain separate from syntax validation. Older hosts retain their current
speech and require an update to use the editor.

## Configuration version 2

Version 2 accepts all version-1 engine settings with the same meaning and adds
optional `speech` and `audio` objects. Helper manifests still require `schema: 1`.

```json
{
  "schema": 2,
  "speech": {
    "max_chunk_words": 30
  }
}
```

| `speech` member | Default | Inclusive allowed range |
| --- | --- | --- |
| `max_chunk_words` | 30 | Integer 1–100 whitespace-delimited words. |

Omitting `max_chunk_words` keeps its default. Reject null, fractions, strings
and out-of-range word limits. Unknown members fail throughout the configuration.
Schema 1 continues to reject both new objects. Keep version 1 for configurations used with Omnivox 1.13.0; that
release does not implement version 2.

The limit applies after text preparation to ordinary, immediate, preview and
structured speech. Sentence and clause boundaries remain preferred. It is one
host setting shared across engines. Supporting local owned workers can install
it independently through [host preference reload](../protocols/control.md#independent-local-punctuation-reload).
Client resets retain the installed limit; there is no ordinary per-utterance
command or environment override. Older workers require a deliberate restart.
Retained-startup recovery may restore the earlier limit. `--dump-wav` remains a single whole-text
diagnostic synthesis. Larger windows can reach the unchanged per-window
timeline-action limit sooner; this option never relaxes action, PCM, text-byte,
cancellation or silence limits. See [text chunking](text-chunking.md).

### Saved speech defaults

Version 2 also accepts `speech.defaults`, an optional object governed by
[ADR 0009](../adr/0009-local-speech-preferences.md#keep-speech-defaults-and-host-policy-distinct). Each omitted member independently
uses the built-in value below. Like the other public settings, null and unknown
fields are errors. Numbers must be JSON numbers, finite and inside their range;
strings containing numbers and boolean substitutes fail. Values are rejected,
not clamped.

| Member | Built-in value | Accepted values |
| --- | --- | --- |
| `voice` | Omitted; existing startup selection | Nonblank string, at most 1024 UTF-8 bytes, without control characters. Same preference as `--voice`. |
| `rate` | `0.5` | `0.0`–`2.0`, normalized host units, not Emacspeak percentage units. |
| `pitch` | `1.0` | `0.5`–`2.0` multiplier. |
| `voice_volume` | `1.0` | `0.0`–`1.0`. Applied once in the host pipeline. |
| `tone_volume` | `1.0` | `0.0`–`1.0`. |
| `sound_volume` | `1.0` | `0.0`–`1.0`. |
| `punctuation` | `"all"` | `"none"`, `"some"`, `"all"`. |
| `split_caps` | `true` | Boolean controlling CamelCase splitting. |
| `character_scale` | `1.2` | `0.1`–`4.0`, applied to the current rate for letter navigation. Native rate limits still apply. |

```json
{
  "schema": 2,
  "speech": {
    "max_chunk_words": 15,
    "defaults": {
      "rate": 0.7,
      "pitch": 1.1,
      "voice_volume": 0.8,
      "tone_volume": 0.2,
      "punctuation": "some",
      "split_caps": false
    }
  }
}
```

At startup, built-in values are replaced by saved defaults, then by supplied CLI
speech options. Later client commands retain priority. `tts_reset` restores the
saved speech defaults, not CLI overrides or the latest client settings, while
retaining the configured chunk limit. It still stops speech and clears pending
work and temporary delays. It does not reread configuration. Supporting owned
workers can reload the saved baseline independently without overwriting current
client choices. New defaults take effect on Reset; changing an ordinary current
setting still uses its existing command. Older workers require restart, and
retained-startup recovery may restore older defaults. Audio routing restores the
effective startup destination described below and is outside host reload.

`--check` and `--dump-wav` use saved voice/rate/pitch/speech gain from the same
capture used for engine selection. Explicit CLI settings override them; a nonempty
positional WAV voice has final priority. Without a saved or explicit voice,
diagnostics retain the selected engine's default. Their raw text path does not
apply server punctuation/CamelCase preparation or character-rate scaling.
Exact diagnostic engine selection and private preview voice choices retain their
existing rules; defaults cannot authorize an excluded engine or invent a voice.

### Capital-letter pitch

Version 2 accepts an optional `speech.capital_pitch` object:

```json
{
  "schema": 2,
  "speech": {
    "capital_pitch": {
      "default": 1.5,
      "engines": { "espeak": 1.3, "piper": "off" }
    }
  }
}
```

Both members are optional: `default` is `1.5` when omitted, and `engines`
defaults to an empty map. Each value must be a finite JSON number in
`0.5`–`2.0` or the exact string `"off"`. Null, booleans, numeric strings,
unknown fields and duplicate keys fail. At most 64 engine entries are accepted;
keys must be canonical shipped IDs or valid external registrations. Missing or
conflicting external registrations cannot be referenced. Disabled or unavailable
registered engines may retain their preferences without becoming eligible.

Only the legacy `l` command uses this policy, when its input begins with a
Unicode uppercase character. The established lowercase conversion remains.
Each actual engine attempt uses its override or the global default, including
fallback before audio commitment. A number replaces ordinary host pitch; it is
not multiplied by the current pitch. `"off"` preserves ordinary pitch, whereas
`1.0` explicitly selects host pitch `1.0`. Engines retain their native pitch
support and bounds; these values do not promise equal acoustic changes.

Ordinary speech, exact WAV diagnostics, previews and word/sentence capitalization
actions do not receive this isolated-letter cue. Host preference reload installs
one complete policy per worker for subsequent requests; Reset retains it.
Workers may temporarily differ, and retained-startup recovery may restore the
older policy. Older workers require a deliberate restart. See [ADR 0009](../adr/0009-local-speech-preferences.md#keep-speech-defaults-and-host-policy-distinct).

### Audio output settings

Version 2 accepts an optional top-level `audio` object. All members are optional;
omission uses the built-in value. Null, unknown and duplicate fields fail.

| Member | Built-in value | Accepted values |
| --- | --- | --- |
| `backend` | `"device"` | Exact strings `"device"`, `"pulse"`, `"null"`. |
| `target` | `"both"` | Exact strings `"left"`, `"right"`, `"both"`, applied to all three process streams. |
| `pulse_latency_ms` | `20` | JSON integer from 10 through 200; no string or floating-point substitute. |

```json
{
  "schema": 2,
  "audio": { "backend": "device", "target": "both", "pulse_latency_ms": 20 }
}
```

Precedence is `--audio-output` / `--audio-target`, then `OMNIVOX_AUDIO_OUTPUT` /
`OMNIVOX_AUDIO_TARGET`, then the file. `OMNIVOX_PULSE_LATENCY_MS` overrides the
saved latency request; there is no latency CLI flag. Existing CLI/environment
parsing and invalid-value behavior remain: invalid backend selection fails;
invalid channel overrides are diagnosed and skipped. The file is always strict.
Malformed PulseAudio environment values and `PULSE_LATENCY_MSEC` are rejected
when opening PulseAudio; other backends do not consume those variables.

`device` uses the system default unless an explicit
[device-selection override](../protocols/audio-devices.md#scope-and-startup) is
supplied on supported Windows workers; `pulse` requires Linux and
usable native PulseAudio; `null` consumes samples without sound or a device.
An unsupported selected backend fails rather than falling back. A valid launcher
override may replace a platform-inapplicable saved backend. The latency is a
request, not a measured output delay, and is retained for native reconnect.

The common file baseline is captured once with engine startup. Each lane then
applies its retained launcher choices. `tts_reset` restores that effective
startup channel for speech, tones and sounds, including after a temporary
`tts_set_speech_channel` command. It leaves the constructed backend and latency
unchanged. Recovery reuses saved file values and captured launch overrides.

`--check` uses the selected output and routes its test tone and speech.
`--dump-wav` applies the channel to processed WAV samples but opens no output;
its raw WAV is unchanged. `--play-wav` reads the same local configuration and
uses the output method, channel and latency without constructing speech engines
or applying speech effects. No named-device selection or new protocol operation
is introduced. See [ADR 0009](../adr/0009-local-speech-preferences.md#preserve-per-lane-output-choices).

## Configuration version 1

Version 1 implements registration and the existing engine-routing controls,
plus explicit permission for external engines to join unrestricted matching.
It does not implement new language-routing semantics. In particular,
`default_language`, `language_rules`, and `cross_language_fallback` are not
version-1 fields: reject them rather than silently ignoring a language policy.
Clients can send language tiers with a version 8 presentation. Configuration versions are independent of helper protocol versions.

### Configuration root and activation

Choose exactly one root, with no merging across roots:

| Priority | Source |
| --- | --- |
| 1 | CLI option `--config-dir ABSOLUTE_PATH`. |
| 2 | Nonempty environment variable `OMNIVOX_CONFIG_DIR`. |
| 3 | Native Windows: `%APPDATA%\omnivox`. |
| 3 | macOS: `$HOME/Library/Application Support/Omnivox`. |
| 3 | Other Unix: `$XDG_CONFIG_HOME/omnivox`, or `$HOME/.config/omnivox` when that variable is unset or empty. |

Explicit roots and nonempty platform base-directory variables must be fully
absolute native paths. Reject relative values; do not resolve them against the
working directory. Missing required platform variables are configuration errors.
`--config-dir` names a directory, not an individual file. An explicitly selected
root must exist and be readable; an absent default root means no user settings.
The reader never creates directories or writes files.

The root contains optional `config.json` and optional `helpers.d/`. Read only
direct regular files whose names end in `.json`, in UTF-8 filename order. Do not
recurse or follow symlink/reparse-point manifest entries; diagnose such entries.
Resolve the selected root itself once, so a redirected user configuration root
is supported. The `helpers.d` directory itself must be an ordinary directory.
Ignore editor autosaves and other non-JSON names.

A missing `config.json` means defaults; a missing `helpers.d` means no external
helpers. Existing but unreadable files/directories are not treated as absent.
Use the machine running Omnivox: a Windows worker launched from WSL reads the
Windows root, and a remote speech client cannot supply this launch configuration.

Read and validate before launching external helpers. Registration changes apply
to a new worker, not an existing worker's recovery or current utterance. Initial
activation uses an explicit coordinated restart; saving files never triggers it.
There is no version-1 reload command or new resident configuration service.

### JSON conventions and bounds

Both file types are UTF-8 JSON objects; accept one initial UTF-8 BOM for Windows
writers. Reject comments, trailing commas, duplicate decoded keys, unknown keys
at every level, unsupported schemas and null in place of optional fields.
Version 3 allows null specifically as a punctuation character's value.
Integer fields must deserialize as unsigned integers, not floats or strings.
String limits below count UTF-8 bytes after decoding. File limits include a BOM.

| Input | Limit |
| --- | --- |
| `config.json` | 128 KiB. |
| One helper manifest | 64 KiB. |
| Candidate `.json` manifests | 32, including invalid/disabled candidates. |
| Aggregate manifest bytes | 1 MiB. |
| JSON nesting | 16 levels. |
| Engine ID | 1–128 bytes. |
| Program path | 1–4096 bytes, no NUL or control characters. |
| Arguments | 64 strings, each at most 4096 bytes; at most 16 KiB combined. |
| Argument contents | No NUL; other characters remain literal. |
| Each routing list / override object | At most 64 engine IDs / entries. |

Exceeding an individual manifest limit invalidates that registration. Exceeding
the candidate-count or aggregate-size limit rejects the entire external set;
never select an arbitrary prefix. Shipped engines can still supply ordinary
speech, subject to the valid local policy. An unreadable helper directory also
rejects the external set with a diagnostic. Root/main-policy errors use the
stricter behavior below.

### Helper manifest

Every manifest is a complete external registration with these fields only:

| Field | Type | Required / default |
| --- | --- | --- |
| `schema` | Integer | Required; exactly `1`. |
| `engine_id` | String | Required; stable canonical ID. |
| `enabled` | Boolean | Optional; `true`. |
| `program` | String | Required; fully absolute native executable path. |
| `arguments` | Array of strings | Optional; empty array. |
| `timeouts` | Object | Optional; field defaults below. |

```json
{
  "schema": 1,
  "engine_id": "org.example.speech",
  "enabled": true,
  "program": "/opt/example/bin/speech-helper",
  "arguments": ["--runtime", "/opt/example/runtime"],
  "timeouts": {
    "startup_ms": 10000,
    "request_ms": 10000,
    "synthesis_idle_ms": 60000
  }
}
```

A Windows manifest uses an escaped native path such as
`"C:\\Speech\\example-helper.exe"`. Accept drive-absolute and UNC filesystem
paths; reject drive-relative (`C:helper.exe`), root-relative (`\helper.exe`),
device-namespace paths and relative paths. Unix requires a leading `/`. No
shell, tilde, environment-variable or glob expansion is performed. `arguments`
is passed directly as an argument vector, including empty strings and spaces.
The helper validates its own runtime arguments. Program absence is engine
unavailability, not permission to find a different executable.

Version 1 inherits the worker's captured environment and preserves existing
runtime environment overrides. It adds no per-helper environment overlay,
working-directory field, inline script, executable download or descriptor cache
field. Adapters must not depend on the caller's working directory for discovery.

| `timeouts` member | External default | Inclusive allowed range |
| --- | --- | --- |
| `startup_ms` | 10000 | 100–120000 ms. |
| `request_ms` | 10000 | 100–30000 ms. |
| `synthesis_idle_ms` | 60000 | 100–300000 ms. |

Omitted members independently use defaults. Reject out-of-range values instead
of silently clamping. Shipped helpers retain their current qualified defaults;
these ranges constrain new user overrides, not historical protocol behavior.
The ordinary request timeout does not relax the shorter native-metadata query
deadline. Cancellation grace and cleanup limits are not configurable.

At most four external helper initializations run concurrently. Prioritize an
explicit startup engine, then external IDs lexically. A 120-second batch
admission deadline starts when external initialization begins; each operation
also retains its own deadline. At the batch deadline, stop admitting work and
mark unfinished or unstarted helpers unavailable with a startup-budget reason.
An unfinished launch or I/O
call retains its owner and slot until it finishes; a late connection is retired
and cannot become available. Cleanup retains its separate bounded lifecycle;
unconfirmed cleanup forbids replacement.
Initialize shipped engines independently so an external queue cannot consume
all their initialization slots. Do not retry external initialization in a loop
during startup. Later explicit rescans/recovery use the existing admission rules.

### Main configuration

Version-1 `config.json` permits only `schema`, `routing` and `engine_overrides`. `schema`
is required and exactly `1`; the other objects default to empty objects. The
minimum document is `{"schema":1}` and preserves existing behavior.

```json
{
  "schema": 1,
  "routing": {
    "preferred_engine_ids": ["espeak"],
    "fallback_engine_ids": ["espeak"],
    "disabled_engine_ids": [],
    "automatic_engine_ids": []
  },
  "engine_overrides": {
    "org.example.speech": {
      "timeouts": {"synthesis_idle_ms": 90000}
    }
  }
}
```

Each routing member is an array of canonical ID strings. Reject duplicates
within a list; the same ID may appear in different lists, as in the existing
policy API. Preserve list order. Unknown but valid routing IDs remain inert
references with an unavailable diagnostic, so policy can survive an engine's
removal or installation on another machine. They never cause executable search.

| `routing` member | Omission | Explicit empty array |
| --- | --- | --- |
| `preferred_engine_ids` | Existing platform startup preference. | No configured preference; use ordinary shipped startup defaults. |
| `fallback_engine_ids` | Existing server fallback behavior. | No policy engine fallback; explicit logical alternatives still apply. |
| `disabled_engine_ids` | No additional local disablement. | No additional local disablement. |
| `automatic_engine_ids` | No external engine joins unrestricted matching. | Same as omission. |

Startup still needs a usable default engine when the configured preferred list
is empty. Choosing that default does not populate an explicitly empty policy
list. Fallback lists govern voice resolution after startup; initial engine
creation retains the startup selection sequence specified below.

`automatic_engine_ids` is an additional permission set for enabled external
registrations and the three [English helpers](#english-helpers).
It does not reorder engines, select the startup engine, enable a
disabled engine, or remove existing shipped-engine eligibility. Other external
engines remain selectable only through explicit selectors or policy references.
Local disablement is a floor: session policy can add disabled engines but cannot
remove local disablement. Voice-library exclusions remain authoritative too.

`engine_overrides` maps existing registry IDs to objects with the common fields
`enabled`, `program`, `arguments`, and `timeouts`. Omitted members preserve the
resolved registration value. `arguments` replaces the entire argument vector;
`timeouts` merges by member. Unknown override IDs are main-configuration errors,
not new registrations. An in-process adapter accepts only `enabled`; reject
helper launch fields for it. An override cannot change identity, origin,
capabilities or automatic-selection permission.

The shipped Windows and Linux Eloquence helpers also accept the boolean
`engine_overrides.eloquence.phrase_prediction`. The default is `false`.
Set it to `true` to let Eloquence infer pauses within unpunctuated speech.
The resolver retains this setting in the helper launch arguments, alongside
any explicit runtime path. An explicit boolean takes precedence over the
`--phrase-prediction` helper argument. A deliberate speech restart applies
an edit to both lanes. Helper recovery reuses the captured choice.

Provider-owned managed load arguments cannot be replaced by local `arguments`.
Reject that combination when managed configuration controls the invocation; preserve
existing explicit legacy model/data override semantics and all provider checks.
A missing or conflicting external registration cannot be resurrected through an
override. An override targeting such a registration is a main-configuration
error, including when the external set has been rejected. Optional-manifest
failure isolation therefore applies when the main configuration remains valid;
explicit launch overrides require their referenced registration. Runtime-file
selection remains the adapter's responsibility.

### Retired voice choices

Omnivox no longer starts the OpenEVV development bridge. A saved
`openevv` choice remains unavailable. Keep an eligible second choice for
ordinary speech or select a replacement such as Clarus or Eloquence.
An exact preview cannot substitute a different voice.

An old manifest, launch override or capital pitch setting for this ID
produces a diagnostic and has no effect. This exception lets other voices
start without rewriting your files. Remove those entries and restart the
workers to clear the diagnostic. Other unknown launch overrides still fail.
The [historical comparisons](../benchmarks/README.md) remain available.

### Clarus

The reserved ID `clarus` uses `clarus/omnivox-clarus-helper` beside the
server, then the adjacent executable of the same name. On Windows both
names end in `.exe`. Set `OMNIVOX_CLARUS_HELPER` to override the executable.
The helper includes its own language packs.

The default is natural clarity with wideband off and language packs
loaded on demand. To preload US English, use adaptive clarity and enable
wideband by default, merge the following into `config.json` and restart
Omnivox. Any subset of these options can be used.

```json
{
  "schema": 4,
  "engine_overrides": {
    "clarus": { "arguments": ["--preload", "en-US", "--clarity", "auto", "--wideband"] }
  }
}
```

- `--preload TAG` prepares one of the 15 language packs in the background.
  Use an exact language tag such as `en-GB`. Matching ignores case.
- `--clarity` accepts `0` for natural, `1` for crisp, `2` for full or `auto`
  for rate-dependent clarity.
- `--wideband` enables the additional high frequencies.

The helper rejects repeated flags, unknown options and invalid values.
[Native voice controls](../engines/clarus.md#native-voice-controls) can
override clarity and wideband per choice without restarting the helper.

### English helpers

Select `keynote`, `klatter` or `glottis` by engine ID or in a saved voice.
These engines keep their original selection rules. Name them explicitly
in a selector or policy, or add them to `routing.automatic_engine_ids` to
allow unrestricted matching. Installing them leaves the platform startup
order unchanged.

Omnivox looks for `ENGINE/omnivox-ENGINE-helper` beside the server, then the
adjacent executable of the same name. Windows adds `.exe`. An explicit
`engine_overrides` entry can change the program or disable the engine.

If you already have a valid `helpers.d` manifest for one of these IDs,
Omnivox keeps that external program, its arguments, timeouts and enabled
state. The usual local overrides still apply. A missing or failing local
program leaves that engine unavailable. To switch to the bundled copy,
move its manifest outside `helpers.d`, clear any program override and restart
both workers. Saved voice IDs stay the same. See
[ADR 0023](../adr/0023-bundled-english-helpers.md).

### Identity, conflicts and error behavior

New external IDs match `[a-z][a-z0-9]*(?:[._-][a-z0-9]+)*` within the byte limit.
Comparison is exact and case-sensitive. Dotted publisher namespaces are
recommended but optional; no reserved `local.` prefix forces a later rename.
Existing canonical IDs retain their spelling. Configuration routing/override
references accept the existing ID syntax; aliases such as `native` are accepted
only by the existing CLI/environment compatibility path and normalize there.

Except for the [English helpers](#english-helpers), reserve every shipped
engine ID and legacy alias, even when its
platform adapter, feature or companion is unavailable in this build. An
external registration cannot shadow one. Duplicate otherwise-valid external IDs
invalidate all registrations for that ID, including disabled entries; there is
no last-file-wins behavior. A conflicting file cannot invalidate the reserved
shipped engine. A schema-invalid file supplies no registration.

The descriptor ID must equal the registered ID, and all physical voices must
belong to it. Preserve engine and voice IDs when an independently maintained
helper becomes shipped. Outside the three exceptions above, if its formerly
external manifest is still present,
report the collision and use the shipped definition; launch overrides must then
be explicit through the normal override mechanism, never imported silently.

| Failure | Required result |
| --- | --- |
| Bad selected root, unreadable/malformed `config.json`, unsupported main schema, invalid override | Reject startup before native engine construction; no silently permissive defaults. |
| Invalid individual manifest / duplicate external ID | Diagnose file and reason; affected external registration is unavailable. |
| External-set bounds exceeded / unreadable helper directory | Reject external set; retain valid policy and shipped registrations. |
| Disabled registration | Do not construct, spawn or recover it; retain identity/reason. |
| Missing executable / runtime, descriptor mismatch, handshake failure | Mark engine unavailable through existing lifecycle; ordinary speech may use eligible fallback. |
| Exact diagnostic or preview targets unavailable engine | Report that target's failure; do not substitute another voice. |
| No eligible engine can supply ordinary startup speech | Fail startup with a bounded diagnostic. |

An explicit startup `--engine` remains a preference for ordinary server mode,
with its existing fallback behavior; it is not an exact-preview instruction.
Configuration errors must identify a source and field without echoing argument
contents, private runtime data or speech text. Existing processes are never
reconfigured on a failed new startup. The client/owner retains or restores its
previous valid worker configuration under the existing activation contract.

## Configuration and compatibility

Move deployment choices into validated data while keeping native behavior and
safety invariants in code. Use shipped defaults so ordinary installations do
not require configuration files.

| Responsibility | Implemented home |
| --- | --- |
| Helper IDs, platform filenames and adjacent companion layouts | Shipped registration metadata plus external manifests. |
| Legacy helper environment-variable names and aliases | Compatibility metadata feeding the same registration loader. |
| Helper arguments and local runtime selection | Local launch configuration, interpreted by the adapter. |
| Startup/request/synthesis-idle timeout defaults | Registration defaults and bounded local overrides. |
| Startup engine preference | Configurable ordered policy with existing platform defaults. |
| Session preferred/fallback/disabled engines | Existing versioned routing policy, extended rather than duplicated. |
| Voices, languages, capabilities and native parameter catalogue | Live helper descriptors and negotiated metadata. |
| Native entry points, ABI, thread ownership, text conversion and calibrated mappings | Adapter code and qualified adapter data. |
| Framing, validation, hard limits, cancellation watchdog and PCM commitment | Common host/server code. |
| Built-in OS adapter construction and compiled feature availability | Compiled factories. |
| Managed asset verification, download/removal operations and release provenance | Existing provider and packaging implementations. |

The shared [launch resolver](../../omnivox-tts/src/engine_configuration/resolved.rs)
combines static registration data with CLI and provider inputs. Specialized
inventory caches, prewarming, managed asset checks and native initialization
remain in their maintained implementations; manifest fields cannot bypass them.

### Resolution order and immutable snapshots

Resolve launch fields in this order, highest priority first:

1. Existing explicit CLI launch/runtime options, for the fields they already own.
2. Existing engine-specific environment overrides, preserving their current
   empty-value and precedence behavior.
3. `config.json` overrides for that engine.
4. The external manifest or shipped registration definition.
5. Framework defaults for omitted fields.

This is field-specific precedence, not permission to merge arbitrary argument
strings. `--engine` / `OMNIVOX_ENGINE` selects a preferred engine; it does not
rewrite that engine's launch fields. Disabled registration, local routing
exclusions and voice-library exclusions cannot be overridden by preference.
No new generic `OMNIVOX_<ID>_HELPER` name is inferred for external engines.

For startup selection, existing `--engine` takes precedence over nonempty
`OMNIVOX_ENGINE`, then the first available locally preferred engine, then the
existing shipped platform order. External engines join this sequence only when
explicitly named. `automatic_engine_ids` does not append external engines to the
startup fallback list. Apply eligibility before considering any candidate.

After connection, a valid client routing-policy registration replaces the
preferred/fallback lists under the existing generation rules. Effective disabled
IDs are the union of local and session disablement. `automatic_engine_ids` stays
local and cannot be widened by a client; explicitly naming an external engine
in a session rule permits it in that rule's scope, not in unrelated automatic
matching. A client that does not register policy uses the resolved local/default
policy. Keep the distinction between an omitted list and a supplied empty list.

Normalize and freeze the complete launch snapshot before constructing workers.
It contains registrations, resolved paths/arguments/deadlines, enablement, local
policy, source identity, applicable managed-provider inputs and the captured
launch environment. Recovery clones this snapshot rather than rereading files
or a changed environment. It must not change engine identity or bypass renewed
runtime validation after a crash.

Identify each prepared snapshot with one opaque activation UUID shared by the
workers launched from it. The UUID identifies retained configuration, not a
hash, file signature or proof of what is loaded. Local orchestration passes the
same owned snapshot to both workers; a worker must not independently reread
mutable files and merely echo a supplied UUID. The client/owner compares their
actual configuration acknowledgements before completing coordinated activation.
An ordinary standalone invocation owns its own snapshot and UUID.

The private [snapshot handoff](engine-startup-snapshot.md) belongs to the
existing local worker/owner path.
Its transport must carry the complete frozen configuration, preserve the input
bounds above and reject partial snapshots before engine construction. It is
local startup data, never a remote speech operation accepting executable
definitions. Reuse existing activation ownership, retirement and rollback.
Recovery preserves the activation UUID; a deliberate new activation creates a
new one even when the files have identical content. Snapshot identity does not
attest binary bytes, loaded vendor libraries, or audible output.

Keep the normalized launch record and environment private. Diagnostics expose
the activation UUID, engine ID, origin/configuration source and availability;
raw environment and argument values are not included. The configuration reader
never writes user configuration or installs libraries.
Registering a helper does not install or package its runtime.

## Selection eligibility

Discovery, permission to synthesize and permission to participate in automatic
matching are separate. External helpers default to explicit selection. Their
registration authorizes launch and discovery, but not a change in the user's
default speech merely because a matching voice appeared.

| Selection source | External helper eligible by default? |
| --- | --- |
| Exact physical voice or explicit engine selector | Yes, if enabled and available. |
| Preferred/fallback policy explicitly naming the engine | Yes, within that policy's scope. |
| Unrestricted language/gender matching across inventory | No, unless named in local `automatic_engine_ids`. |
| Administratively disabled engine or voice | No, regardless of selector or preference. |

A preference-list position alone does not enforce these rules. Apply eligibility
at each resolution stage and again before synthesis, including previews,
default selection, language matching and recovery. Preserve the existing
eligibility behavior of shipped engines during the registration migration.

## Language selection

For per-buffer reading, clients send a [version 8 language request](../protocols/presentation-timeline.md#reading-language-version-8).
Engine configuration controls which engines the worker can select. The following
rules describe older logical-voice selectors and untagged requests.

A [voice descriptor](../../omnivox-tts/src/contracts.rs) has one optional
language string. A selector can name an exact voice, an engine default, or
properties including language and gender. A logical voice has a separate
optional language value. Tag validation currently checks length and allowed
characters; it is not full BCP 47 validation.

The [resolver](../../omnivox-tts/src/resolver.rs) works as follows:

1. Try the logical voice's ordered selectors. Language constrains a property
   selector only when that selector includes it.
2. If enabled, use the logical voice's language to try another voice on the
   engine named by its first selector.
3. Try global preferred engines, the configured global default selector, then
   fallback engines. Preferred/fallback engine entries select engine defaults;
   they do not automatically retain the logical voice's language constraint.

Property matching compares language tags case-insensitively for exact equality.
`en` therefore does not match `en-AU`, and `fr-CA` does not match `fr-FR`.
Matching across engines follows preferred engine order, then engine ID; within
an engine it prefers a matching default voice, then voice ID. It does not rank
regional variants or discover the text's language.

When an engine cannot encode Han, kana or Hangul, desktop Omnivox separates
those characters from surrounding speech. For example, Eloquence can read
the English words on either side of a name while eSpeak reads the name.
If routing selects an engine default as a fallback, Omnivox looks for an
available voice on that engine. It tries Japanese for text containing kana,
Korean for text containing Hangul and Mandarin for Han alone. If both kana
and Hangul occur together or no matching voice is available, Omnivox keeps
the engine default. A speech chunk with more than 32 such runs stays intact.

Han characters alone can have several readings. Select a reading language
to control pronunciation, especially when you review one character at a
time. An explicit reading language takes precedence over these guesses.
Exact voice choices and engine exclusions still apply. Legacy global
language commands are [deprecated](../../omnivox-core/src/command.rs).

Emacsvox already exposes logical-language and property selectors, configurable
engine priority/fallback, and language-grouped voice browsing. Grouping voices
under a language in the UI does not change the server's exact-match semantics.

## Helper contract

Reuse the existing bounded JSON-lines protocol over stdin/stdout, with stderr
for diagnostics. The framework supports engine-specific helpers in any language;
internal C# or Rust interfaces are implementation aids rather than a new binary
plug-in ABI.

| Adapter operation | Contract |
| --- | --- |
| Initialize | Select and validate a runtime and establish native ownership, or report unavailability. |
| Describe | Report stable engine/voice IDs, actual availability, language, default voice, PCM format and truthful capabilities. |
| Synthesize | Accept the selected voice, text, normalized controls, optional anchors and negotiated native settings. |
| Emit | Return bounded PCM and markers in the announced frame clock and protocol order. |
| Stop | Observe cancellation, coordinate native interruption and suppress stale callbacks/output. |
| Dispose | Release native resources only after use ends; uncertain cleanup prevents reuse. |

Helper 5 is a practical initial target for a new adapter, supporting buffered
or genuine progressive PCM and the common controls. Helper 6 adds the existing
optional [typed native-parameter contract](../protocols/engine-voice-parameters.md).
Preserve all negotiated older-version shapes. Discovery of optional native
controls must not interrupt speech or become necessary for basic synthesis.

A separately installed runtime must not be a required import at process load.
Absent or rejected libraries still allow `hello`, `ping` and `shutdown`, with
`not_available` for runtime-dependent requests. Explicit library paths and
registered runtime identities use documented, restricted loading rules. Validate
architecture, required interfaces and resources; a failed explicit selection
must not silently select another installation. Paths are native to the speech
host, not the client.

The adapter converts wire UTF-8 to its native encoding and must
reject unrepresentable text rather than replace characters silently. Encoding
repertoire, spoken language and voice identity remain distinct. The current
finite repertoire enum may need a negotiated extension for additional encodings;
a user configuration string cannot claim support the host cannot validate.
Native command insertion must preserve original UTF-8 source mappings before
advertising text-range markers.

Return PCM to Omnivox rather than playing directly. Publish streaming support
only when audio is emitted during synthesis. Keep native queues bounded under
backpressure. Markers are optional; timing and source offsets must be truthful,
and progressive markers must precede the audio reaching their frame. The server
handles continuous conversion, effects and playback completion.

Use calibrated or explicitly provisional common-control mappings. Reset native
state between independent requests, including cancellation and failures. The
host handles framing, terminal response ordering and protocol limits; an adapter
must not duplicate that machinery or accept executable commands from speech
configuration.

## Failure and lifecycle behavior

One helper admits one active synthesis. Cancellation acknowledgement and the
target's terminal response are distinct. The protocol must remain responsive
while native synthesis is active, and parent-side retirement remains available
if native work or stop blocks. The existing 250 ms cancellation watchdog is a
retirement trigger, not a guarantee of complete cleanup or physical silence
within that time. Replacement waits for confirmed cleanup.

Reuse engine health, circuit breakers and recovery probes. Missing or failed
optional engines leave eligible fallback speech available; exact operations
report an unavailable target. Preserve administrative exclusions through
recovery. Do not replay cancelled speech or splice another engine into an
utterance after PCM commitment. Output-device failure is separate from engine
failure and must not cause cross-engine replay.

Retain hard framing/audio/marker limits from the
[protocol reference](../protocols/helper.md). Configuration can choose
operational deadlines within bounds; it cannot disable validation, loosen
cancellation ownership or bypass managed asset verification.
