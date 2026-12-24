//! CLI argument parsing and non-server commands (--check, --list-voices, etc.).

use anyhow::{Context, Result};
use omnivox_audio::{
    AudioBackend, AudioEffect, AudioFileLoader, AudioStreams, ChannelRouter, StreamType,
    ToneGenerator,
};
use omnivox_core::audio_device::DeviceSelection;
use omnivox_core::command::parse_finite_float;
use omnivox_core::settings::AudioOutputSettings;
use omnivox_core::state::ChannelMode;
use omnivox_core::TtsState;
use omnivox_tts::{SynthesisRequest, TtsEngine, TtsSettings};
use std::io::Write as IoWrite;
use std::sync::Arc;
use tracing::{info, warn};

use crate::engine::{create_diagnostic_engine, native_engine_name};
use crate::pipeline::{build_speech_pipeline, canonicalize_synthesis_result};
use crate::text::home_dir;
use omnivox_tts::engine_configuration::SpeechConfiguration;

// ---------------------------------------------------------------------------
// CLI arguments
// ---------------------------------------------------------------------------

#[derive(Clone)]
pub struct CliArgs {
    pub engine: String,
    pub action: String,
    pub voice: Option<String>,
    pub rate: Option<f32>,
    pub pitch: Option<f32>,
    pub voice_volume: Option<f32>,
    pub tone_volume: Option<f32>,
    pub sound_volume: Option<f32>,
    pub audio_target: Option<String>,
    pub audio_output: Option<String>,
    pub audio_device: Option<String>,
    /// Path to a piper `.onnx` model file (overrides `OMNIVOX_PIPER_MODEL`).
    pub piper_model: Option<String>,
    /// Immutable runtime generation (overrides `OMNIVOX_VOICE_LIBRARY`).
    pub voice_library: Option<String>,
    /// Absolute native configuration directory.
    pub config_dir: Option<String>,
}

fn parse_float_flag(flag: &str, args: &[String], i: &mut usize) -> f32 {
    *i += 1;
    if *i < args.len() {
        parse_finite_float(&args[*i]).unwrap_or_else(|_| {
            eprintln!("Error: {} requires a finite number", flag);
            std::process::exit(1);
        })
    } else {
        eprintln!("Error: {} requires a value", flag);
        std::process::exit(1);
    }
}

fn parse_string_flag(flag: &str, args: &[String], i: &mut usize) -> String {
    *i += 1;
    if *i < args.len() {
        args[*i].clone()
    } else {
        eprintln!("Error: {} requires a value", flag);
        std::process::exit(1);
    }
}

pub fn parse_args(args: &[String]) -> CliArgs {
    let mut cli = CliArgs {
        engine: String::new(),
        action: String::from("server"),
        voice: None,
        rate: None,
        pitch: None,
        voice_volume: None,
        tone_volume: None,
        sound_volume: None,
        audio_target: None,
        audio_output: None,
        audio_device: None,
        piper_model: None,
        voice_library: None,
        config_dir: None,
    };

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--help" | "-h" => cli.action = String::from("help"),
            "--version" | "-V" => cli.action = String::from("version"),
            "--check" => cli.action = String::from("check"),
            "--list-audio-devices" => cli.action = String::from("list-audio-devices"),
            "--list-voices" => cli.action = String::from("list-voices"),
            "--list-espeak-variants" => cli.action = String::from("list-espeak-variants"),
            "--list-voices-alist" => cli.action = String::from("list-voices-alist"),
            "--dump-wav" => cli.action = String::from("dump-wav"),
            "--play-wav" => cli.action = String::from("play-wav"),
            "--engine" => cli.engine = parse_string_flag("--engine", args, &mut i),
            "--voice" => cli.voice = Some(parse_string_flag("--voice", args, &mut i)),
            "--rate" => cli.rate = Some(parse_float_flag("--rate", args, &mut i)),
            "--pitch" => cli.pitch = Some(parse_float_flag("--pitch", args, &mut i)),
            "--voice-volume" => {
                cli.voice_volume = Some(parse_float_flag("--voice-volume", args, &mut i))
            }
            "--tone-volume" => {
                cli.tone_volume = Some(parse_float_flag("--tone-volume", args, &mut i))
            }
            "--sound-volume" => {
                cli.sound_volume = Some(parse_float_flag("--sound-volume", args, &mut i))
            }
            "--audio-target" => {
                cli.audio_target = Some(parse_string_flag("--audio-target", args, &mut i))
            }
            "--audio-output" => {
                cli.audio_output = Some(parse_string_flag("--audio-output", args, &mut i))
            }
            "--audio-device" => {
                cli.audio_device = Some(parse_string_flag("--audio-device", args, &mut i))
            }
            "--piper-model" => {
                cli.piper_model = Some(parse_string_flag("--piper-model", args, &mut i))
            }
            "--config-dir" => {
                cli.config_dir = Some(parse_string_flag("--config-dir", args, &mut i))
            }
            "--voice-library" => {
                cli.voice_library = Some(parse_string_flag("--voice-library", args, &mut i))
            }
            other => {
                if cli.action == "dump-wav" || cli.action == "play-wav" {
                    break;
                }
                eprintln!("Unknown option: {}", other);
                eprintln!("Try 'omnivox --help' for usage.");
                std::process::exit(1);
            }
        }
        i += 1;
    }

    cli
}

