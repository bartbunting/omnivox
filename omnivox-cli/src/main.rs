//! Omnivox CLI - Emacspeak Speech Server
//!
//! Cross-platform text-to-speech server implementing the Emacspeak protocol.
//! Uses a buffer-based audio pipeline: TTS/tone/file -> pipeline -> output.
//!
//! # Threading Model
//!
//! - **Reader loop**: reads stdin and parses commands without blocking on
//!   synthesis. It runs on the main thread except on macOS, where the main
//!   thread owns the native run loop and the reader uses a background thread.
//!   Stop/reset commands take effect immediately.
//!
//! - **Synthesis worker** (spawned): receives requests through a bounded,
//!   nonblocking queue. Replaceable navigation may be coalesced or evicted;
//!   ordered and urgent work is never evicted. The worker checks the generation
//!   counter between chunks and queues current audio to rodio.
//!
//! Audio is played on three concurrent streams (speech, tones, sounds).
//! Items within each stream serialize; different streams overlap.

mod audio_channels;
mod audio_devices;
mod cli;
mod diagnostics;
mod emergency;
mod engine;
mod engine_execution;
mod lifecycle;
mod lightweight;
mod marker_events;
#[cfg(any(target_os = "linux", windows))]
mod native_guard;
mod native_plans;
mod parameter_queries;
mod pipeline;
mod remote;
#[cfg(windows)]
mod remote_windows;
mod routing;
mod server;
use omnivox_core::text;
use omnivox_tts::transaction;
mod voice_acquisition;
mod voice_installation;
mod voice_library;
#[cfg(any(target_os = "linux", target_os = "macos", windows))]
mod voice_local;
mod voice_observations;
mod voice_operations;
mod voice_validation;
mod work_queue;
mod worker_startup;

use anyhow::Result;
use omnivox_audio::AudioFileLoader;
use omnivox_audio::AudioStreams;
use omnivox_core::TtsState;
use std::any::Any;
use std::backtrace::Backtrace;
use std::panic::{self, AssertUnwindSafe};
use std::sync::atomic::AtomicU64;
use std::sync::Arc;
use tracing::{error, info, warn};

use cli::{apply_startup_flags, audio_backend_override, parse_args};
use engine::{create_engine, create_engines};
use marker_events::spawn_marker_event_reporter;
use omnivox_tts::health::RuntimeEngineHealth;
use server::{run_server, spawn_tracked_playback_reporter, synthesis_channel, synthesis_worker};

pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

const SYNTHESIS_WORKER_FAILURE_EXIT_CODE: i32 = 70;

