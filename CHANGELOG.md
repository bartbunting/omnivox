# Changelog

This file records user-visible changes to Omnivox. It follows the structure of
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and uses Semantic
Versioning for published releases.

## [Unreleased]

## [1.20.0] - 2026-12-24

- Omnivox includes four more synthesisers on Linux, macOS and Windows.
  [Clarus](docs/engines/clarus.md) offers 120 voices in 15 language packs,
  adjustable consonant clarity, wideband audio and optional dictionary
  preload. [Keynote Gold, Klatter and Glottis TTS](docs/engines/local-helpers.md)
  add ten English choices. The platform defaults stay the same. Existing
  local registrations for the three English engines keep their settings.

- Desktop clients can [choose a reading language](docs/protocols/presentation-timeline.md#reading-language-version-8)
  with ordered voices and regional fallbacks. When those choices run out,
  clients can request a notice and either continue in the usual voice or pause.
  If a voice cannot read Han, kana or Hangul, another voice can read just those
  characters while the surrounding words keep their original voice.

- Linux workers using native PulseAudio can follow the server default or select
  a sink independently for reading and notifications. An interrupted utterance
  is discarded when its output disappears. Fresh speech resumes on reconnect.

- Windows diagnostic WAV exports use buffered writes to reduce the cost of
  saving recordings across the WSL boundary.

- The development-only [OpenEVV bridge](docs/reference/engine-configuration.md#retired-voice-choices)
  has been retired. Saved choices remain on disk. Select Clarus, Eloquence or
  another available voice to replace them.

## [1.19.2] - 2026-12-02

- eSpeak keeps reading capitalized headings such as `YOUR CHARACTER'S SCOPE`.
  Timing marks after the apostrophe could interrupt speech and trigger a
  temporary switch to a fallback voice.

## [1.19.1] - 2026-12-01

- eSpeak reads through empty Markdown checkboxes. Timing marks on a span of
  whitespace could previously cut off the line and leave eSpeak unavailable
  for several seconds.

## [1.19.0] - 2026-11-30

- Select separate reading and notification outputs on Windows and macOS. Apply
  device and channel changes during a session and save output choices for the
  next launch. Listening with Reed on macOS and physical headset recovery
  remain open checks.
- Reload local punctuation, capital pitch, chunk size and saved Reset defaults
  while preserving current speech and temporary preferences.
- The default speech chunk grows from 15 to 30 words. Eloquence phrase
  prediction defaults to off on Windows and Linux. To restore the earlier
  settings, use `speech.max_chunk_words = 15` and
  `engine_overrides.eloquence.phrase_prediction = true`.
- Windows playback can recover from a failed stream while the output device
  is still connected. On macOS, an unavailable legacy voice request preserves
  your selected voice. Stop and helper recovery now bound writes to stalled
  speech helpers.

## [1.19.0-pre.6] - 2026-11-29

### Fixed

- The native macOS engine keeps the current voice when a legacy voice selection
  requests an unavailable voice. The server logs the rejected selection once
  so that a mistyped ID or an eSpeak ID sent to macOS can be diagnosed.

## [1.19.0-pre.5] - 2026-11-28

This candidate defaults to 30 words per speech chunk and turns Eloquence phrase
prediction off. For listening tests, read a long line and check both mid-phrase
pauses and responsiveness when stopping or moving to the next line.

### Fixed

- Build the Windows Piper companion with compatible Visual Studio and LLVM
  versions. The `pre.4` release build stopped during Piper binding generation.

## [1.19.0-pre.4] - 2026-11-28

This candidate includes the speech and Windows playback changes listed under
`pre.3`. That tag’s release build stopped when the upstream ONNX Runtime
downloads returned HTTP 404.

### Fixed

- Recover Piper’s locked ONNX Runtime source and native build inputs from the
  verified `pre.2` source bundle when their upstream downloads are missing.

## [1.19.0-pre.3] - 2026-11-28

For listening tests, read a long line with Eloquence and check whether it
pauses mid-phrase and whether starting, stopping and moving between lines
still feel responsive.

### Changed

- Raise the default speech chunk limit from 15 to 30 words to reduce mid-phrase
  pauses in ordinary prose. Set `speech.max_chunk_words` to 15 to keep the
  previous limit.
- Disable Eloquence phrase prediction by default on Windows and Linux to reduce
  pauses within unpunctuated speech. Set
  `engine_overrides.eloquence.phrase_prediction` to `true` to enable it.

### Fixed

- Recover Windows playback when the audio stream fails while its endpoint is
  still present. Interrupted speech is cancelled and fresh speech can use the
  recovered output.

## [1.19.0-pre.2] - 2026-11-14

This testing release includes the features listed for the `pre.1` candidate
below. That tag remains intact, but its draft was never published: GitHub
normalized the Debian filename and the exact-asset gate rejected it.

### Fixed

- Keep Debian download filenames compatible with GitHub while retaining
  `~pre.N` in the package metadata for correct prerelease upgrade ordering.

## [1.19.0-pre.1] - 2026-11-14

### Added

- macOS CoreAudio device discovery and live output switching, with host UUID
  scoping and explicit-device recovery without fallback. Native build and
  listening qualification remain pending.

- Live local channel selection for speech, tones and sounds together, without
  restarting workers or changing their physical output device.
- Local Windows output-device discovery and independent live selection by stable
  backend ID. Apply preserves engines; explicit-device outages never fall back
  to another output. Host-scoped startup choices and retained owned recovery are
  separate from engine configuration and preference reload.
- Independent local preference reload for punctuation, capital pitch, chunking
  and saved Reset defaults, preserving current speech and temporary client choices.
- Exact native retirement-receipt verification for recovery after a lost owner
  reply. Missing or damaged cleanup evidence remains blocking.

### Changed

- Upgrade device playback to Rodio 0.23 and CPAL 0.18.2, retaining WAV/Vorbis
  decoding, canonical stereo mixing and the Windows default-output recovery path.

### Fixed

- Bound synthesis and cancellation writes when a speech helper stops reading
  input, so blocked pipes cannot indefinitely delay Stop or helper recovery.

## [1.18.0] - 2026-10-16

### Added

- Negotiated richer tones with individual gain and sine, triangle, square,
  pulse and sawtooth waveforms. Pulse width is adjustable from 5 to 95 percent.
- Linear pitch sweeps and fixed-duration ADSR envelopes with linear or
  exponential curves. Standalone and timeline cues share rendering and
  interruptible generation. Existing tone formats and Classic sounds remain
  unchanged.

## [1.17.0] - 2026-10-09

### Added

- TGSpeechBox native breathiness, creakiness, brightness, jitter and shimmer
  controls, preserving the selected voice profile at their default values.
- Emacspeak ACSS voice styles for eSpeak NG, including native pitch-range
  support and automatic face voices, contributed by Arkadiusz Świętnicki.
  Explicit voice definitions retain priority.
- Named punctuation profiles, such as prose and proofreading, with saved
  overrides and selection through the negotiated client protocol. Existing
  `none`, `some` and `all` levels keep their meanings.
- Local configuration review and atomic saving for engine routing and overrides.
  Saving preserves unrelated fields, rejects stale revisions and takes effect
  after an explicit speech restart.

### Changed

- Include TGSpeechBox, its profiles and language data in the standard build,
  every generic archive and the Debian package. Retain separate helper processes
  and standalone downloads. Native build and release gates cover Linux, macOS
  and Windows on x64 and ARM64; new platform qualification awaits those checks.
- Remove the TGSpeechBox experimental label and pin its upstream `v-310` source
  to `25b0e1ae65fb87705f0870c724dc8c91f3abbeba`.

## [1.16.1] - 2026-10-08

### Fixed

- Prevent eSpeak speech from stopping partway through a line at faster speech
  rates. Word markers from successive native callbacks are now ordered before
  their audio is delivered, preserving complete speech and marker timestamps.

## [1.16.0] - 2026-09-30

### Added

- Negotiated palette-aware isolated character speech, preserving character
  speed, configured uppercase pitch and interruption while applying registered
  voice choices, fallback tuning, native parameters and playback receipts.

## [1.15.0] - 2026-09-28

### Added

- Review and edit punctuation through a negotiated local service used by the
  Emacsvox editor. Save preserves unrelated configuration and rejects stale
  file revisions; restarting speech remains a separate user action.

- Configure punctuation names independently for `none`, `some` and `all` in
  version-3 `config.json`, with sparse overrides and explicit preservation of
  the original character. Both workers, reset and recovery retain captured tables.

### Fixed

- Preserve the beginning of streamed speech when converting its native sample
  rate to 44.1 kHz. Resampler latency was incorrectly discarded as leading
  silence, cutting about 6–8 ms from common 22.05 kHz and 16 kHz helpers.

- Name curly and modifier apostrophes at `all`, alongside straight apostrophes,
  without requiring a configuration file. Add common Unicode quotes, dashes
  and other punctuation to the shipped tables; existing ASCII defaults and
  natural apostrophes at `some` remain unchanged.

## [1.14.0] - 2026-09-28

### Added

- Windows device output follows changes to the default playback device, including
  headphone switching. Interrupted speech is cancelled; fresh speech uses the
  recovered output without restarting speech engines.

- Save the existing audio backend, process channel and PulseAudio latency request
  in version-2 configuration. Launcher overrides retain priority, and speech
  reset restores each worker's effective startup channel.

- Configure the capital-letter pitch cue globally or per engine, including an
  off option that preserves ordinary pitch. Fallback uses the actual engine's
  setting; the existing absolute `1.5` cue remains the default.

- Save voice, rate, pitch, volumes, punctuation, CamelCase splitting and character
  speed in `speech.defaults`. Speech reset restores those saved values; client
  commands can override them again. Both lanes and recovery retain the same
  defaults, and exact speech diagnostics honor the applicable saved settings.

- Configure the maximum words per synthesis chunk in version-2 `config.json`.
  The default remains 15; accepted values are 1–100. Both speech lanes and
  recovered workers retain the same setting. The 15-second silence cap remains
  fixed.

### Fixed

- Preserve speech and sound onsets when device playback starts after idle.
  Rodio's queue could interpret the first 256 stereo frames as mono, stretching
  them to twice their duration. Keep the queue's stereo format stable through
  idle periods and Windows output replacement.

## [1.13.0] - 2026-09-28

### Added

- Register independently installed speech helpers through version-1 JSON
  configuration without rebuilding Omnivox. Local settings control engine
  preferences, exclusions, executable paths, arguments and timeouts.
- Share prepared engine settings across foreground and notification speech.
  Recovery keeps those settings; a deliberate restart reads configuration changes.
  Exact voice checks and previews also support registered helpers.

### Fixed

- Reject special files used as audio resources so a named pipe cannot stall
  audio loading and later speech.
- Reject non-finite numeric settings before they can produce invalid audio.
- Limit requested silences to 15 seconds, preventing oversized silence commands
  from exhausting the speech process's memory.
## [1.12.1] - 2026-09-23

### Fixed

- Speech continues after native voice segments that produce no audio, such as
  silent Markdown markup between ordinary text and a link.

## [1.12.0] - 2026-09-20

### Added

- Engine-described native voice controls for qualified Windows Eloquence and
  DECtalk runtimes, including DECtalk's 28 design-voice controls. Typed,
  bounded catalogues expose each runtime's supported values and defaults.
  Per-choice settings compose with common controls and explicit context;
  native readback verifies application before output, and independent requests
  restore their voice baseline.
- Negotiated `engine_voice_parameters_v1` support connects version-3 logical
  voice registration and strict private previews, timeline v5, marker v4,
  read-only planned/applied explanations, and helper protocol 6. Complete
  catalogues are cached per connection; queries do not load all models or
  restart speech. Existing protocol versions remain supported.
- A local voice-library service for reviewed Piper, Flite, MBROLA and RHVoice
  downloads, plus validated local Piper/Flite imports. Omnivox owns acquisition,
  hash checking, native validation and storage; Emacsvox supplies reviewed
  catalogues and the interface. Downloads and imports start disabled, outside
  versioned executable installations, without restarting speech or editing palettes.
- Separate installed, enabled and active voice state. Immutable activation
  candidates bind exact assets and index revisions. Owned local speech workers
  and retained Apply transactions support Emacsvox's explicit two-stream
  activation, verification and rollback; active-pointer publication requires
  matching evidence from both streams.
- Bounded native validation with memory budgets, deadlines, process-tree
  ownership and confirmed cleanup on Linux, Windows and macOS. Retained
  validation evidence and operation journals detect changed inputs and prevent
  conflicting work after unconfirmed cleanup. A separate supervisor can finish
  cleanup after manager loss; recorded complete cleanup can recover an
  interrupted operation without promoting it to successful validation.
- Reviewed removal of managed voice packages, including shared Piper-speaker
  impact, active/session/rollback reference protection and resumable partial
  cleanup. Removal preserves imported files, built-in voices, engine runtimes
  and saved physical-voice choices, and reports confirmed file bytes removed.
- Opt-in MBROLA English voice-library support for en1, us1, us2 and us3 through
  an isolated helper, private source-pinned eSpeak frontend and MBROLA child.
  Each selected database is verified before bounded buffered synthesis. This
  remains a development companion whose runtime and databases are excluded
  from generic release bundles; streaming and markers are not advertised.

### Changed

- Bundled eSpeak variants are available on demand for exact preview and ordinary
  speech, without enabling combinations or restarting workers. Base inventories
  stay compact. Existing physical IDs and startup configuration remain readable;
  missing variants cannot silently pass an exact preview as the base voice.
- Each managed Piper helper retains at most one model, loads it on demand and
  reuses it for that model's speakers. Failed model loads affect that model;
  Flite loads only enabled external files and can leave built-in SLT unregistered.
- macOS system voices deliver bounded PCM while synthesis is active. Cancellation
  wakes blocked producers and late callbacks cannot reach retired requests.
  Missing native completion fails explicitly; requests needing unsupported anchors
  retain buffered handling. Native markers and calibrated macOS rates are not claimed.
- Isolated letter navigation can start device playback after 40 ms of rendered
  audio, the existing three-window reserve, or earlier completion. Ordinary
  speech retains its existing reserve. This is buffered audio duration, not an
  added sleep; cancellation, marker ordering and queue bounds are retained.

### Fixed

- Restore macOS system-default speech when the voice selector is omitted,
  including `--dump-wav ""`. Explicit missing voices still fail instead of
  silently selecting the system default.
- Reduce DECtalk completion and short-letter startup delays by requesting finer
  Windows timer scheduling only during active synthesis and native cleanup.
  Idle helpers hold no timer request.
- Batch DECtalk custom controls with plain text after qualifying each preset
  once per helper, avoiding repeated pre-speech synchronization. Verify actual
  settings before output; embedded native commands retain conservative checks
  and invalidate cached presets.
- Reset DECtalk after streaming each utterance to reduce the delay before the
  next request. Failed reset or voice restoration prevents reuse until restart.
- Reuse up to four idle progressive PCM resamplers after clearing filter history,
  avoiding repeated sinc-filter construction without changing output quality.
- Wake waiting speech when isolated native work releases capacity, and release
  the admission lock before cancellation and timeout diagnostics.
- Preserve ordinary fallback speech when a managed engine lacks compiled
  support, a helper or valid runtime assets. Failed providers remain visibly
  unavailable; exact previews, exclusions, validation and Apply retain their checks.
- Contain Piper native construction/inference exceptions and clean up partial
  model loads. Preserve cancellation requested during delayed native startup.
- Confirm helper exit and reader completion before replacement; retain failed
  cleanup for retry and kill blocked helpers without waiting for their input writer.
- Order Windows helper cancellation with synthesis output. Reject ambiguous
  duplicate or unsupported helper request fields instead of dropping settings.
- Preserve final text bytes in MBROLA synthesis and reduce en1 startup overhead
  by verifying only its selected database and the bounded shared English frontend.
- Keep managed download cancellation responsive across slow connections,
  serialize native Windows voice paths consistently, and retain local earcon
  access in owned speech workers.

### Limits

- Engine runtimes, downloaded voices and their individual licences remain
  separate from executable releases. RHVoice needs a compatible user-supplied
  runtime; MBROLA remains explicitly configured development software.
- Native control availability depends on qualified runtime bindings. Other
  engines and older peers retain common controls with explicit degradation;
  strict customized previews cannot silently drop unsupported native settings.
- Further recovery after supervisor loss during native work and stronger
  power-loss durability remain follow-up hardening. Unresolved cleanup stays
  blocking. Native platform evidence and software timing do not establish
  acoustic onset or support for every runtime and voice.

## [1.11.0] - 2026-09-14

### Added

- macOS synthesis logs first and last PCM buffer timings, the native completion
  signal or fallback reason, and time until the bridge returns audio. These
  records share existing request identities to support latency comparisons.
- A manual Apple Silicon CI workflow compares baseline and candidate cold/warm
  speech timings using exact Samantha and eSpeak voices, preserving raw samples,
  native buffer logs, voice inventories, and build provenance.

### Fixed

- macOS speech reuses the process's voice inventory, engine descriptor, and
  native voice selections instead of querying Apple voices for each utterance.
  Restart Omnivox after installing voices to refresh the cached inventory.

## [1.10.0] - 2026-09-09

### Added

- Negotiated per-choice voice tuning composes shared settings, the selected
  physical voice's adjustments, and contextual overrides in that order.
  Each fallback attempt uses its own settings and native adapter defaults;
  duplicate physical selectors retain distinct choice identities.
- Version-2 logical-voice registration and private complete-voice previews,
  including auditions of a specific choice. Preview results distinguish audio
  accepted by playback from audio whose playback actually started.
- Version-4 presentation timelines preserve per-span context and support mixed
  legacy and layered voices, bounded multipart transport, and independent
  speaker and notification workers over the existing remote protocol.
- Version-3 playback markers identify the selected choice and physical voice
  when the first frame is consumed. Clients negotiate the complete
  `voice_choice_tuning_v1` bundle; older protocol versions remain supported.

### Fixed

- Failed synthesis attempts no longer leak native settings or effects into
  fallback voices. Effect state follows the committed voice choice and resets
  between legacy and layered runs.
- Partial progressive failures retain playback tracking until accepted audio
  settles, preserving accurate completion and started-voice evidence without
  replaying committed speech through another engine.
- Playback start and choice receipts are published together at the first
  consumed frame, with bounded metadata and encoded event sizes.

## [1.9.0] - 2026-09-08

### Added

- Negotiated complete-voice previews audition a private draft voice chain with
  its effective fallback policy, tuning, current rate, and disabled engines.
  Preview results identify the voices that supplied accepted audio without
  changing live logical voices or routing.
- Opt-in native PulseAudio output on Linux (`--audio-output pulse`) with
  persistent independent streams, bounded writes, adjustable latency requests,
  idle corking, stream-wide stop flushing, and timing/underflow diagnostics.
  WSLg can compare it with the existing ALSA path using a separate launcher.
- Linux development builds stage separate Eloquence/Outloud and DECtalk
  interfaces for user-installed native libraries. The helpers provide bounded
  progressive PCM and cancellation, report missing runtimes, and expose their
  English voices and six portable ACSS controls. Native ECI indexes provide
  exact anchors and word/sentence markers; DECtalk provides word-boundary
  anchors and word/sentence/phoneme markers.
- Opt-in WSLg trial tooling prepares separate Windows and Linux Emacsvox
  launchers, reports executable and configuration identities, and repeats
  process-scoped Linux buffer/shutdown probes. Measurements distinguish
  PulseAudio introspection from acoustic latency.
- Real SSH workstation acceptance tooling checks independent speech lanes,
  disconnect cleanup, reconnection, and recovery, with documented acceptance
  results and recovery guidance.

### Changed

- Updated GitHub Actions to Node 24 releases and selected the Visual Studio
  2026 Windows ARM64 runner explicitly. Compiled-cache keys now distinguish
  runner images so native builds are rechecked with the selected compiler.

### Fixed

- Native PulseAudio operation timeouts no longer permanently remove an audio
  lane: fresh speech can reopen its connection without replaying stale audio.
  Progressive output failures also retain speech-engine health instead of
  disabling working voices or retrying through the same failed output.
- Linux Eloquence and DECtalk announcements requiring capitalization cues or
  other timed actions can remain progressive instead of waiting for complete
  synthesis. Native timing precedes the corresponding PCM, including DECtalk's
  delayed index records.
- Rapid speech interruption could deadlock eSpeak's native cancellation and
  leave later speech queued indefinitely, reproduced during Dired navigation
  in the Linux WSLg trial. Cancellation now uses the synthesis callback and
  remains responsive when its bounded audio queue is full.

## [1.8.0] - 2026-09-06

### Added

- Native amd64 development Debian packaging via `make package-deb`, with
  computed system-library dependencies, matching eSpeak data, the RHVoice
  integration helper, source identity, and a package checksum.
- Release CI builds an amd64 `.deb` from the matching clean tag, includes it
  in the draft release and checksum manifest, and requires Ubuntu 24.04 and
  26.04 installation, synthesis, upgrade, and removal checks before publication.
- Preview: opt-in authenticated loopback workstation service for remote Emacs over SSH
  reverse forwarding. Speaker and notification connections own separate
  workers, expire without heartbeats, and discard speech on disconnect.
  Remote audio uses bundled icon identifiers under an explicit sound root.
- Configured helpers that fail at startup remain visible in engine inventory
  with their failure reason. The existing recovery command can rescan their
  runtime asynchronously after installation, without restarting speech or
  blocking fallback engines.
- Windows DECtalk discovery now also checks
  `%LOCALAPPDATA%\Omnivox\runtimes\dectalk\x86` for the user-installed DLL
  and matching dictionary. This stable installation location survives Omnivox
  upgrades; explicit overrides and existing portable locations retain priority.

### Fixed

- WAV playback and diagnostic audio wait for queued audio to finish instead of
  sleeping for a fixed duration. `--play-wav` honors the selected audio backend
  and reports load or queue failures through its exit status.
- Diagnostic checks and WAV exports now exit nonzero on synthesis, processing,
  output, or file-write failures. Raw WAV filenames remain distinct from the
  final output even when its name lacks a lowercase `.wav` extension.
- Diagnostics use the selected engine's advertised default voice when no voice
  is supplied, including DECtalk, Flite, and RuTTS. Explicit voice selections
  retain exact validation.
- Archive extraction rejects Windows drive-relative paths and alternate data
  streams on every host, and prevents existing links from redirecting writes
  outside the extraction directory.

## [1.7.1] - 2026-09-03

### Added

- Windows release archives now include the compiled 32-bit Eloquence and
  DECtalk bridge helpers, their GPL notice, and exact corresponding source.
  Their proprietary runtimes, dictionaries, and voices remain user supplied.

- TGSpeechBox now resolves caller-requested UTF-8 anchors exactly through its
  upstream index-aware DSP pull. Protocol-v5 helpers interleave those anchors
  with progressive PCM for capitalization tones and timed presentation
  actions; word, sentence, phoneme, and unrequested native-index markers remain
  unadvertised because the frontend does not provide truthful source ranges.

### Changed

- Replaced TGSpeechBox's provisional exponential rate mapping with a measured
  Adam `en-us` piecewise calibration against the Eloquence `v1` reference
  curve. Its native `4x` ceiling is exposed honestly from host rate `1.2`
  upward.

## [1.7.0] - 2026-09-03

### Added

- Added helper protocol v5 and an accepted bounded-progressive-synthesis
  architecture contract for incremental PCM, marker ordering, backpressure,
  cancellation, and safe fallback before first audio. The common Rust helper
  host and shared Windows C# host now stream opt-in canonical engine windows
  and preserve buffered behavior when an older protocol is negotiated.
- Added an explicit null audio backend for silent, faster-than-real-time server
  and diagnostic runs, plus first-class null-output support in the lifecycle
  benchmark tools and evidence metadata.
- Added bounded, duration-preserving post-synthesis chorus with persistent
  render-window state and explicit per-engine capability reporting.
- Added an experimental source-built TGSpeechBox formant companion with seven
  profiles, 22 languages, portable rate/pitch/pitch-range/volume
  controls, locked source and Windows x64 GNU staging, dual 44.1/22.05 kHz
  cached inventories for restart-only switching, non-blocking connection
  pre-warming, and explicit no-marker/provisional-rate capability reporting.
  Beginning with v1.7.0, it is published as a separate Windows x64 companion
  with deterministic packaging, native synthesis and routing verification, and
  a complete corresponding-source artifact. It remains outside generic
  archives and the Emacsvox bundle.

### Changed

- Updated the checksum-locked TGSpeechBox input from upstream `v-310b802` to
  the exact `v-310` branch snapshot at commit `f5ec247`, incorporating its six
  subsequent fixes and voice-data refinements without claiming an unpublished
  upstream release tag.

- TGSpeechBox now progressively emits bounded native DSP pulls at its default
  44.1 kHz rate under helper protocol v5. The main server relays those pulls
  through bounded isolation and playback queues, applies incremental trimming
  and effects, and starts markerless ordinary speech before synthesis finishes;
  the experimental 22.05 kHz mode keeps its existing whole-utterance resampling
  quality and remains buffered.
- TGSpeechBox now retains successfully configured language, profile, and
  eSpeak voice state across utterances instead of reloading the same language
  pack and selecting the same phonemizer voice twice for every request.
- Eloquence and DECtalk now forward bounded PCM directly from their native
  callbacks under helper protocol v5. The server progressively trims and
  processes speech, remaps native markers, and reserves their playback events
  before audio crosses each marker frame. Native mono PCM now passes through
  one continuous high-quality sinc converter instead of helper-local linear
  upsampling. DECtalk keeps one bounded native block in hand to accommodate
  markers its runtime reports a few samples late.
- Supported presentation anchors now stay progressive. Exact Eloquence anchors
  and DECtalk word-boundary aliases drive bounded incremental inserts,
  overlays, capitalization tones, semantic events, and truthful resolution
  diagnostics; routes without anchor support retain buffered rendering.
- RuTTS now converts successive native 10 kHz callback blocks through one
  bounded stateful sinc converter and emits canonical windows progressively
  under helper protocol v5. Older protocol peers retain whole-result buffered
  delivery, and marker-dependent timelines remain buffered because RuTTS does
  not expose synchronization markers.
- RHVoice and eSpeak NG now emit ordinary PCM progressively through their
  native callbacks. Anchored requests use each engine's native SSML mark API,
  report exact requested-anchor resolution before the corresponding PCM, and
  preserve caller UTF-8 word/sentence ranges across generated markup. Piper
  likewise forwards each native synthesis chunk progressively; its
  marker-dependent timelines remain buffered because libpiper exposes no
  synchronization markers.
- Flite now forwards bounded native synthesis callbacks through one continuous
  sinc converter. It publishes its complete native word-marker table before
  the first PCM window, keeps word-boundary anchored timelines progressive,
  and stops native synthesis on cancellation or output backpressure. Flite's
  process-global state is serialized across engine instances.

### Fixed

- Cancelling a progressive helper utterance after its playback consumer closes
  now drains and validates the stale protocol response instead of treating the
  expected closure as a broken transport. Cooperative helpers remain loaded
  for the next replaceable navigation request, avoiding repeated model or
  runtime initialization; genuine consumer and protocol failures still retire
  the helper.
- Interrupted tones now use a five-millisecond smoothstep fade to zero while
  queued tones are still discarded immediately, preventing rapid blank-line
  navigation from cutting a tone at an arbitrary waveform sample and further
  suppressing residual edge noise.
- Progressive playback now primes a real audio device with three non-empty PCM
  windows before attaching the source. Marker/event-only updates travel with
  the next audio window or terminal message instead of consuming that bounded
  reserve, reducing device starvation noise for low-rate streaming engines
  such as Eloquence and DECtalk. Null output remains immediate.
- TGSpeechBox's staged voice-inventory generator now negotiates protocol v5,
  preventing its cached streaming capability from disagreeing with the live
  helper descriptor.
- Draft Flite verification now installs Ubuntu 24.04's concrete ALSA runtime
  package instead of the obsolete virtual `libasound2` package name.

## [1.6.4] - 2026-09-02

This is the first published 1.6 release. Correction to the prepared v1.6.3
entry below: v1.6.3 was not published. Its workflow created a draft containing
stale Flite and RuTTS archives restored from build caches, so publication was
canceled before the draft-asset verification jobs completed. v1.6.0 through
v1.6.2 likewise published no release assets, as recorded below.

### Fixed

- Release jobs now upload and collect only archives matching the exact
  workspace version, and new pre-draft, post-upload, and final-publication
  gates require exactly the 24 documented archives plus `sha256sums.txt`, with
  no missing, duplicate, or stale assets.

## [1.6.3] - 2026-09-02

This is the first published 1.6 release. Correction to the prepared v1.6.2
entry below: v1.6.2 was not published. Its workflow stopped before draft
creation because a cross-platform Piper verifier selected each platform's
default diagnostic engine while requiring an eSpeak voice. v1.6.0 and v1.6.1
likewise published no release assets, as recorded below.

### Fixed

- Piper release verification now selects eSpeak explicitly when confirming
  that missing or corrupt Piper models leave the fallback engine usable on
  Linux, macOS, and Windows, with regression coverage for the command route.

## [1.6.2] - 2026-09-02

This is the first published 1.6 release. Correction to the prepared v1.6.1
entry below: v1.6.1 was not published. Its workflow stopped before draft
creation because the Piper verifier expected an exact-engine diagnostic to
fall back silently. v1.6.0 likewise published no release assets, as recorded
below.

### Fixed

- Piper release verification now requires missing and corrupt models to fail
  exact Piper diagnostics while ordinary discovery retains eSpeak, matching
  the server's exact-engine diagnostic contract instead of expecting silent
  fallback from an explicitly requested Piper engine.

## [1.6.1] - 2026-09-02

This is the first published 1.6 release. The `v1.6.0` workflow stopped before
draft creation because its clean source-packaging runners had not prepared the
locked Flite and RuTTS inputs. No v1.6.0 release assets were published.

### Fixed

- Flite and RuTTS corresponding-source release jobs now prepare and verify
  their checksum-locked upstream archives on their own clean runners before
  packaging; the matching local Make targets enforce the same prerequisite.

## [1.6.0] - 2026-09-02

### Added

- Added a standard-library cross-platform speech-rate audit that drives exact
  diagnostic engines through `--dump-wav`, measures raw and canonical WAV
  duration plus words per minute over repeated normalized rates, and can retain
  privacy-conscious JSON evidence without storing the spoken text.
- Added isolated RHVoice and Flite helpers with a shared bounded helper host.
  RHVoice loads a compatible user-installed 1.14-or-later 1.x C API runtime;
  Flite is reproducibly source-built from pinned v2.2 with only `cmu_us_slt`
  compiled in and optional local English `.flitevox` voice files.
- Added checksum-locked Flite source preparation, portable GCC/Clang/MSVC
  builds, atomic companion staging, full upstream licensing, provenance,
  payload checksums, real synthesis tests, and helper-session stress coverage.
- Added native Flite word-start markers and word-boundary resolution for
  caller-supplied synchronization anchors.
- Added dispatch-correlated, monotonic lifecycle telemetry for protocol
  admission, synthesis queue wait, engine attempts, audio queueing, first
  mixer-source consumption, and terminal playback without changing the marker
  or control protocols.
- Added a cross-platform cold/warm server benchmark for character, word, line,
  dense-action, multipart, and rapid-replacement workloads. Reports retain raw
  monotonic samples, build provenance, actual engines and physical voices, and
  p50/p95/p99 timing. Strict exact-voice selection and a KOI8-R-compatible
  Russian workload profile cover both RuTTS voices; a runtime preference option
  also exercises live policy replacement independently of startup selection.
- Added a bounded benchmark-suite plan runner that randomizes cross-engine order
  with a recorded seed, repeats complete runs, preserves separate raw reports
  and checksums, and refuses to overwrite an existing evidence directory.
- Added server-level stress tooling for interleaved replacement domains,
  ordered and urgent survivors, hard-stop recovery, marker and semantic-event
  ordering, exactly-once terminal history, and opt-in validated helper fault,
  fallback, and restart testing. Reports now retain exact physical voices;
  strict voice selection, runtime engine selection, and a Russian stress
  profile cover both RuTTS voices and registered Windows helpers.
- Added machine-readable helper soak reports with periodic health and
  cancellation probes plus working-set, private-byte, handle, thread, and CPU
  samples. Native Windows helper metrics are resolved conservatively from WSL;
  ambiguous processes are never sampled as evidence.
- Added opt-in server process-tree sampling to stress reports, including
  aggregate and per-executable steady-state resource summaries for the server
  and every helper descendant without storing executable paths.
- Added bounded repeated dispatch-time helper fault injection. Each cycle
  resolves the current dedicated child before acting, verifies exactly-once
  cancellation of outstanding work, proves the configured fallback, and then
  requires explicit recovery to the requested physical voice.
- Added tested diagnostic redaction that removes synthesis-text records,
  checkout and common user-home paths, process command lines, and Git filenames
  from default support bundles while retaining bounded lifecycle evidence.
- Bounded locked-input downloads and all release/source archive extraction by
  member count and uncompressed bytes; encrypted ZIP entries are rejected in
  addition to existing path, duplicate, link, checksum, and layout checks.
- Added an isolated, source-built RuTTS v6.3.3 companion with built-in male and
  female Russian voices, Unicode-to-KOI8-R conversion, rate, pitch, intonation,
  volume, bounded PCM, and cooperative cancellation handling. RuLex is not
  included.
- Added locked RuTTS source preparation, portable companion staging,
  deterministic binary and corresponding-source artifacts, provenance,
  licensing, relocation checks, and real helper-session acceptance tooling for
  a six-target Linux, macOS, and Windows release matrix.

### Fixed

- Normalized speech rates now use measured, monotonic per-engine curves for
  WinRT, eSpeak NG, Piper, RHVoice, Flite, RuTTS, and DECtalk, anchored to the
  established Eloquence English rate and a same-language Russian audit for
  RuTTS. Native limits remain explicit saturation points instead of causing
  unrelated midpoint speeds or WinRT's former sharp transition above `0.5`.
- Diagnostic actions now select an explicitly requested engine exactly instead
  of silently measuring a fallback. `--check` and `--dump-wav` also honor the
  CLI voice, rate, pitch, volume, and Piper-model settings.  Windows Eloquence
  and DECtalk helpers are accepted as initial server preferences and direct
  diagnostic engines.
- eSpeak voice discovery can now reuse a bounded, schema-checked inventory
  cache for verified content-addressed data, while mismatched, corrupt, custom,
  and system data safely fall back to native discovery.
- Optional helper engines now initialize concurrently with built-in discovery,
  preserving a complete deterministic first inventory without accumulating
  every helper's process-start latency during a fresh server launch.
- Empty helper audio chunks and marker batches are now rejected so content-free
  frames cannot indefinitely refresh synthesis progress timeouts. Helpers omit
  those response types when a synthesis has no audio or markers.
- Helper response collection now rejects PCM chunks received after the marker
  stream begins, enforcing the documented synthesis response ordering.
- Incomplete multipart timeline timeout and input-closure paths now have
  explicit regression coverage for their owned failed terminal identity.
- DECtalk cancellation received after request acceptance but before native
  dispatch now prevents synthesis instead of allowing the cancelled request to
  reach the native runtime.
- Flite companion development builds now link on Windows GNU targets despite
  the pinned runtime's Microsoft-style external inline declarations.

### Documentation

- Documented RHVoice installation/runtime discovery and the Flite SLT
  companion's installation, source build, optional voice files, platform
  acceptance, verification, licensing, and removal.
- Documented RuTTS installation, source builds, built-in voices, KOI8-R
  repertoire routing, manual stress notation, verification, licensing, RuLex
  exclusion, and removal.
- Recorded bounded Windows x64 GNU acceptance for both RuTTS voices, including
  exact server routing, cancellation, resource samples, mixed queues, hard
  stops, repeated helper death, eSpeak fallback, and explicit recovery.

## [1.5.1] - 2026-09-01

### Changed

- Moved the GPL-2.0-or-later Eloquence and DECtalk capture-helper source,
  shared protocol host, build targets, and source-contract tests into Omnivox.
  Emacsvox continues to own the pinned WSL bundle build and deployment.

### Fixed

- Eloquence and DECtalk helpers now negotiate and report missing, malformed,
  wrong-architecture, or incomplete user-supplied runtimes as `not_available`
  instead of exiting before the helper protocol starts. Native DLL loading is
  restricted to validated absolute x86 images, required exports, the selected
  DLL directory, and System32.
- Draft Piper verification now installs the complete generic release payload
  beside the companion, so missing or corrupt model tests exercise the packaged
  eSpeak fallback rather than a build-tree data path. Recovery publication now
  also evaluates after its intentionally skipped build ancestors.

### Documentation

- Documented the complete Eloquence and DECtalk runtime requirements and
  installation paths, including the durable DECtalk release and a separately
  labelled newer development build without treating it as a distributable or
  default-pinned runtime.

## [1.5.0] - 2026-08-31

### Changed

- Reduced the Eloquence helper's synthesis idle timeout from three seconds to
  500 milliseconds so a wedged native synchronization call reaches configured
  fallback promptly.
- Server startup now retains every available built-in engine in the runtime
  registry. In particular, macOS keeps both AVSpeechSynthesizer and eSpeak NG;
  Piper-enabled builds register a configured Piper helper without requiring it
  to be the selected startup engine.
- Standard Makefile and generic release builds now enable Piper helper
  discovery in the main server without linking or packaging Piper native code.
- Migrated the experimental Piper helper from the archived custom C++ bridge to
  the vendored maintained libpiper v1.7 C API. Piper now consumes chunked float
  audio and observes cancellation between chunks while retaining process
  retirement for blocked native calls.
- Piper-enabled servers now prefer an isolated `piper/` companion directory,
  while retaining the explicit helper override and legacy adjacent-helper
  lookup. The helper prefers the matching eSpeak data inside that directory.
- Added atomic Linux x64 Piper companion staging with relative native-library
  lookup, matching eSpeak data, notices, provenance, and payload checksums.
- Piper's Linux x64 build now verifies locked eSpeak NG, Sonic, and ONNX
  Runtime archives before CMake uses them and supports repeat builds with
  network access disabled.
- Added deterministic `omnivox-VERSION-piper-linux-x64.tar.gz` construction
  and fail-closed verification of its layout, checksums, provenance,
  architecture, dynamic linkage, relocation, and optional real synthesis.
- Added checksum-locked Piper native-input manifests for Windows x64 and
  macOS ARM64/x64, including safe ZIP extraction and Windows-compatible
  materialization of the eSpeak source link.
- Generalized Piper companion staging for the Windows x64 and macOS
  ARM64/x64 helper and library layouts, with native PE or Mach-O validation.
- Generalized deterministic Piper packaging and relocated-runtime verification
  for Linux x64, Windows x64, and macOS ARM64/x64 native artifacts.
- Added a manual, non-publishing native-runner workflow; Linux x64, Windows
  x64, and both macOS architectures now build and stage, recheck locked inputs,
  verify relocated deterministic archives, synthesize real audio, exercise a
  persistent 25-request session, and cancel an in-flight request without stale
  output.
- Completed native Windows x64 Piper build and staging, including offline input
  rechecks and PE validation.
- Locked a trained-from-scratch English test model whose model card declares a
  public-domain LibriVox dataset for CI-only synthesis, without adding or
  recommending the model in release artifacts.
- Added a deterministic Piper corresponding-source artifact containing the
  exact committed source, locked Cargo dependency sources, all native build
  inputs, and the corresponding ONNX Runtime source, with exhaustive manifest,
  Git-tree, input-lock, model-exclusion, and offline-Cargo verification.
- Gated tag releases on four native Piper companion builds, exact draft-asset
  synthesis, and corresponding-source verification.

### Fixed

- Kept the Piper helper's libpiper eSpeak runtime separate from the main
  server's eSpeak backend, preventing ELF symbol interposition from crashing
  Linux synthesis.

### Documentation

- Corrected the documented release matrix, archive installation steps, engine
  registration behavior, CLI diagnostics, logging retention, and Piper build
  limitations.
- Added complete Emacspeak setup and legacy line-protocol references.
- Added control, timeline, marker-event, and helper-protocol examples that are
  checked against the public Rust wire types in the test suite.
- Added the missing root MIT license and a component map that distinguishes
  Omnivox source licensing from adapter, eSpeak-linked binary, Piper, and
  proprietary-runtime terms; future binary archives include and validate both
  project licensing files.
- Moved maintained references and protocols under an indexed `docs/` hierarchy,
  with active plans and historical notes clearly separated from shipped
  behavior.

## 1.4.1 - 2026-08-30

This was the first published 1.4 release. The `v1.4.0` workflow created a draft
release but did not pass native archive verification; that draft was
superseded by `v1.4.1` and its assets should not be used.

### Added

- A versioned control protocol for engine inventory, logical-voice
  registration, runtime routing policy, recovery probes, and exact voice
  previews.
- Deterministic multi-engine routing with text-repertoire fallback, persistent
  health circuits, and recovery across eSpeak NG, WinRT, AVSpeechSynthesizer,
  and configured helper engines.
- Structured presentation timelines with speech spans, inserted and overlaid
  audio, tones, silence, semantic events, persistent effects, multipart
  version 3 transport, replacement domains, and tracked terminal status.
- Playback-synchronized engine markers, requested anchors, action-resolution
  events, and style-degradation events where the selected engine supports
  them.
- A versioned out-of-process helper protocol used by the optional Eloquence,
  DECtalk, and Piper integrations.
- Rotated persistent diagnostics with bounded retention and opt-in synthesis
  text logging.

### Changed

- Bounded protocol admission, synthesis handoff, reporting queues, timeline
  resources, and prepared audio to contain malformed or excessive work.
- Isolated uncancellable native synthesis and strengthened helper cancellation,
  failure recovery, and stale-output suppression.
- Staged the exact generated eSpeak NG runtime data and third-party notices
  beside supported builds and in every binary release archive.
- Added native CI build, test, Clippy, package, relocation, architecture,
  voice-discovery, and WAV-synthesis verification for five release targets.

### Fixed

- Kept the macOS command-line process alive while asynchronous native synthesis
  is active.
- Corrected punctuation boundaries, capitalization presentation, cancellation
  fades, voice identity normalization, and several structured-timeline timing
  and replacement races.
- Added recovery for a draft release whose native verification needs to be
  rerun without rebuilding or replacing its uploaded assets.

[Unreleased]: https://github.com/bartbunting/omnivox/compare/v1.20.0...HEAD
[1.20.0]: https://github.com/bartbunting/omnivox/compare/v1.19.2...v1.20.0
[1.19.2]: https://github.com/bartbunting/omnivox/releases/tag/v1.19.2
[1.19.1]: https://github.com/bartbunting/omnivox/releases/tag/v1.19.1
[1.19.0]: https://github.com/bartbunting/omnivox/releases/tag/v1.19.0
[1.19.0-pre.6]: https://github.com/bartbunting/omnivox/releases/tag/v1.19.0-pre.6
[1.19.0-pre.5]: https://github.com/bartbunting/omnivox/releases/tag/v1.19.0-pre.5
[1.19.0-pre.4]: https://github.com/bartbunting/omnivox/releases/tag/v1.19.0-pre.4
[1.19.0-pre.3]: https://github.com/bartbunting/omnivox/releases/tag/v1.19.0-pre.3
[1.10.0]: https://github.com/bartbunting/omnivox/compare/v1.9.0...v1.10.0
[1.9.0]: https://github.com/bartbunting/omnivox/compare/v1.8.0...v1.9.0
[1.8.0]: https://github.com/bartbunting/omnivox/compare/v1.7.1...v1.8.0
[1.7.1]: https://github.com/bartbunting/omnivox/compare/v1.7.0...v1.7.1
[1.7.0]: https://github.com/bartbunting/omnivox/compare/v1.6.4...v1.7.0
[1.6.4]: https://github.com/bartbunting/omnivox/compare/v1.6.3...v1.6.4
[1.6.3]: https://github.com/bartbunting/omnivox/compare/v1.6.2...v1.6.3
[1.6.2]: https://github.com/bartbunting/omnivox/compare/v1.6.1...v1.6.2
[1.6.1]: https://github.com/bartbunting/omnivox/compare/v1.6.0...v1.6.1
[1.6.0]: https://github.com/bartbunting/omnivox/compare/v1.5.1...v1.6.0
[1.5.1]: https://github.com/bartbunting/omnivox/compare/v1.5.0...v1.5.1
[1.5.0]: https://github.com/bartbunting/omnivox/compare/v1.4.1...v1.5.0
[1.4.1]: https://github.com/bartbunting/omnivox/compare/v1.3.0...v1.4.1