fn parse_audio_backend(value: &str, source: &str) -> Result<AudioBackend> {
    match value.trim().to_ascii_lowercase().as_str() {
        "device" => Ok(AudioBackend::Device),
        "pulse" => Ok(AudioBackend::Pulse),
        "null" => Ok(AudioBackend::Null),
        _ => anyhow::bail!(
            "Invalid {source} value {value:?}; expected device, pulse (Linux), or null"
        ),
    }
}

pub fn audio_backend_override(cli: &CliArgs) -> Result<Option<AudioBackend>> {
    resolve_audio_backend_override(
        cli.audio_output.as_deref(),
        std::env::var_os("OMNIVOX_AUDIO_OUTPUT").as_deref(),
    )
}

pub(crate) fn open_audio(
    cli: &CliArgs,
    backend: AudioBackend,
    settings: &AudioOutputSettings,
) -> Result<AudioStreams> {
    let environment = std::env::var_os("OMNIVOX_AUDIO_DEVICE");
    let projection = std::env::var_os("OMNIVOX_AUDIO_DEVICE_PREFERENCES");
    let pulse = cfg!(target_os = "linux") && backend == AudioBackend::Pulse;
    let scope =
        if pulse || (projection.is_some() && cli.audio_device.is_none() && environment.is_none()) {
            Some(omnivox_audio::output_device_scope_for(backend)?)
        } else {
            None
        };
    if let Some(retained) = std::env::var_os("OMNIVOX_OWNED_AUDIO_DEVICE_HOST") {
        if pulse
            || retained
                .to_str()
                .is_some_and(|host| host.starts_with("linux:pulse:"))
        {
            anyhow::ensure!(
                scope.as_deref() == retained.to_str() && scope.is_some(),
                "retained audio device belongs to a different server"
            );
        }
    }
    let explicit = if cli.audio_device.is_some() || environment.is_some() {
        Some(resolve_audio_device(
            cli.audio_device.as_deref(),
            environment.as_deref(),
        )?)
    } else if let Some(json) = projection {
        omnivox_tts::audio_devices::saved_choice(
            json.to_str()
                .context("OMNIVOX_AUDIO_DEVICE_PREFERENCES is not UTF-8")?,
            scope.as_deref().unwrap_or_default(),
        )
        .map_err(anyhow::Error::msg)?
    } else {
        None
    };
    let selection = match (explicit, pulse) {
        (Some(selection), _) => selection,
        (None, true) => match std::env::var_os("PULSE_SINK") {
            Some(name) if name != "@DEFAULT_SINK@" && !name.is_empty() => {
                let name = name.to_str().context("PULSE_SINK is not UTF-8")?;
                DeviceSelection::parse(&format!("pulse:{name}")).map_err(anyhow::Error::msg)?
            }
            _ => DeviceSelection::SystemDefault,
        },
        _ => DeviceSelection::SystemDefault,
    };
    Ok(AudioStreams::new_with_scoped_output_options(
        [
            crate::SPEECH_MAX_DEPTH,
            crate::TONE_MAX_DEPTH,
            crate::SOUND_MAX_DEPTH,
        ],
        backend,
        settings.pulse_latency_ms,
        selection,
        scope,
    )?)
}

fn resolve_audio_device(
    cli: Option<&str>,
    environment: Option<&std::ffi::OsStr>,
) -> Result<DeviceSelection> {
    let value = match cli {
        Some(value) => value,
        None => match environment {
            Some(value) => value
                .to_str()
                .context("OMNIVOX_AUDIO_DEVICE is not valid UTF-8")?,
            None => return Ok(DeviceSelection::SystemDefault),
        },
    };
    DeviceSelection::parse(value)
        .map_err(|reason| anyhow::anyhow!("Invalid audio device: {reason}"))
}

fn resolve_audio_backend_override(
    cli: Option<&str>,
    environment: Option<&std::ffi::OsStr>,
) -> Result<Option<AudioBackend>> {
    if let Some(value) = cli {
        return parse_audio_backend(value, "--audio-output").map(Some);
    }
    environment
        .map(|value| {
            let value = value
                .to_str()
                .context("OMNIVOX_AUDIO_OUTPUT is not Unicode")?;
            parse_audio_backend(value, "OMNIVOX_AUDIO_OUTPUT")
        })
        .transpose()
}

pub fn apply_startup_flags(cli: &CliArgs, audio: &AudioOutputSettings, state: &mut TtsState) {
    state.set_process_channel_mode(audio.target);
    crate::engine::apply_audio_target_env(state);
    apply_cli_flags(cli, state);
    state.startup_channel_mode = state.speech_routing.channel_mode;
}

