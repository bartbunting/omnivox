# Omnivox Roadmap

**Reviewed:** 2026-10-23.
This is the outstanding backlog. [Status](STATUS.md) records current coverage,
[architecture](ARCHITECTURE.md) describes implementation, and the
[evidence index](benchmarks/README.md) links observations and comparisons.
Follow the [documentation guide](DOCUMENTATION-GUIDE.md) for proposal lifecycle.

## Direction

Keep interactive speech bounded and responsive across engines and platforms.
Preserve predictable fallback, independent speech lanes, cancellation, source
identity and truthful completion. Engine capabilities and qualification can
vary; a port or a passing unit suite is not complete native/audible acceptance.

## Feature backlog

Outstanding items are listed without a priority ranking:

- **Responsive Linux speech under WSL:** complete matched-build listening,
  physical command-to-sound/stop-to-silence comparisons and longer-running
  acceptance of the implemented native PulseAudio backend.
- **Streaming macOS system voices:** complete real Emacsvox listening and
  physical latency/cancellation acceptance of the implemented callback streaming.
- **Voice selection and installation assistance:** extend native and fresh-client
  acceptance, interrupted-operation recovery and operating-system voice setup.
- **Audio-device selection and recovery:** extend physical-device qualification
  and qualify macOS selection/follow-default recovery. Linux native PulseAudio
  selection and reconnection pass with two independent virtual sinks. Physical
  speaker and headset listening remains open.
  Windows discovery, exact-ID selection and independent live Apply are implemented
  under [ADR 0020](adr/0020-audio-output-device-selection.md), with a paired
  Emacsvox editor, separate Save and retained worker recovery.
  [Native/WSL evidence](benchmarks/2026-11-13-audio-device-selection.md) covers
  the full development payload. Windows device switching and Left/Right
  [listening are accepted](benchmarks/2026-11-13-audio-device-listening.md);
  physical unplugging and broader hardware/platform coverage remain open.
  The [1.19 testing prerelease](benchmarks/2026-11-14-1.19-prerelease-publication.md)
  passes native Intel/Apple Silicon build and synthesis gates. CoreAudio physical
  device operation and listening await a [Mac user test](guides/macos-audio-devices.md).
  Windows follow-default recovery is implemented under
  [ADR 0010](adr/0010-windows-default-output-recovery.md), with a successful
  [physical headphone-switching check](benchmarks/2026-09-28-1.14-candidate.md#manual-headphone-follow-up).
  The [delivery plan](plans/audio-device-selection.md) tracks the approved Rodio
  upgrade and [accepted selection policy](adr/0020-audio-output-device-selection.md).
  Broader device and listening coverage remains separate work.
- **Speech and audio doctor:** explain the selected executable, backend, device,
  engine, voice, fallback reason, buffer settings, and recovery action.
- **Richer generated tones:** runtime support shipped in 1.18.0. Emacsvox has
  individual gain, presets and a shared editor for spelling, capitalization and
  pitch-based indentation. Windows development-runtime and shared-editor
  listening acceptance are recorded. The [delivery plan](plans/richer-tones.md)
  tracks destination-specific listening and broader platform and acoustic
  checks. Personal rule tones use the shared editor, and duration-coded
  indentation has adjustable base and per-column times.
- **Orca speech backend:** local Orca main includes word progress for matching
  accessible text and supervised worker cleanup on Linux and across WSL.
  Daily listening and upstream review remain open. See the
  [delivery plan](plans/orca-backend.md).
- **Reliable remote workstation setup:** extend outage, interactive,
  matched-release, and macOS coverage before graduating the preview.
- **Portable speech and output profiles:** switch voice/rate/routing preferences
  and Windows-versus-Linux launch choices without carrying incompatible runtime
  paths between platforms.
- **Omnivox pronunciation dictionaries:** per-language and per-application
  corrections that preserve original-text offsets for markers and navigation.
- **Punctuation acceptance:** named profiles, discovery and Emacsvox mode/buffer
  selection are implemented; server support shipped in 1.17.0. Complete the
  listening and native-platform acceptance in the
  [punctuation plan](plans/punctuation-configuration.md), keeping automated text
  and lifecycle checks distinct from audible results.
- **A `most` punctuation level:** still deferred. Define its shipped
  table, negotiate support across both workers, and specify old-server fallback
  before extending saved settings, commands and the Emacsvox editor. Preserve
  the existing three levels; apostrophes remain at `all` by default.
- **Linux ARM64 main-server distribution:** native runtime acceptance and
  main-server archives/Debian packages, beyond existing ARM64 companion coverage.
- **Another compact neural engine:** evaluate an isolated sherpa-onnx helper,
  including Kitten Nano, against latency, cancellation, memory, intelligibility,
  and model-licence requirements.
- **[Synthesisers to implement](#synthesisers-to-implement)** include
  Keynote Gold, Klatter and Glottis TTS.
- **[Synthesisers to investigate](#synthesisers-to-investigate)** include
  Eloquence alternatives, new formant engines and revived classic voices.
- **Retire OpenEVV from Omnivox and Emacsvox.** Remove Windows and Linux
  engine registration, launch options, helper support and editor settings.
  Preserve Eloquence support and voice transfer between Eloquence and Clarus.
  Check that saved OpenEVV choices remain readable, report the engine as
  unavailable and allow ordinary speech to use the next available fallback.
  Keep the [historical comparisons](benchmarks/README.md) for reference.

The earlier companion-manager proposal is part of voice installation assistance.
The earlier first-speech/navigation-latency proposal is part of responsiveness
and the cross-platform evidence work below. Existing engine hardening remains a
release requirement throughout this feature work.

### Synthesisers to implement

- **Keynote Gold** — Start with English [BeSTspeech C89](https://github.com/joshknnd1982/bestspeech-c89).
  Stream audio, support Stop and report index marks. Compare pronunciation
  and voice controls with [OpenBST](https://github.com/Mudb0y/openbst).
  Resolve the terms for the original speech tables before redistribution.
- **[Klatter](https://github.com/SaqibS/klatter)** — Request audio in small
  blocks and support cancellation during text processing and playback.
  Verify that word markers point to the original text when the engine
  expands numbers and abbreviations.
- **[Glottis TTS](https://github.com/rommix0/glottis-tts)** — Stream English
  speech, expose the voice presets and support interruption. Check mark
  timing and compare consonant clarity across voices at high rates.

Compare all three with Clarus and DECtalk using the same
[listening and interruption checks](#synthesisers-to-investigate).
Review the code and data terms for each engine before packaging it.

### First delivery slice

The [WSLg comparison workflow](guides/wsl-audio-comparison.md) and opt-in native PulseAudio
backend are implemented. Remaining work is matched-build listening and physical
command-to-sound/stop-to-silence measurement, sustained navigation, competing
workload and long idle/resume transitions. Investigate recurrence of the
[shared WSLg bridge stall](experiments/2026-09-07-native-pulseaudio.md#shared-wslg-bridge-stall-after-the-recovery-fix).
Keep the backend opt-in. Consider a Windows WASAPI PCM-output helper only as a
separate proposal if the shared RDP path remains unreliable.

### macOS native voice streaming delivery slice

[Callback streaming](engines/macos.md) is implemented and has native
Intel/Apple Silicon and null-output checks. Complete real Emacsvox listening,
physical onset and stop-to-silence comparisons across voices, both lanes,
short navigation, long utterances and repeated cancellation. Retain bounded
backpressure, late-callback cleanup and no fallback after audio commitment.
Investigate native markers separately and advertise only verified capabilities.

### Remote workstation delivery slice

[Real SSH acceptance](experiments/2026-09-07-remote-ssh.md) covers Windows
DECtalk device/null and Linux eSpeak null output. Before graduating preview,
collect listening, longer outages, sleep/resume, interactive editing,
matched-release payload and native macOS evidence. Preserve two-lane recovery
without replay and the [documented setup](guides/remote-speech.md).

### Voice installation scope

[Managed installation, enablement, Apply/rollback and removal](guides/voice-management.md)
are implemented. Extend native and fresh-client acceptance across providers and
platforms; keep Windows component checks, full server/runtime checks and audible
acceptance distinct. Complete native macOS removal and broader spoken interaction
checks. Preserve disabled installation, imported ownership, active/rollback/session
references and both workers' correlated acknowledgements.

Further recovery work must reconcile incomplete worker records and interrupted
Apply using verified ownership, including provider-specific boot/process-tree
identity. Missing cleanup stays blocking; no force-clear or PID-based recovery.
Power-loss durability, partial publication reconciliation, retention/garbage
collection and download resume/update remain separate work.

Extend operating-system voice installation assistance through actual WinRT/macOS
inventory and synthesis. Keep RHVoice runtime acquisition separate from managed
data; proprietary engines retain user-supplied runtimes. Additional catalogues
need reviewed provenance and terms under [ADR 0007](adr/0007-managed-voice-lifecycle.md).

### Extensible engine registration

[Configuration version 1](reference/engine-configuration.md) and its accepted
first implementation slice are complete under
[ADR 0008](adr/0008-extensible-engine-registration.md). Independently installed
helpers can register without rebuilding Omnivox. Local settings govern selection;
both speech workers share prepared settings and retain them through recovery.
The [acceptance audit](benchmarks/2026-09-28-engine-framework-audit.md) maps all
16 requirements to tests and Linux/Windows process evidence.

Broader native engine qualification remains separate. External-helper process
checks now also pass on both Macs in the [1.13 candidate checks](benchmarks/2026-09-28-1.13-candidate.md).
The [language plan](plans/language-routing.md) tracks mixed-language documents and
iPhone qualification after the desktop reading-language increment. Local configuration review and atomic saving, including an Emacsvox
editor, are implemented; activation still requires explicit restart. Live reload,
per-helper environment settings and executable installation remain outside the
completed scope.

### Audio-output scope

Evaluate Windows shared-mode WASAPI latency/device recovery, native PulseAudio
under WSLg, and PipeWire/PulseAudio/ALSA on ordinary Linux. The
[Rodio 0.23/CPAL 0.18.2 migration](plans/audio-device-selection.md) retains existing
backend features; new backends still need compatibility and packaging review.
Preserve canonical PCM, host mixing, bounded buffering and truthful
markers. Measure physical output, underruns, device changes and competing load.

## Latency and lifecycle evidence

- Select matched before/after baselines from [retained evidence](benchmarks/README.md).
  Extend character, word, line, dense-action, multipart and replacement workloads
  across real platforms. Preserve raw samples, exact voice/build identity and
  p50/p95/p99; qualify source timing separately from acoustic onset.
- Extend correlated client/admission/synthesis/playback observations to physical
  output where a truthful measurement is possible. Profile converter startup
  without weakening continuous-sinc quality or source mapping.
- Maintain replacement-domain, hard-stop, stale-event and helper-death stress.
  Investigate the Linux null-output Flite dispatch-fault timeout reproduced on
  v1.7.1 and a development build with `--iterations 10 --stop-every 4
  --fault-mode dispatch --fault-count 2`; idle-helper fault/recovery passes do
  not close this case.
- Measure multi-hour memory, helper working sets, handles, threads, CPU, decoded
  cache growth and quarantine capacity. Define workload-specific release
  thresholds from matched evidence rather than historical unit-test counts.
- Maintain malformed-input, saturation, multipart timeout and partial-write
  coverage with protocol changes. Never overwrite an earlier measurement pack.

## Engine hardening

- Broaden repeated Windows WinRT/Eloquence/DECtalk cancellation, crash, recovery
  and resource measurements.
- Maintain [Piper release gates](engines/piper.md#release-maintenance) for dependency
  updates; additional target architectures need native acceptance.
- Broaden macOS cancellation and investigate marker support without claiming
  precision unavailable from the native API.
- Extend RHVoice runtime qualification beyond Linux/Windows x64, prioritizing
  Linux ARM64. Compile-only platforms remain unqualified until native checks pass.
- Audit live multilingual routing and text repertoires, plus Linux ECI/DECtalk
  and macOS speech-rate calibration.
- Extend RuTTS cold-onset, high-rate intelligibility and multi-hour memory
  evidence beyond companion release gates. RuLex needs a separate provenance,
  database, licensing and cross-platform decision.
- Preserve eSpeak's Unicode fallback, native anchors and original UTF-8 mappings.
  Investigate the [dense-marker failure](benchmarks/2026-09-28-host-chunk-configuration.md#pre-existing-dense-marker-failure)
  reproduced on both the pre-change release executable and the configurable
  chunk-size build; eSpeak reports 14 of 15 requested anchors after partial audio.

## Deployment and user diagnostics

- Decide Linux ARM64 generic-server runtime/artifact coverage and evaluate a
  broader Linux ABI baseline than Ubuntu 24.04.
- Define signing/provenance verification for Windows/macOS releases.
- Improve explanations of selected executable, engine, voice, routing, fallback,
  output device and recovery while keeping full speech text explicitly sensitive.
- Let a client ask Omnivox to keep one utterance out of text logs, even when
  [synthesis text logging](guides/diagnostics.md) is on. Speak the full text
  requested for review, including visible command arguments. Preserve timing,
  dispatch IDs and error categories for diagnosis. Check that local and remote
  workers omit the text from logs, including on retries, fallback and errors,
  and that the next utterance follows its own logging policy. Define how a
  client learns whether the worker supports this request. Client diagnostics
  such as Emacsvox speech logs need the same protection at their own boundary.
- Complete Homebrew upgrades between upstream versions and audible Emacs use;
  formula updates remain explicit. Automatic update PRs are only a future option.
- Complete fresh Voice Workbench Apply/undo, compatibility and divergent
  main/notification inventory acceptance in Emacsvox.

## Low-priority maintenance

- **Review shared local and remote speech startup:** revisit when other startup
  or recovery work touches these paths. Most speech handling is already shared;
  the expected benefit is a small cleanup. Compare repeated worker-start and
  startup-timeout handling in [local ownership](../omnivox-cli/src/voice_local.rs)
  and [remote connections](../omnivox-cli/src/remote.rs), plus Emacsvox's checks
  that workers received the expected settings. Extract common steps only where
  that makes the code easier to understand and test. Keep the existing
  connection methods, remote authentication and access limits, local recovery
  records, and confirmed process cleanup. A broad unification project has no
  demonstrated benefit. Any cleanup needs local and remote startup, failure,
  recovery and independent notification-speech checks.
- **Make remote worker retirement explicit:** when startup or recovery next
  changes, give remote cleanup a deadline and a checked result, retaining
  ownership if child-process or pipe cleanup cannot be confirmed. The remote
  path currently ignores termination errors and waits without a deadline;
  local ownership already checks cleanup. A normal disconnect hang has not
  been established, so this is deferred hardening rather than a confirmed
  outage. Test failed termination, surviving descendants, blocked pipes,
  service shutdown and both speech lanes on Linux and Windows. Keep the
  existing rule that a replacement waits for confirmed cleanup; share small
  ownership utilities only where they simplify these checks.

## Explicit future proposals

- **sherpa-onnx, Inflect Micro and Kitten Nano:** evaluate one isolated adapter,
  with model load/onset/completion latency, callback cadence, cancellation,
  memory, high-rate intelligibility and source-marker limits. Review runtime
  and model provenance/terms independently. The [Kitten and Piper
  comparison](benchmarks/2026-12-12-kitten-chunks.md) found that shorter
  host requests started playback sooner. [One-word requests kept Kitten
  loaded after Stop](benchmarks/2026-12-12-kitten-interruption.md) in six
  matched trials. Measure how quickly Kitten can cancel multiword speech
  and verify intelligibility at speed.
- **Multiple instances of one engine:** first establish repeated persistent
  helper failures through long-session evidence. Only then define per-instance
  identity, health, retry and duplicate-output rules.
- **Speech Dispatcher:** resolve external-playback capabilities and lifecycle
  in [the feasibility proposal](plans/speech-dispatcher.md) before implementation.
- **Multi-device output:** define explicit-device/follow-default ownership,
  notification separation, fallback and reconnect as part of audio-device work.
- **Remote expansion:** broader exposure needs a new boundary review; preview
  qualification alone does not authorize network, resource or multi-user changes.
- **Additional effects:** preserve marker and terminal semantics when duration
  changes or output repeats.

### Synthesisers to investigate

Compare candidates with Clarus and [TGSpeechBox](engines/tgspeechbox.md) on the same
characters, filenames, code, punctuation and prose. Listen at 300, 450 and
600 words per minute where achievable. Record actual rates, time to first
sound, stop to silence and time to hear a replacement after interrupting a
long passage. Check that markers still match the original text.

Review the terms for code, dictionaries, tables and firmware separately
before distribution.

#### Eloquence alternatives and new formant engines

- [Clarus](https://github.com/Mudb0y/clarus) offers editable speech rules
  and [documented language data sources](https://github.com/Mudb0y/clarus/blob/main/NOTICE).
  [Development builds](engines/clarus.md) include a helper under
  [ADR 0022](adr/0022-bundled-clarus.md). Review the pinned data before
  redistribution and qualify cancellation, recovery and marks on each target.
  Its optional ECI interface is deprecated. Use the [Windows comparison](benchmarks/2026-12-23-clarus-windows.md)
  as a baseline for restarting speech after Stop.
- [ReLoq C](https://github.com/hozosch/Reloq-C) uses Apple Eloquence as a
  reference. Compare pronunciation, pauses and intonation with Clarus.
- [SharpVox TTS (KonTalk)](https://github.com/dectalk/SharpVoxTTS) draws
  on TGSpeechBox's high-rate work. Compare consonant clarity at speed.

#### Classic voices

- Test [OpenTV](https://github.com/RetroBunn/OpenTV) for native 64-bit
  Centigram TruVoice playback and interruption.
- Measure start-up and replacement delays with the original firmware in
  [DoubleTalk PC](https://github.com/daiverd/doubletalk-pc) and
  [DECtalk DTC-01](https://github.com/borris84/dectalk-dtc01).
- Check which components still need emulation or a user-supplied runtime in
  [S60Klatt](https://github.com/hozosch/S60Klatt) for Nokia speech,
  [Infovox 230](https://github.com/joshknnd1982/infovox) and
  [SmoothTalker](https://github.com/joshknnd1982/smoothTalker-sbaitso).

#### Forks, drivers and audio processing

- Review the [Russian OpenEVV fork](https://github.com/nikkov199525/openevv)
  for stress rules and [OpenEVV SAPI5](https://github.com/joshknnd1982/OpenEvv-sapi5)
  for its use of eSpeak NG to support additional languages.
- Use [Eloquence 64](https://github.com/fastfinge/eloquence_64) to compare
  engines in NVDA. Try [Eloquence Contours](https://github.com/Nick6489/eloquence-contours)
  separately to hear how processing changes the same source audio.
- Review how [Retro TTS Pack](https://github.com/devinprater/retro-tts-pack)
  keeps legacy engines ready between Speech Dispatcher requests on Linux.

### Host configuration follow-up

The bounded word limit and saved speech defaults are implemented in
[configuration version 2](reference/engine-configuration.md#configuration-version-2).
Reset restores the saved speech baseline under
[ADR 0009](adr/0009-local-speech-preferences.md#keep-speech-defaults-and-host-policy-distinct); client commands can override it again.
The [capital-letter cue](reference/engine-configuration.md#capital-letter-pitch)
also supports a global pitch, engine overrides and an off option. Saved
[audio output choices](reference/engine-configuration.md#audio-output-settings)
cover the existing backend, channel and PulseAudio latency request. Launcher
choices retain priority and reset restores each worker's startup channel.

The remaining configuration work is:

- **Lightweight preference reload:** [ADR 0017](adr/0017-independent-host-preference-reload.md)
  accepts independent per-worker installation while retaining coherent requests
  and native ownership. The [resident punctuation delivery](benchmarks/2026-11-10-resident-reload.md)
  adds local stdio reload/status and paired client integration; the
  [wider host preference delivery](benchmarks/2026-11-10-host-preferences.md)
  adds capital pitch, chunking and saved Reset defaults. Paired
  [retained recovery](benchmarks/2026-11-10-retained-recovery.md) handles confirmed
  worker retirement and broken saved settings while preserving the peer.
  [Native receipt verification](benchmarks/2026-11-10-retirement-receipts.md)
  closes lost-reply ambiguity without bypassing missing cleanup.
  [Minimal emergency speech](benchmarks/2026-11-10-emergency-speech.md), accepted
  under [0018](adr/0018-minimal-emergency-speech.md), separates emergency admission
  from damaged management state while retaining native proof and old claims.
  [Prepared emergency startup](benchmarks/2026-11-10-deferred-start.md) reduces
  recovery time and the measured source gap by preparing before old retirement.
  The opt-in [Linux native guard](benchmarks/2026-11-10-guard-integration.md)
  connects independent cleanup to the paired client without TCP or another speech
  hop. Its startup cost and remaining platform qualification remain explicit.
  [Windows native testing](benchmarks/2026-11-10-windows-guard-qualification.md)
  found job-accounting zero can precede helper process-handle completion. The bounded
  [creation-handoff experiment](benchmarks/2026-11-10-guard-handoff-and-preparation.md)
  establishes actual-handle completion for Flite and concurrent creation.
  [ADR 0019](adr/0019-windows-native-creation-ownership.md) accepts the creation
  boundary; its [Rust components](benchmarks/2026-11-10-windows-owned-creation.md)
  pass native tests. The [integrated Windows prototype](benchmarks/2026-11-10-windows-creation-integration.md)
  established explicit guarded eSpeak/Flite, with actual process completion,
  independent recovery and direct speech pipes. The
  [multi-engine follow-up](benchmarks/2026-11-10-windows-multi-engine.md) adds
  WinRT, RuTTS, TGSpeechBox, Eloquence, DECtalk and RHVoice on Windows x64.
  Qualify the remaining engines and listening before broader adoption;
  ordinary reload remains independent. Concurrent control-bridge preparation
  now also applies to ordinary startup; source-gap and operation-time evidence
  remain distinct. The [replacement and handover follow-up](benchmarks/2026-11-10-replacement-and-handover.md)
  resolves the measured Flite replacement penalty and foreground
  handover delay; real-output listening remains before broader adoption.
  The [plan](plans/lightweight-preference-reload.md) tracks remaining acoustic/platform
  qualification and recovery hardening.
- **Retained session work:** preserve the accepted session experiment at
  `7879419`, including native cleanup guards and managed activation. Its global
  preference commit is no longer required for ordinary reload. Reuse proven
  lifetime protections where they improve recovery; measure any new lifecycle
  manager separately from the speech path. The earlier branch copy of
  [0011](adr/0011-session-configuration-and-reload.md) is historical proposal text;
  [0017](adr/0017-independent-host-preference-reload.md) links the accepted session
  decisions and defines the superseded preference requirements.
- **Per-helper environment:** extend the existing registration backlog when a
  helper needs separate runtime settings; preserve private values and immutable
  recovery rather than adding another discovery path.

Keep the 15-second requested-silence cap, protocol/message limits, native rate
calibration, process ownership and cancellation watchdogs fixed. Playback reserve
and silence trimming require measured audio work under their existing decisions,
not a general configuration switch. Log location and retention belong to the
Emacsvox launcher; its settings screen remains Emacsvox work.

## Experimental ideas

Feasibility work below is outside the feature backlog and does not establish
platform support or implementation approval.

### iOS remote speech receiver over Tailscale

Explore an iPhone app that synthesizes and plays speech for Emacsvox running
on another machine. Both devices join the user's tailnet; Emacsvox connects
over TCP to the phone, sending text and speech instructions while synthesis
and playback remain on iOS. Tailscale supplies the encrypted network path
without an SSH tunnel. Retain application authentication and restrict access
through tailnet policy.

Start with Apple's AVSpeechSynthesizer and investigate reuse of Omnivox's
macOS buffer-capture adapter, Rust protocol handling, scheduling, and effects.
Map logical voices to the phone's available voice inventory; desktop voice
identity or acoustic parity is not assumed. Additional engines are later,
separate porting and licensing investigations.

The first experiment should establish TCP connectivity over Tailscale, speech
playback, rapid replacement, and immediate cancellation with the app open.
Then lock the phone, leave it silent for several minutes, and request new
speech. Measure command-to-sound and stop-to-silence on a real iPhone, and test
connection loss and recovery without replaying stale speech. Tailscale's VPN
availability does not establish that iOS will keep the speech app running or
wake it for incoming TCP traffic. Reliable operation after locked-screen idle
is the main feasibility question, before committing to a full port.

A usable follow-up would cover foreground and notification lanes, bundled
icons, effects, truthful playback completion, VoiceOver coexistence, audio
interruptions, Bluetooth routing, and battery use. The desktop service's
separate worker processes need an iOS-compatible lifecycle design. Both the
current Omnivox listener and Emacsvox client enforce loopback addresses;
direct tailnet access requires an explicit revision of
[ADR 0004](adr/0004-workstation-service-and-worker-ownership.md) and review of the other
accepted process-boundary decisions before implementation.

Develop and test portable Rust and Emacsvox changes on Linux/WSL. Use a Mac
with Xcode and the iOS SDK to build and sign the app; a remote Mac is sufficient
for build access. Physical iPhone acceptance is required for the network,
audio, and background-lifecycle questions. No implementation or delivery date
is committed by this roadmap entry.

## Release acceptance

Release candidates retain all applicable locked checks and native scenarios for
startup/inventory, routing/preview, ordinary and keyed speech, independent lanes,
stop/replacement, missing-runtime fallback, circuit recovery and helper retirement.
Cover inserted/overlaid resources, effects and markers, malformed/large input,
queue pressure, multipart transport, cold/warm onset and long-session resources.
Exact release gates belong to [deployment](../.github/DEPLOYMENT.md).

Reports must identify the engine, platform, source/toolchain, sample count,
clock and instrumentation point. Mixer consumption is not first audible output.