pub(crate) const SPEECH_MAX_DEPTH: usize = 100;
pub(crate) const TONE_MAX_DEPTH: usize = 10;
pub(crate) const SOUND_MAX_DEPTH: usize = 10;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(any(target_os = "linux", windows))]
    match args.first().map(String::as_str) {
        Some(native_guard::MODE) => return native_guard::run(&args[1..]),
        Some(native_guard::CLIENT) => {
            anyhow::ensure!(args.len() == 1, "guard control takes its endpoint on stdin");
            return native_guard::bridge();
        }
        _ => (),
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    if args.first().is_some_and(|argument| {
        matches!(
            argument.as_str(),
            "--native-cleanup-guard" | "--native-guard-control"
        )
    }) {
        anyhow::bail!("independent native guard control is not implemented on this platform");
    }
    #[cfg(windows)]
    let args = native_guard::worker_arguments(args)?;
    #[cfg(any(target_os = "linux", target_os = "macos", windows))]
    if voice_local::requested(&args) {
        return voice_local::run(&args);
    }
    if voice_installation::requested(&args) {
        return voice_installation::run(&args);
    }
    if voice_operations::requested(&args) {
        return voice_operations::run(&args);
    }
    if voice_validation::requested(&args) {
        return voice_validation::run(&args);
    }
    if args.iter().any(|arg| arg == "--serve") {
        return remote::run(&args);
    }
    remote::await_worker_start()?;
    let cli = parse_args(&args);

    match cli.action.as_str() {
        "help" => {
            cli::print_help();
            return Ok(());
        }
        "version" => {
            cli::print_version();
            return Ok(());
        }
        "list-audio-devices" => {
            anyhow::ensure!(
                std::env::var_os("OMNIVOX_REMOTE_WORKER").is_none(),
                "audio-device discovery is local only"
            );
            println!(
                "{}",
                serde_json::to_string(&omnivox_audio::output_devices()?)?
            );
            return Ok(());
        }
        "check" => {
            #[cfg(target_os = "macos")]
            {
                let diagnostic_cli = cli.clone();
                run_macos_cli_action(move || cli::cmd_check(&diagnostic_cli))?;
            }
            #[cfg(not(target_os = "macos"))]
            cli::cmd_check(&cli)?;
            return Ok(());
        }
        "list-espeak-variants" => {
            let startup = engine::EngineStartup::read(
                "espeak",
                cli.piper_model.as_deref(),
                cli.voice_library.as_deref(),
                cli.config_dir.as_deref(),
            )?;
            anyhow::ensure!(
                startup.permits_construction("espeak"),
                "espeak is disabled by local engine configuration"
            );
            let engine = omnivox_tts::espeak::EspeakTtsEngine::with_variant_choices(&[])?;
            println!("{}", serde_json::to_string(&engine.variant_catalogue()?)?);
            return Ok(());
        }
        "list-voices" => {
            let engine = create_engine(
                &cli.engine,
                cli.piper_model.as_deref(),
                cli.voice_library.as_deref(),
                cli.config_dir.as_deref(),
            )?;
            cli::cmd_list_voices(engine.as_ref());
            return Ok(());
        }
        "list-voices-alist" => {
            let engine = create_engine(
                &cli.engine,
                cli.piper_model.as_deref(),
                cli.voice_library.as_deref(),
                cli.config_dir.as_deref(),
            )?;
            cli::cmd_list_voices_alist(engine.as_ref());
            return Ok(());
        }
        "play-wav" => {
            let remaining: Vec<String> = std::env::args().collect();
            let idx = remaining
                .iter()
                .position(|a| a == "--play-wav")
                .unwrap_or(0);
            if idx + 1 >= remaining.len() {
                eprintln!("Usage: omnivox --play-wav <file.wav>");
                std::process::exit(1);
            }
            cli::cmd_play_wav(&cli, &remaining[idx + 1])?;
            return Ok(());
        }
        "dump-wav" => {
            let remaining: Vec<String> = std::env::args().collect();
            let dump_idx = remaining
                .iter()
                .position(|a| a == "--dump-wav")
                .unwrap_or(0);
            let dump_args: Vec<&str> = remaining[dump_idx + 1..]
                .iter()
                .map(|s| s.as_str())
                .collect();
            if dump_args.len() < 2 {
                eprintln!("Usage: omnivox --dump-wav <voice> <output.wav> [text...]");
                eprintln!("  Use an exact voice ID reported by --list-voices, or an empty string.");
                std::process::exit(1);
            }
            let voice = dump_args[0];
            let output = dump_args[1];
            let text = if dump_args.len() > 2 {
                dump_args[2..].join(" ")
            } else {
                "The quick brown fox jumps over the lazy dog".to_string()
            };
            #[cfg(target_os = "macos")]
            {
                let diagnostic_cli = cli.clone();
                let voice = voice.to_owned();
                let output = output.to_owned();
                run_macos_cli_action(move || {
                    cli::cmd_dump_wav(&diagnostic_cli, &voice, &output, &text)
                })?;
            }
            #[cfg(not(target_os = "macos"))]
            cli::cmd_dump_wav(&cli, voice, output, &text)?;
            return Ok(());
        }
        _ => {}
    }

    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .with_target(false)
        .with_level(true)
        .init();
    install_panic_diagnostics();

    info!("Omnivox v{} starting", VERSION);
    if diagnostics::synthesis_text_logging_enabled() {
        warn!(
            environment_variable = diagnostics::SYNTHESIS_TEXT_LOG_ENV,
            "Full synthesis text logging is enabled; diagnostic logs contain spoken content"
        );
    }
    let audio_backend_override = audio_backend_override(&cli)?;
    let gen_counter = Arc::new(AtomicU64::new(0));

    let created_engines = {
        #[cfg(target_os = "macos")]
        {
            info!("Initializing macOS TTS engine (ObjC bridge)");
        }
        emergency::timed("initialize-engines", || {
            create_engines(
                &cli.engine,
                cli.piper_model.as_deref(),
                cli.voice_library.as_deref(),
                cli.config_dir.as_deref(),
                Arc::clone(&gen_counter),
            )
        })?
    };
    let audio_backend = audio_backend_override.unwrap_or(created_engines.audio.backend);
    let engine = created_engines.preferred;
    let engine_registry = Arc::new(created_engines.registry);
    info!("TTS engines initialized");
    let voice_count = engine_registry
        .inventory()
        .iter()
        .map(|descriptor| descriptor.voices.len())
        .sum::<usize>();
    info!("Found {} voices", voice_count);

    info!(?audio_backend, "Initializing audio output");
    let streams = AudioStreams::new_with_output_options(
        SPEECH_MAX_DEPTH,
        TONE_MAX_DEPTH,
        SOUND_MAX_DEPTH,
        audio_backend,
        created_engines.audio.pulse_latency_ms,
        cli::audio_device_selection(&cli)?,
    )
    .map_err(|e| anyhow::anyhow!("Audio streams init failed: {}", e))?;
    let control = streams.control();
    control.bind_output_generation(gen_counter.clone());

    let mut state = TtsState {
        max_chunk_words: created_engines.speech.max_chunk_words,
        capital_pitch: Arc::new(created_engines.speech.capital_pitch.clone()),
        punctuation_tables: Arc::new(created_engines.speech.punctuation.clone()),
        ..TtsState::from_speech_defaults(Arc::new(created_engines.speech.defaults))
    };
    apply_startup_flags(&cli, &created_engines.audio, &mut state);

    let (tx, rx) = synthesis_channel();
    let runtime_health = Arc::new(RuntimeEngineHealth::new());
    let (marker_output, marker_event_handle) = spawn_marker_event_reporter();
    let (tracked_playback_tx, tracked_playback_handle) =
        spawn_tracked_playback_reporter(marker_output.clone());

    let native_plans = Arc::new(crate::native_plans::NativePlanReferences::default());
    let worker_handle = {
        let worker_native_plans = native_plans.clone();
        let worker_engine = engine.clone();
        let worker_engine_registry = engine_registry.clone();
        let worker_runtime_health = runtime_health.clone();
        let worker_control = control.clone();
        let worker_gen = gen_counter.clone();
        let loader = if std::env::var_os("OMNIVOX_REMOTE_WORKER").is_some() {
            let root = std::env::var_os("OMNIVOX_REMOTE_SOUND_ROOT");
            AudioFileLoader::with_remote_icons(root.as_deref().map(std::path::Path::new))?
        } else {
            AudioFileLoader::with_cache()
        };
        std::thread::Builder::new()
            .name("omnivox-synth".to_string())
            .spawn(move || {
                let result = panic::catch_unwind(AssertUnwindSafe(|| {
                    synthesis_worker(
                        rx,
                        worker_gen,
                        worker_engine,
                        worker_engine_registry,
                        worker_runtime_health,
                        worker_control,
                        loader,
                        tracked_playback_tx,
                        marker_output,
                        worker_native_plans,
                    )
                }));
                if let Err(payload) = result {
                    error!(
                        panic = panic_payload_message(&*payload),
                        exit_code = SYNTHESIS_WORKER_FAILURE_EXIT_CODE,
                        "Synthesis worker panicked; terminating the speech server"
                    );
                    std::process::exit(SYNTHESIS_WORKER_FAILURE_EXIT_CODE);
                }
            })
            .expect("Failed to spawn synthesis worker thread")
    };

    // On macOS, AVSpeechSynthesizer.writeUtterance:toBufferCallback: internally
    // uses the main GCD queue. If the main thread is blocked on stdin instead of
    // running a NSRunLoop, synthesis deadlocks. Fix: run the reader on a background
    // thread; main thread keeps AudioStreams alive and pumps the NSRunLoop.
    #[cfg(target_os = "macos")]
    {
        use std::sync::Mutex;
        let result: Arc<Mutex<Option<Result<()>>>> = Arc::new(Mutex::new(None));
        let result2 = result.clone();
        std::thread::Builder::new()
            .name("omnivox-reader".to_string())
            .spawn(move || {
                let r = run_server(
                    engine,
                    engine_registry,
                    runtime_health,
                    state,
                    tx,
                    control,
                    gen_counter,
                    worker_handle,
                    tracked_playback_handle,
                    marker_event_handle,
                    native_plans,
                );
                *result2.lock().unwrap() = Some(r);
                omnivox_tts::macos::stop_main_runloop();
            })
            .expect("Failed to spawn reader thread");
        omnivox_tts::macos::run_main_runloop();
        drop(streams);
        return result.lock().unwrap().take().unwrap_or(Ok(()));
    }

    #[cfg(not(target_os = "macos"))]
    run_server(
        engine,
        engine_registry,
        runtime_health,
        state,
        tx,
        control,
        gen_counter,
        worker_handle,
        tracked_playback_handle,
        marker_event_handle,
        native_plans,
    )
}

#[cfg(target_os = "macos")]
fn run_macos_cli_action(action: impl FnOnce() -> Result<()> + Send + 'static) -> Result<()> {
    let action_thread = std::thread::Builder::new()
        .name("omnivox-cli-action".to_owned())
        .spawn(move || {
            let outcome = panic::catch_unwind(AssertUnwindSafe(action));
            omnivox_tts::macos::stop_main_runloop();
            outcome
        })?;

    omnivox_tts::macos::run_main_runloop();
    match action_thread.join() {
        Ok(Ok(result)) => result,
        Ok(Err(payload)) | Err(payload) => panic::resume_unwind(payload),
    }
}

fn install_panic_diagnostics() {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |information| {
        let location = information
            .location()
            .map(|location| {
                format!(
                    "{}:{}:{}",
                    location.file(),
                    location.line(),
                    location.column()
                )
            })
            .unwrap_or_else(|| "unknown".to_owned());
        error!(
            panic = panic_payload_message(information.payload()),
            %location,
            backtrace = %Backtrace::force_capture(),
            "Omnivox panic"
        );
        previous(information);
    }));
}

fn panic_payload_message(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("non-string panic payload")
}