pub fn apply_cli_flags(cli: &CliArgs, state: &mut TtsState) {
    if let Some(ref voice) = cli.voice {
        info!("Setting voice from flag: {}", voice);
        state.current_voice = voice.clone();
    }
    if let Some(rate) = cli.rate {
        info!("Setting speech rate from flag: {}", rate);
        state.speech_rate = rate;
    }
    if let Some(pitch) = cli.pitch {
        info!("Setting pitch from flag: {}", pitch);
        state.pitch_multiplier = pitch;
    }
    if let Some(vol) = cli.voice_volume {
        info!("Setting voice volume from flag: {}", vol);
        state.voice_volume = vol;
    }
    if let Some(vol) = cli.tone_volume {
        info!("Setting tone volume from flag: {}", vol);
        state.tone_volume = vol;
    }
    if let Some(vol) = cli.sound_volume {
        info!("Setting sound volume from flag: {}", vol);
        state.sound_volume = vol;
    }
    if let Some(ref target) = cli.audio_target {
        if let Some(channel_mode) = ChannelMode::parse(target) {
            info!("Setting audio target from flag: {}", target);
            state.set_process_channel_mode(channel_mode);
        } else {
            warn!("Invalid --audio-target value: {}", target);
        }
    }
}

// ---------------------------------------------------------------------------
// Informational commands
// ---------------------------------------------------------------------------

pub fn print_help() {
    let native = native_engine_name();
    println!(
        "Omnivox v{} - Cross-platform Emacsvox/Emacspeak speech server",
        crate::VERSION
    );
    println!();
    println!("USAGE:");
    println!("    omnivox [OPTIONS]");
    println!();
    println!("OPTIONS:");
    println!("    --help           Show this help message");
    println!("    --version        Show version number");
    println!("    --check          Run diagnostic self-test (nonzero exit on failure)");
    println!("    --list-audio-devices  List local device identities as JSON; no engines started");
    println!("    --list-voices    List available TTS voices");
    println!("    --list-espeak-variants  List native base voices and bundled variants as JSON");
    println!("    --list-voices-alist  List voices as Emacs-readable alist");
    println!("    --engine NAME    Prefer in server mode; select exactly for diagnostics");
    println!("    --voice ID       Set default voice (copy ID from --list-voices)");
    println!("    --rate FLOAT     Host rate 0.0-2.0 (0.5 normal; engines may clamp)");
    println!("    --pitch FLOAT    Pitch multiplier 0.5-2.0 (1.0 = normal)");
    println!("    --voice-volume F Voice volume 0.0-1.0");
    println!("    --tone-volume F  Tone volume 0.0-1.0");
    println!("    --sound-volume F Sound/icon volume 0.0-1.0");
    println!("    --audio-target T Channel routing (left, right, both)");
    println!("    --audio-device D Output selection: default or a listed ID (Windows/macOS device, Linux pulse)");
    println!(
        "    --audio-output M Output backend (device, pulse (Linux), or null; default device)"
    );
    println!("    --serve --token-file PATH [--listen 127.0.0.1:6417] [--sound-root DIR]");
    println!(
        "                    Authenticated workstation service (SSH tunnel required remotely)"
    );
    println!("    --piper-model P  Piper .onnx model; keep its JSON config beside it");
    println!("    --voice-library P  Verified runtime generation (or OMNIVOX_VOICE_LIBRARY)");
    println!("    --config-dir P  Absolute native engine configuration directory");
    println!("    --voice-library-owner  Local owned speech worker (private stdio control)");
    println!(
        "    --emergency-owner [--audio-output M]  Owned bundled eSpeak with built-in settings"
    );
    println!("    --voice-library-acquire  Verified local voice download (private stdio control)");
    println!("    --voice-library-service  Local installed-voice and Apply service");
    println!("    --validate-voice-library P  Development native validation; keep stdin open");
    println!("      --piper-helper P --flite-helper P  Exact helpers for projected providers");
    println!("      --validation-timeout-seconds N  Per-load deadline, 1-600 (default 60)");
    println!("      --validation-memory-mib N  Memory limit, 256-65536 (default 4096)");
    println!("    --dump-wav VOICE OUTPUT [TEXT]");
    println!("                     Save canonical OUTPUT plus an _raw.wav intermediate");
    println!("    --play-wav FILE  Play a WAV file through the selected audio backend");
    println!();
    println!("ENGINES:");
    println!("    native    Platform-native TTS: {}", native);
    println!("    espeak    espeak-ng (data bundled by supported builds/releases)");
    println!(
        "    piper     Piper neural TTS (make build-piper; requires adjacent helper and model)"
    );
    println!("    rhvoice   RHVoice (requires helper plus a user-installed native runtime)");
    println!("    flite     Flite compact English companion (compiled-in SLT voice)");
    println!("    rutts     RuTTS compact Russian companion (built-in male and female voices)");
    println!("    clarus    Clarus multilingual formant-synthesis helper");
    println!("    keynote   Keynote Gold English helper (BeSTspeech)");
    println!("    klatter   Klatter English formant-synthesis helper");
    println!("    glottis   Glottis TTS English helper with eight presets");
    println!("    tgspeechbox TGSpeechBox bundled formant-synthesis engine");
    println!("    mbrola    Opt-in en1 prototype (requires OMNIVOX_MBROLA_HELPER)");
    if cfg!(target_os = "windows") {
        println!("    eloquence Windows Eloquence helper (user-installed ECI runtime)");
        println!("    dectalk   Windows DECtalk helper (user-installed DECtalk runtime)");
    }
    println!();
    println!("Without options, starts the speech-server protocol on stdin.");
    println!();
    println!("COMMON ENVIRONMENT:");
    println!("    OMNIVOX_ENGINE         Same as --engine");
    println!("    OMNIVOX_PIPER_MODEL    Piper model path; used by diagnostic actions too");
    println!("    OMNIVOX_PIPER_HELPER   Override path to omnivox-piper-helper");
    println!("    OMNIVOX_RHVOICE_HELPER Override path to omnivox-rhvoice-helper");
    println!("    OMNIVOX_FLITE_HELPER   Override path to omnivox-flite-helper");
    println!("    OMNIVOX_RUTTS_HELPER   Override path to omnivox-rutts-helper");
    println!("    OMNIVOX_CLARUS_HELPER   Override path to omnivox-clarus-helper");
    println!("    OMNIVOX_TGSPEECHBOX_HELPER Override path to omnivox-tgspeechbox-helper");
    if cfg!(target_os = "windows") {
        println!("    OMNIVOX_ELOQUENCE_HELPER Override path to OmnivoxEloquenceHelper32.exe");
        println!("    OMNIVOX_DECTALK_HELPER Override path to OmnivoxDectalkHelper32.exe");
    }
    println!("    OMNIVOX_AUDIO_TARGET   Same as --audio-target (process-wide routing)");
    println!("    OMNIVOX_AUDIO_OUTPUT   Same as --audio-output (device, pulse (Linux), or null)");
    println!("    OMNIVOX_AUDIO_DEVICE   Same as --audio-device; explicit CLI selection wins");
    println!(
        "    OMNIVOX_PULSE_LATENCY_MS  Native PulseAudio latency request, 10-200 ms (default 20)"
    );
    println!("    ESPEAK_NG_DATA         Parent directory containing espeak-ng-data");
    println!(
        "    OMNIVOX_ESPEAK_VARIANTS  JSON array of base_voice_id, variant_id, enabled choices"
    );
    println!("    OMNIVOX_LOG_SYNTHESIS_TEXT  Opt in to sensitive full-text diagnostics");
    println!();
    println!("EMACSPEAK SETUP:");
    println!("    (setq dtk-program \"omnivox\")");
    println!("    Ensure omnivox is in your PATH or in emacspeak/servers/");
}

pub fn print_version() {
    println!("omnivox {}", crate::VERSION);
}

pub fn cmd_list_voices(engine: &dyn TtsEngine) {
    let voices = engine.available_voices();
    println!("Found {} voices:\n", voices.len());

    let mut by_lang: std::collections::BTreeMap<String, Vec<_>> = std::collections::BTreeMap::new();
    for voice in voices {
        by_lang
            .entry(voice.language.clone())
            .or_default()
            .push(voice);
    }
    for (lang, voices) in by_lang {
        println!("{} ({} voices):", lang, voices.len());
        for voice in voices {
            println!(
                "  {:?} - {} [{}]",
                voice.quality, voice.name, voice.identifier
            );
        }
        println!();
    }
}

fn escape_elisp_string(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            character if character.is_control() => {
                escaped.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => escaped.push(character),
        }
    }
    escaped
}

fn format_voices_alist(voices: &[omnivox_tts::VoiceInfo]) -> String {
    let mut output = String::from("(");
    for (index, voice) in voices.iter().enumerate() {
        if index > 0 {
            output.push_str("\n ");
        }
        output.push_str(&format!(
            "(\"{}\" \"{}\" \"{}\" \"{:?}\")",
            escape_elisp_string(&voice.identifier),
            escape_elisp_string(&voice.name),
            escape_elisp_string(&voice.language),
            voice.quality,
        ));
    }
    output.push(')');
    output
}

pub fn cmd_list_voices_alist(engine: &dyn TtsEngine) {
    let voices = engine.available_voices();
    println!("{}", format_voices_alist(&voices));
}

pub fn cmd_check(cli: &CliArgs) -> Result<()> {
    let mut failed = false;
    println!("Omnivox v{} diagnostic check", crate::VERSION);
    println!("=============================\n");

    println!("[platform]");
    println!("  OS: {}", std::env::consts::OS);
    println!("  Arch: {}", std::env::consts::ARCH);
    println!("  Native engine: {}", native_engine_name());
    println!();

    println!("[home]");
    match home_dir() {
        Some(h) => println!("  Home: {}", std::path::Path::new(&h).display()),
        None => {
            println!("  WARNING: Could not determine home directory (HOME/USERPROFILE not set)")
        }
    }
    println!();

    println!("[engine]");
    let (engine, speech, audio) = match create_diagnostic_engine(
        &cli.engine,
        cli.piper_model.as_deref(),
        cli.voice_library.as_deref(),
        cli.config_dir.as_deref(),
    ) {
        Ok(e) => {
            println!("  Status: OK");
            e
        }
        Err(e) => {
            println!("  Status: FAILED - {}", e);
            println!("\nDiagnostic check failed: no TTS engine available.");
            return Err(e.context("Diagnostic check failed: no TTS engine available"));
        }
    };

    let voices = engine.available_voices();
    println!("  Voices: {}", voices.len());
    if voices.is_empty() {
        println!("  WARNING: No voices found");
    } else {
        for v in &voices {
            println!("    - {} ({}) [{:?}]", v.name, v.language, v.quality);
        }
    }
    println!();

    println!("[synthesis]");
    let state = diagnostic_state(
        cli,
        engine.descriptor().default_voice_id.as_deref(),
        &speech,
        &audio,
    );
    let settings = settings_from_state(&state);
    let test_request = SynthesisRequest::new("test", settings.clone());
    match engine.synthesize(&test_request).and_then(|result| {
        result.validate(&test_request)?;
        Ok(result)
    }) {
        Ok(result) => {
            if result.audio.is_empty() {
                println!("  Status: WARNING - synthesized empty buffer");
            } else {
                println!(
                    "  Status: OK - {} samples, {}Hz, {} channels, engine {}, voice {}",
                    result.audio.samples.len(),
                    result.audio.sample_rate(),
                    result.audio.channels(),
                    result.engine_id,
                    result
                        .actual_voice
                        .as_ref()
                        .map_or("unknown", |voice| voice.voice_id.as_str())
                );
            }
        }
        Err(e) => {
            failed = true;
            println!("  Status: FAILED - {}", e);
        }
    }
    println!();

    println!("[audio output]");
    let audio_backend = match audio_backend_override(cli) {
        Ok(backend) => backend.unwrap_or(audio.backend),
        Err(error) => {
            println!("  Configuration: FAILED - {error}");
            return Err(error);
        }
    };
    match open_audio(cli, audio_backend, &audio) {
        Ok(streams) => {
            match audio_backend {
                AudioBackend::Device => println!("  Audio device: OK"),
                AudioBackend::Pulse => println!("  Native PulseAudio output: OK"),
                AudioBackend::Null => println!("  Null output: OK (no audio device opened)"),
            }

            let mut tone_buf = ToneGenerator::generate(440.0, 200, 0.5);
            crate::pipeline::build_tone_pipeline(&state).process(&mut tone_buf)?;
            match queue_diagnostic_audio(&streams, StreamType::Tone, &tone_buf) {
                Ok(_) if audio_backend == AudioBackend::Null => {
                    println!("  Test tone (440Hz): consumed")
                }
                Ok(_) => println!("  Test tone (440Hz): playing..."),
                Err(e) => {
                    failed = true;
                    println!("  Test tone: FAILED - {}", e);
                }
            }

            let ready_request = SynthesisRequest::new("Omnivox is ready.", settings.clone());
            match engine.synthesize(&ready_request).and_then(|result| {
                result.validate(&ready_request)?;
                Ok(result)
            }) {
                Ok(result) => {
                    let mut buf = canonicalize_synthesis_result(result).audio;
                    match build_speech_pipeline(&state, true).process(&mut buf) {
                        Ok(()) => {
                            match queue_diagnostic_audio(&streams, StreamType::Speech, &buf) {
                                Ok(_) if audio_backend == AudioBackend::Null => {
                                    println!("  Test speech: consumed")
                                }
                                Ok(_) => println!("  Test speech: playing..."),
                                Err(e) => {
                                    failed = true;
                                    println!("  Test speech: FAILED - {}", e);
                                }
                            }
                        }
                        Err(e) => {
                            failed = true;
                            println!("  Test speech pipeline: FAILED - {}", e);
                        }
                    }
                }
                Err(e) => {
                    failed = true;
                    println!("  Test speech: FAILED - {}", e);
                }
            }

            streams.drain();
            println!("  Playback: complete");
        }
        Err(e) => {
            failed = true;
            println!("  Audio device: FAILED - {}", e);
            println!("  No audio output available. Check your sound device.");
        }
    }
    println!();

    println!("[sound files]");
    let loader = AudioFileLoader::with_cache();
    let test_paths = ["test-sounds/button.ogg", "test-sounds/complete.ogg"];
    for path in &test_paths {
        let full = std::path::Path::new(path);
        if full.exists() {
            match loader.load(full) {
                Ok(buf) => println!("  {}: OK ({} samples)", path, buf.samples.len()),
                Err(e) => {
                    failed = true;
                    println!("  {}: FAILED - {}", path, e);
                }
            }
        }
    }

    println!();
    anyhow::ensure!(
        !failed,
        "Diagnostic check failed; inspect the FAILED statuses above"
    );
    if audio_backend == AudioBackend::Null {
        println!("Diagnostic check complete. Null output consumed the generated audio.");
    } else {
        println!(
            "Diagnostic check complete. If you heard a tone and speech, everything is working."
        );
    }
    Ok(())
}

fn queue_diagnostic_audio(
    streams: &AudioStreams,
    stream: StreamType,
    buffer: &omnivox_audio::AudioBuffer,
) -> Result<()> {
    anyhow::ensure!(
        streams.queue(stream, buffer)?,
        "Audio queue rejected the buffer"
    );
    Ok(())
}

// ---------------------------------------------------------------------------
// WAV debug commands
// ---------------------------------------------------------------------------

const WAV_FMT_CHUNK_SIZE: u32 = 16;
const WAV_FORMAT_IEEE_FLOAT: u16 = 3;
const WAV_BITS_PER_SAMPLE: u16 = 32;

pub fn write_wav(path: &str, samples: &[f32], sample_rate: u32, channels: u16) -> Result<()> {
    // A Windows diagnostic may write into a WSL checkout. Avoid a round
    // trip across the filesystem boundary for every four-byte sample.
    let mut f = std::io::BufWriter::new(std::fs::File::create(path)?);

    let num_samples = samples.len() as u32;
    let byte_rate = sample_rate * channels as u32 * (WAV_BITS_PER_SAMPLE as u32 / 8);
    let block_align = channels * (WAV_BITS_PER_SAMPLE / 8);
    let data_size = num_samples * (WAV_BITS_PER_SAMPLE as u32 / 8);
    let file_size = 36 + data_size;

    f.write_all(b"RIFF")?;
    f.write_all(&file_size.to_le_bytes())?;
    f.write_all(b"WAVE")?;
    f.write_all(b"fmt ")?;
    f.write_all(&WAV_FMT_CHUNK_SIZE.to_le_bytes())?;
    f.write_all(&WAV_FORMAT_IEEE_FLOAT.to_le_bytes())?;
    f.write_all(&channels.to_le_bytes())?;
    f.write_all(&sample_rate.to_le_bytes())?;
    f.write_all(&byte_rate.to_le_bytes())?;
    f.write_all(&block_align.to_le_bytes())?;
    f.write_all(&WAV_BITS_PER_SAMPLE.to_le_bytes())?;
    f.write_all(b"data")?;
    f.write_all(&data_size.to_le_bytes())?;
    for &s in samples {
        f.write_all(&s.to_le_bytes())?;
    }
    f.flush()?;
    Ok(())
}

fn settings_from_state(state: &TtsState) -> TtsSettings {
    TtsSettings {
        voice: state.current_voice.clone(),
        rate: state.speech_rate,
        pitch: state.pitch_multiplier,
        // Omnivox applies process speech gain once in the output pipeline.
        volume: 1.0,
    }
}

fn diagnostic_state(
    cli: &CliArgs,
    default_voice: Option<&str>,
    speech: &SpeechConfiguration,
    audio: &AudioOutputSettings,
) -> TtsState {
    let mut state = TtsState {
        current_voice: speech
            .defaults
            .voice
            .as_deref()
            .or(default_voice)
            .unwrap_or_default()
            .to_owned(),
        max_chunk_words: speech.max_chunk_words,
        capital_pitch: Arc::new(speech.capital_pitch.clone()),
        punctuation_tables: Arc::new(speech.punctuation.clone()),
        ..TtsState::from_speech_defaults(Arc::new(speech.defaults.clone()))
    };
    apply_startup_flags(cli, audio, &mut state);
    state
}

fn dump_wav_state(
    cli: &CliArgs,
    positional_voice: &str,
    default_voice: Option<&str>,
    speech: &SpeechConfiguration,
    audio: &AudioOutputSettings,
) -> TtsState {
    let mut state = diagnostic_state(cli, default_voice, speech, audio);
    if !positional_voice.is_empty() {
        state.current_voice = positional_voice.to_owned();
    }
    state
}

fn raw_wav_path(output: &str) -> Result<String> {
    let path = std::path::Path::new(output);
    let mut name = path
        .file_stem()
        .context("WAV output needs a filename")?
        .to_os_string();
    name.push("_raw.wav");
    path.with_file_name(name)
        .into_os_string()
        .into_string()
        .map_err(|_| anyhow::anyhow!("Invalid WAV output filename"))
}

pub fn cmd_dump_wav(cli: &CliArgs, voice: &str, output: &str, text: &str) -> Result<()> {
    let (engine, speech, audio) = create_diagnostic_engine(
        &cli.engine,
        cli.piper_model.as_deref(),
        cli.voice_library.as_deref(),
        cli.config_dir.as_deref(),
    )
    .context("Failed to create engine")?;
    let state = dump_wav_state(
        cli,
        voice,
        engine.descriptor().default_voice_id.as_deref(),
        &speech,
        &audio,
    );
    let request = SynthesisRequest::new(text, settings_from_state(&state));
    let result = engine.synthesize(&request).context("Synthesis failed")?;
    result
        .validate(&request)
        .context("Invalid synthesis result")?;

    let raw_path = raw_wav_path(output)?;
    write_wav(
        &raw_path,
        &result.audio.samples,
        result.audio.sample_rate(),
        result.audio.channels(),
    )
    .with_context(|| format!("Failed to write {raw_path}"))?;
    println!(
        "Raw: {} ({} samples, {}Hz, {}ch)",
        raw_path,
        result.audio.samples.len(),
        result.audio.sample_rate(),
        result.audio.channels()
    );

    let mut buf = canonicalize_synthesis_result(result).audio;
    build_speech_pipeline(&state, true)
        .process(&mut buf)
        .context("Pipeline error")?;
    write_wav(output, &buf.samples, 44100, 2)
        .with_context(|| format!("Failed to write {output}"))?;
    println!(
        "Pipeline: {} ({} samples, 44100Hz, 2ch)",
        output,
        buf.samples.len()
    );
    Ok(())
}

pub fn cmd_play_wav(cli: &CliArgs, path: &str) -> Result<()> {
    // Audio-only diagnostics share the strict reader without constructing engines.
    let root = omnivox_tts::engine_configuration::Platform::native()
        .configuration_root(cli.config_dir.as_deref().map(std::ffi::OsStr::new), |key| {
            std::env::var_os(key)
        })?;
    let loaded = root.load()?;
    for diagnostic in &loaded.diagnostics {
        warn!("{diagnostic}");
    }
    let audio = loaded.configuration.audio;
    let streams = open_audio(
        cli,
        audio_backend_override(cli)?.unwrap_or(audio.backend),
        &audio,
    )
    .context("Audio init failed")?;
    let mut state = TtsState::default();
    apply_startup_flags(cli, &audio, &mut state);
    let loader = AudioFileLoader::with_cache();
    let mut buf = loader
        .load(std::path::Path::new(path))
        .with_context(|| format!("Failed to load {path}"))?;
    ChannelRouter::new(state.speech_routing.channel_mode).process(&mut buf)?;
    println!("Playing {} ({} samples)...", path, buf.samples.len());
    queue_diagnostic_audio(&streams, StreamType::Speech, &buf).context("Queue failed")?;
    streams.drain();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use omnivox_tts::{VoiceInfo, VoiceQuality};

    #[cfg(target_os = "linux")]
    #[test]
    fn short_wav_reports_failure_when_flushing_the_last_buffer() {
        let err = write_wav("/dev/full", &[0.2, -0.2], 44_100, 2).unwrap_err();
        assert_eq!(
            err.downcast_ref::<std::io::Error>().unwrap().raw_os_error(),
            Some(libc::ENOSPC)
        );
    }

    #[test]
    fn raw_wav_name_is_distinct_and_does_not_rewrite_parent_directories() {
        for (output, expected) in [
            ("speech.wav", "speech_raw.wav"),
            ("speech", "speech_raw.wav"),
            ("speech.WAV", "speech_raw.wav"),
            ("directory.wav/speech.wav", "directory.wav/speech_raw.wav"),
        ] {
            assert_eq!(
                std::path::Path::new(&raw_wav_path(output).unwrap()),
                std::path::Path::new(expected)
            );
        }
    }

    #[test]
    fn test_format_voices_alist_preserves_backend_identifier() {
        let voices = vec![VoiceInfo {
            identifier: "winrt:HKEY\\Voice\"One".to_string(),
            name: "Voice \"One\"".to_string(),
            language: "en-US".to_string(),
            quality: VoiceQuality::Enhanced,
        }];

        assert_eq!(
            format_voices_alist(&voices),
            r#"(("winrt:HKEY\\Voice\"One" "Voice \"One\"" "en-US" "Enhanced"))"#
        );
    }

    #[test]
    fn test_escape_elisp_string_handles_protocol_unsafe_characters() {
        assert_eq!(
            escape_elisp_string("line\ncarriage\rtab\tcontrol\u{1f}"),
            "line\\ncarriage\\rtab\\tcontrol\\u001f"
        );
    }

    #[test]
    fn audio_target_routes_every_stream_owned_by_the_process() {
        let cli = CliArgs {
            engine: String::new(),
            action: "server".to_owned(),
            voice: None,
            rate: None,
            pitch: None,
            voice_volume: None,
            tone_volume: None,
            sound_volume: None,
            audio_target: Some("left".to_owned()),
            audio_output: None,
            audio_device: None,
            piper_model: None,
            voice_library: None,
            config_dir: None,
        };
        let mut state = TtsState::default();

        apply_cli_flags(&cli, &mut state);

        assert_eq!(state.speech_routing.channel_mode, ChannelMode::Left);
        assert_eq!(state.tone_routing.channel_mode, ChannelMode::Left);
        assert_eq!(state.sound_routing.channel_mode, ChannelMode::Left);
    }

    #[test]
    fn dump_wav_uses_cli_synthesis_settings_and_positional_voice() {
        let cli = CliArgs {
            engine: "flite".to_owned(),
            action: "dump-wav".to_owned(),
            voice: Some("flag-voice".to_owned()),
            rate: Some(0.7),
            pitch: Some(1.2),
            voice_volume: Some(0.4),
            tone_volume: None,
            sound_volume: None,
            audio_target: None,
            audio_output: None,
            audio_device: None,
            piper_model: None,
            voice_library: None,
            config_dir: None,
        };

        let state = dump_wav_state(
            &cli,
            "positional-voice",
            Some("slt"),
            &SpeechConfiguration::default(),
            &AudioOutputSettings::default(),
        );
        let settings = settings_from_state(&state);

        assert_eq!(settings.voice, "positional-voice");
        assert_eq!(settings.rate, 0.7);
        assert_eq!(settings.pitch, 1.2);
        assert_eq!(settings.volume, 1.0);
        assert_eq!(state.voice_volume, 0.4);
    }

    #[test]
    fn dump_wav_empty_positional_voice_retains_voice_flag() {
        let cli = CliArgs {
            engine: String::new(),
            action: "dump-wav".to_owned(),
            voice: Some("flag-voice".to_owned()),
            rate: None,
            pitch: None,
            voice_volume: None,
            tone_volume: None,
            sound_volume: None,
            audio_target: None,
            audio_output: None,
            audio_device: None,
            piper_model: None,
            voice_library: None,
            config_dir: None,
        };

        assert_eq!(
            dump_wav_state(
                &cli,
                "",
                Some("paul"),
                &SpeechConfiguration::default(),
                &AudioOutputSettings::default()
            )
            .current_voice,
            "flag-voice"
        );
    }

    #[test]
    fn diagnostics_use_engine_default_only_when_voice_is_omitted() {
        let mut cli = CliArgs {
            engine: String::new(),
            action: "check".to_owned(),
            voice: None,
            rate: None,
            pitch: None,
            voice_volume: None,
            tone_volume: None,
            sound_volume: None,
            audio_target: None,
            audio_output: None,
            audio_device: None,
            piper_model: None,
            voice_library: None,
            config_dir: None,
        };
        for default_voice in [Some("paul"), Some("slt"), Some("male"), None] {
            let expected = default_voice.unwrap_or_default();
            assert_eq!(
                diagnostic_state(
                    &cli,
                    default_voice,
                    &SpeechConfiguration::default(),
                    &AudioOutputSettings::default()
                )
                .current_voice,
                expected
            );
            assert_eq!(
                dump_wav_state(
                    &cli,
                    "",
                    default_voice,
                    &SpeechConfiguration::default(),
                    &AudioOutputSettings::default()
                )
                .current_voice,
                expected
            );
        }
        cli.voice = Some("invalid-explicit-voice".to_owned());
        assert_eq!(
            diagnostic_state(
                &cli,
                Some("paul"),
                &SpeechConfiguration::default(),
                &AudioOutputSettings::default()
            )
            .current_voice,
            "invalid-explicit-voice"
        );

        let mut speech = SpeechConfiguration::default();
        speech.defaults.voice = Some("saved-voice".into());
        speech.defaults.rate = 0.75;
        speech.defaults.pitch = 1.25;
        speech.defaults.voice_volume = 0.6;
        cli.voice = None;
        let state = diagnostic_state(&cli, Some("paul"), &speech, &AudioOutputSettings::default());
        assert_eq!(state.current_voice, "saved-voice");
        assert_eq!(settings_from_state(&state).rate, 0.75);
        assert_eq!(settings_from_state(&state).pitch, 1.25);
        assert_eq!(settings_from_state(&state).volume, 1.0);
        assert_eq!(state.voice_volume, 0.6);
        cli.voice = Some("command-line-voice".into());
        cli.rate = Some(0.9);
        cli.voice_volume = Some(0.3);
        let mut state = dump_wav_state(
            &cli,
            "positional-voice",
            Some("paul"),
            &speech,
            &AudioOutputSettings::default(),
        );
        assert_eq!(state.current_voice, "positional-voice");
        assert_eq!(state.speech_rate, 0.9);
        assert_eq!(state.voice_volume, 0.3);
        // CLI overrides are startup choices; reset returns to the saved file.
        state.reset();
        assert_eq!(state.current_voice, "saved-voice");
        assert_eq!(state.speech_rate, 0.75);
        assert_eq!(state.voice_volume, 0.6);
    }

    #[test]
    fn audio_backend_values_are_explicit_and_case_insensitive() {
        assert_eq!(
            parse_audio_backend("device", "test").unwrap(),
            AudioBackend::Device
        );
        assert_eq!(
            parse_audio_backend("NULL", "test").unwrap(),
            AudioBackend::Null
        );
        assert_eq!(
            parse_audio_backend("Pulse", "test").unwrap(),
            AudioBackend::Pulse
        );
        assert!(parse_audio_backend("silent", "test").is_err());
    }

    #[test]
    fn device_selection_preserves_default_and_explicit_override_precedence() {
        use std::ffi::OsStr;
        assert_eq!(
            resolve_audio_device(None, None).unwrap(),
            DeviceSelection::SystemDefault
        );
        assert_eq!(
            resolve_audio_device(Some("default"), Some(OsStr::new("invalid"))).unwrap(),
            DeviceSelection::SystemDefault
        );
        assert_eq!(
            resolve_audio_device(None, Some(OsStr::new("wasapi:headphones"))).unwrap(),
            DeviceSelection::Device {
                id: "wasapi:headphones".into()
            }
        );
        assert!(resolve_audio_device(None, Some(OsStr::new("headphones"))).is_err());
        let cli = parse_args(&[
            "--list-audio-devices".into(),
            "--audio-device".into(),
            "default".into(),
        ]);
        assert_eq!(cli.action, "list-audio-devices");
        assert_eq!(cli.audio_device.as_deref(), Some("default"));
    }
    #[test]
    fn backend_precedence_is_cli_then_environment_then_saved() {
        use std::ffi::OsStr;
        for saved in [
            AudioBackend::Device,
            AudioBackend::Pulse,
            AudioBackend::Null,
        ] {
            assert_eq!(
                resolve_audio_backend_override(None, None)
                    .unwrap()
                    .unwrap_or(saved),
                saved
            );
            assert_eq!(
                resolve_audio_backend_override(None, Some(OsStr::new("null")))
                    .unwrap()
                    .unwrap_or(saved),
                AudioBackend::Null
            );
            assert_eq!(
                resolve_audio_backend_override(Some("device"), Some(OsStr::new("invalid")))
                    .unwrap(),
                Some(AudioBackend::Device)
            );
        }
        assert!(resolve_audio_backend_override(None, Some(OsStr::new("invalid"))).is_err());
        assert!(resolve_audio_backend_override(Some("invalid"), Some(OsStr::new("null"))).is_err());
    }
}
