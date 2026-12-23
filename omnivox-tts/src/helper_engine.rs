//! Host-side support for TTS engines backed by helper processes.

#[cfg(windows)]
use crate::native_helper::Child;
use std::collections::{HashMap, VecDeque};
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufReader, BufWriter, Read};
use std::path::{Path, PathBuf};
use std::process::ChildStdin;
#[cfg(not(windows))]
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering};
use std::sync::{mpsc, Arc, Mutex, MutexGuard, RwLock, TryLockError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde::Deserialize;
use thiserror::Error;
use tracing::{info, warn};

use omnivox_audio::ProgressivePcmCanonicalizer;

use crate::contracts::{
    AudioOutputMode, CancellationSupport, ConcurrencyModel, EngineDescriptor, PhysicalVoiceId,
};
use crate::engine_configuration::LaunchEnvironment;
use crate::engine_registry::validate_descriptor as validate_registry_descriptor;
use crate::helper_protocol::{
    read_frame, write_frame, HelperAudioFormat, HelperErrorCode, HelperMarker, HelperMarkerKind,
    HelperRequest, HelperRequestBody, HelperResponse, HelperResponseBody, HelperSynthesisSettings,
    HELPER_PROTOCOL_V2, HELPER_PROTOCOL_V3, HELPER_PROTOCOL_V4, HELPER_PROTOCOL_V5,
    MAX_HELPER_MARKERS, MAX_HELPER_SYNTHESIS_BYTES,
};
use crate::{
    AnchorResolution, AudioBuffer, ResolvedAnchor, SynthesisMarker, SynthesisMarkerKind,
    SynthesisRequest, SynthesisResult, SynthesisStreamCompletion, SynthesisStreamSink,
    SynthesisStreamStart, TtsEngine, TtsError, VoiceInfo, STANDARD_CHANNELS,
};

use crate::helper_protocol::{parameters, session};

#[path = "helper_engine/parameters.rs"]
mod native;
use native::{AppliedPlan, ParameterExchange};

#[path = "helper_engine/deadline.rs"]
mod deadline;
use deadline::{initialization_exchange, with_connection_deadline};

#[path = "helper_engine/initialization.rs"]
mod initialization;
pub use initialization::{
    initialize_external_helpers, ExternalHelperInitialization, EXTERNAL_STARTUP_BUDGET,
};

const HELPER_CANCEL_GRACE: Duration = Duration::from_millis(250);
pub const HELPER_DESCRIPTOR_CACHE_FILE_NAME: &str = "VOICE-INVENTORY.json";
const HELPER_DESCRIPTOR_CACHE_SCHEMA_VERSION: u32 = 1;
const MAX_HELPER_DESCRIPTOR_CACHE_BYTES: u64 = 1024 * 1024;
const HELPER_RESPONSE_QUEUE_CAPACITY: usize = 8;
const HELPER_CLEANUP_TIMEOUT: Duration = Duration::from_secs(5);
const HELPER_CLEANUP_POLL: Duration = Duration::from_millis(10);

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct HelperDescriptorCache {
    schema_version: u32,
    engine_id: String,
    source_identity: String,
    descriptor: EngineDescriptor,
}

#[derive(Debug, Error)]
pub enum HelperEngineError {
    #[error(transparent)]
    Protocol(#[from] crate::helper_protocol::HelperProtocolError),

    #[error("helper response belongs to request {received:?}, expected {expected}")]
    RequestMismatch {
        expected: u64,
        received: Option<u64>,
    },

    #[error("unexpected helper synthesis response: {0}")]
    UnexpectedResponse(&'static str),

    #[error("helper PCM chunk sequence {received} arrived; expected {expected}")]
    AudioSequenceMismatch { expected: u32, received: u32 },

    #[error("helper PCM chunk does not contain complete interleaved audio frames")]
    AudioFrameAlignment,

    #[error("helper synthesis exceeds the {MAX_HELPER_SYNTHESIS_BYTES}-byte limit")]
    SynthesisTooLarge,

    #[error("helper reported {reported} audio frames after returning {received}")]
    FrameCountMismatch { reported: u64, received: u64 },

    #[error("helper marker at frame {offset} exceeds the {frame_count}-frame result")]
    MarkerOutOfRange { offset: u64, frame_count: u64 },

    #[error("progressive helper marker at frame {offset} arrived after {received} audio frames")]
    MarkerBehindAudio { offset: u64, received: u64 },

    #[error("progressive helper marker at frame {received} arrived after marker frame {previous}")]
    MarkerOrderMismatch { previous: u64, received: u64 },

    #[error("helper synthesized with voice {received}, expected {expected}")]
    ActualVoiceMismatch { expected: String, received: String },

    #[error("helper returned {code:?}: {message}")]
    Remote {
        code: HelperErrorCode,
        message: String,
        retryable: bool,
    },

    #[error("helper transport failed: {0}")]
    Transport(String),

    #[error("helper timed out while waiting for {0}")]
    Timeout(&'static str),

    #[error("helper exited before returning a complete response")]
    Exited,

    #[error("helper described engine {received}, expected {expected}")]
    EngineIdMismatch { expected: String, received: String },

    #[error("helper returned an invalid engine descriptor: {0}")]
    InvalidDescriptor(String),

    #[error("helper descriptor cache is invalid: {0}")]
    DescriptorCache(String),

    #[error("helper acknowledged cancellation of request {received}, expected {expected}")]
    CancelTargetMismatch { expected: u64, received: u64 },
}

#[derive(Debug, Clone)]
pub struct HelperEngineConfig {
    pub engine_id: String,
    pub program: PathBuf,
    pub arguments: Vec<OsString>,
    /// Retained across deferred startup and every recovery connection.
    pub environment: LaunchEnvironment,
    pub startup_timeout: Duration,
    pub request_timeout: Duration,
    pub synthesis_idle_timeout: Duration,
}

impl HelperEngineConfig {
    pub fn new(engine_id: impl Into<String>, program: impl Into<PathBuf>) -> Self {
        Self::with_environment(engine_id, program, LaunchEnvironment::capture())
    }

    pub fn with_environment(
        engine_id: impl Into<String>,
        program: impl Into<PathBuf>,
        environment: LaunchEnvironment,
    ) -> Self {
        Self {
            engine_id: engine_id.into(),
            program: program.into(),
            arguments: Vec::new(),
            environment,
            startup_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(10),
            synthesis_idle_timeout: Duration::from_secs(10),
        }
    }
}

pub fn load_helper_descriptor_cache(
    path: &Path,
    expected_engine_id: &str,
) -> Result<EngineDescriptor, HelperEngineError> {
    let file =
        File::open(path).map_err(|error| HelperEngineError::DescriptorCache(error.to_string()))?;
    let metadata = file
        .metadata()
        .map_err(|error| HelperEngineError::DescriptorCache(error.to_string()))?;
    if !metadata.is_file() || metadata.len() > MAX_HELPER_DESCRIPTOR_CACHE_BYTES {
        return Err(HelperEngineError::DescriptorCache(format!(
            "cache must be a regular file no larger than {MAX_HELPER_DESCRIPTOR_CACHE_BYTES} bytes"
        )));
    }
    let mut encoded = Vec::with_capacity(metadata.len() as usize);
    file.take(MAX_HELPER_DESCRIPTOR_CACHE_BYTES + 1)
        .read_to_end(&mut encoded)
        .map_err(|error| HelperEngineError::DescriptorCache(error.to_string()))?;
    if encoded.len() as u64 > MAX_HELPER_DESCRIPTOR_CACHE_BYTES {
        return Err(HelperEngineError::DescriptorCache(format!(
            "cache exceeds the {MAX_HELPER_DESCRIPTOR_CACHE_BYTES}-byte limit"
        )));
    }
    let cache: HelperDescriptorCache = serde_json::from_slice(&encoded)
        .map_err(|error| HelperEngineError::DescriptorCache(error.to_string()))?;
    if cache.schema_version != HELPER_DESCRIPTOR_CACHE_SCHEMA_VERSION {
        return Err(HelperEngineError::DescriptorCache(format!(
            "unsupported cache schema {}",
            cache.schema_version
        )));
    }
    if cache.engine_id != expected_engine_id {
        return Err(HelperEngineError::DescriptorCache(format!(
            "cache describes {}, expected {expected_engine_id}",
            cache.engine_id
        )));
    }
    if cache.source_identity.len() != 64
        || !cache
            .source_identity
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return Err(HelperEngineError::DescriptorCache(
            "cache source identity is not a lowercase SHA-256".to_owned(),
        ));
    }
    let response = HelperResponse::for_request(
        1,
        HelperResponseBody::Descriptor {
            descriptor: cache.descriptor.clone(),
        },
    );
    response.validate()?;
    let descriptor = prepare_helper_descriptor(expected_engine_id, cache.descriptor, None)?;
    info!(
        engine_id = expected_engine_id,
        cache = %path.display(),
        voices = descriptor.voices.len(),
        "Loaded cached helper voice inventory"
    );
    Ok(descriptor)
}

fn prepare_helper_descriptor(
    expected_engine_id: &str,
    mut descriptor: EngineDescriptor,
    protocol_version: Option<u16>,
) -> Result<EngineDescriptor, HelperEngineError> {
    descriptor.capabilities.post_synthesis_dimensions =
        crate::contracts::buffered_post_synthesis_dimensions();
    validate_helper_descriptor(expected_engine_id, &descriptor, protocol_version)?;
    Ok(descriptor)
}

fn validate_helper_descriptor(
    expected_engine_id: &str,
    descriptor: &EngineDescriptor,
    protocol_version: Option<u16>,
) -> Result<(), HelperEngineError> {
    if descriptor.id != expected_engine_id {
        return Err(HelperEngineError::EngineIdMismatch {
            expected: expected_engine_id.to_owned(),
            received: descriptor.id.clone(),
        });
    }
    validate_registry_descriptor(descriptor)
        .map_err(|error| HelperEngineError::InvalidDescriptor(error.to_string()))?;
    match descriptor.capabilities.audio_output {
        AudioOutputMode::BufferedPcm => {}
        AudioOutputMode::StreamingPcm
            if protocol_version.is_none_or(|version| version >= HELPER_PROTOCOL_V5) => {}
        AudioOutputMode::StreamingPcm => {
            return Err(HelperEngineError::InvalidDescriptor(
                "streaming helper engine requires protocol version 5".to_owned(),
            ));
        }
        AudioOutputMode::ExternalPlayback => {
            return Err(HelperEngineError::InvalidDescriptor(
                "helper engine must return PCM".to_owned(),
            ));
        }
    }
    if descriptor.capabilities.concurrency != ConcurrencyModel::Serialized {
        return Err(HelperEngineError::InvalidDescriptor(
            "helper protocol version 1 requires serialized synthesis".to_owned(),
        ));
    }
    if descriptor.capabilities.cancellation != CancellationSupport::SynthesisAndPlayback {
        return Err(HelperEngineError::InvalidDescriptor(
            "helper protocol version 1 requires synthesis cancellation".to_owned(),
        ));
    }
    if !descriptor.can_synthesize() {
        return Err(HelperEngineError::InvalidDescriptor(
            "helper engine is not currently available".to_owned(),
        ));
    }
    Ok(())
}

trait HelperConnection: Send + Sync {
    fn send(&self, request: &HelperRequest) -> Result<(), HelperEngineError>;
    fn receive(&self, timeout: Duration) -> Result<HelperResponse, HelperEngineError>;
    fn send_parameters(&self, _request: &parameters::Request) -> Result<(), HelperEngineError> {
        Err(HelperEngineError::UnexpectedResponse(
            "connection does not support helper 6",
        ))
    }
    fn receive_message(&self, timeout: Duration) -> Result<session::Response, HelperEngineError> {
        self.receive(timeout).map(session::Response::Common)
    }
    /// Success confirms child reaping and reader completion. Failure must block replacement.
    fn terminate(&self) -> Result<(), HelperEngineError>;
}

trait HelperConnector: Send + Sync {
    fn connect(&self) -> Result<Arc<dyn HelperConnection>, HelperEngineError>;
}

struct ProcessHelperConnector {
    engine_id: String,
    program: PathBuf,
    arguments: Vec<OsString>,
    environment: LaunchEnvironment,
}

impl ProcessHelperConnector {
    fn new(config: &HelperEngineConfig) -> Self {
        Self {
            engine_id: config.engine_id.clone(),
            program: config.program.clone(),
            arguments: config.arguments.clone(),
            environment: config.environment.clone(),
        }
    }
}

impl HelperConnector for ProcessHelperConnector {
    fn connect(&self) -> Result<Arc<dyn HelperConnection>, HelperEngineError> {
        Ok(Arc::new(ProcessHelperConnection::spawn(
            &self.engine_id,
            &self.program,
            &self.arguments,
            &self.environment,
        )?))
    }
}

type HelperReadResult = Result<session::Response, HelperEngineError>;

struct ProcessHelperConnection {
    engine_id: String,
    child_id: u32,
    terminated: AtomicBool,
    cleanup: Mutex<()>,
    writer: Mutex<Option<BufWriter<ChildStdin>>>,
    responses: Mutex<Option<mpsc::Receiver<HelperReadResult>>>,
    child: Mutex<Child>,
    reader_handle: Mutex<Option<JoinHandle<()>>>,
}

impl ProcessHelperConnection {
    fn spawn(
        engine_id: &str,
        program: &Path,
        arguments: &[OsString],
        environment: &LaunchEnvironment,
    ) -> Result<Self, HelperEngineError> {
        info!(engine_id, "Starting TTS helper process");
        #[cfg(windows)]
        let mut child = crate::native_helper::spawn(engine_id, program, arguments, environment)
            .map_err(|error| {
                HelperEngineError::Transport(format!("could not start {engine_id} helper: {error}"))
            })?;
        #[cfg(not(windows))]
        let mut child = {
            let mut command = Command::new(program);
            environment.apply(&mut command);
            command
                .args(arguments)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::inherit())
                .spawn()
                .map_err(|error| {
                    HelperEngineError::Transport(format!(
                        "could not start {engine_id} helper: {error}"
                    ))
                })?
        };
        let child_id = child.id();
        info!(engine_id, child_id, "TTS helper process started");
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| HelperEngineError::Transport("helper stdin was not piped".to_owned()))?;
        let stdout = child.stdout.take().ok_or_else(|| {
            HelperEngineError::Transport("helper stdout was not piped".to_owned())
        })?;
        let (response_sender, response_receiver) =
            mpsc::sync_channel(HELPER_RESPONSE_QUEUE_CAPACITY);
        let connection = Self {
            engine_id: engine_id.to_owned(),
            child_id,
            terminated: AtomicBool::new(false),
            cleanup: Mutex::new(()),
            writer: Mutex::new(Some(BufWriter::new(stdin))),
            responses: Mutex::new(Some(response_receiver)),
            child: Mutex::new(child),
            reader_handle: Mutex::new(None),
        };
        let reader_engine_id = engine_id.to_owned();
        let reader_handle = std::thread::Builder::new()
            .name("omnivox-helper-reader".to_owned())
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    let result = match read_frame(&mut reader) {
                        Ok(Some(response)) => Ok(response),
                        Ok(None) => {
                            info!(
                                engine_id = reader_engine_id,
                                child_id, "TTS helper stdout closed"
                            );
                            Err(HelperEngineError::Exited)
                        }
                        Err(error) => {
                            warn!(
                                engine_id = reader_engine_id,
                                child_id,
                                %error,
                                "Could not read TTS helper response"
                            );
                            Err(error.into())
                        }
                    };
                    let terminal = result.is_err();
                    if response_sender.send(result).is_err() || terminal {
                        break;
                    }
                }
            })
            .map_err(|error| {
                HelperEngineError::Transport(format!(
                    "could not start helper reader thread: {error}"
                ))
            });
        match reader_handle {
            Ok(handle) => *connection.reader_handle.lock().unwrap() = Some(handle),
            Err(error) => {
                connection.terminate()?;
                return Err(error);
            }
        }
        Ok(connection)
    }
}

impl HelperConnection for ProcessHelperConnection {
    fn send(&self, request: &HelperRequest) -> Result<(), HelperEngineError> {
        session::validate_common_request(request)?;
        let mut writer = self.writer.lock().unwrap();
        if self.terminated.load(Ordering::Acquire) {
            return Err(HelperEngineError::Exited);
        }
        let writer = writer.as_mut().ok_or(HelperEngineError::Exited)?;
        write_frame(writer, request)?;
        Ok(())
    }

    fn send_parameters(&self, request: &parameters::Request) -> Result<(), HelperEngineError> {
        request.validate()?;
        let mut writer = self.writer.lock().unwrap();
        if self.terminated.load(Ordering::Acquire) {
            return Err(HelperEngineError::Exited);
        }
        write_frame(writer.as_mut().ok_or(HelperEngineError::Exited)?, request)?;
        Ok(())
    }

    fn receive(&self, timeout: Duration) -> Result<HelperResponse, HelperEngineError> {
        match self.receive_message(timeout)? {
            session::Response::Common(response) => Ok(response),
            _ => Err(HelperEngineError::UnexpectedResponse(
                "expected common helper response",
            )),
        }
    }

    fn receive_message(&self, timeout: Duration) -> Result<session::Response, HelperEngineError> {
        let responses = self.responses.lock().unwrap();
        let responses = responses.as_ref().ok_or(HelperEngineError::Exited)?;
        let deadline = Instant::now() + timeout;
        loop {
            if self.terminated.load(Ordering::Acquire) {
                return Err(HelperEngineError::Exited);
            }
            match responses.recv_timeout(
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(HELPER_CLEANUP_POLL),
            ) {
                Ok(result) => return result,
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() < deadline => {}
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    return Err(HelperEngineError::Timeout("helper response"));
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => return Err(HelperEngineError::Exited),
            }
        }
    }

    fn terminate(&self) -> Result<(), HelperEngineError> {
        self.terminate_before(Instant::now() + HELPER_CLEANUP_TIMEOUT)
    }
}

fn cleanup_lock<T>(
    mutex: &Mutex<T>,
    deadline: Instant,
) -> Result<MutexGuard<'_, T>, HelperEngineError> {
    loop {
        match mutex.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(_)) => {
                return Err(HelperEngineError::Transport(
                    "helper cleanup lock poisoned".to_owned(),
                ));
            }
            Err(TryLockError::WouldBlock) if Instant::now() < deadline => {
                thread::sleep(HELPER_CLEANUP_POLL);
            }
            Err(TryLockError::WouldBlock) => {
                return Err(HelperEngineError::Timeout("helper cleanup lock"))
            }
        }
    }
}

impl ProcessHelperConnection {
    fn terminate_before(&self, deadline: Instant) -> Result<(), HelperEngineError> {
        // Closing is distinct from confirmed cleanup. Every caller can retry a failed cleanup.
        self.terminated.store(true, Ordering::Release);
        let _cleanup = cleanup_lock(&self.cleanup, deadline)?;
        let mut child = cleanup_lock(&self.child, deadline)?;
        let transport = |error| HelperEngineError::Transport(format!("helper cleanup: {error}"));
        let exit_status = match child.try_wait().map_err(transport)? {
            Some(status) => status,
            None => {
                // Kill before touching stdin: another thread may be blocked writing to it.
                if let Err(error) = child.kill() {
                    // The process may have exited between try_wait and kill.
                    if child.try_wait().map_err(transport)?.is_none() {
                        return Err(transport(error));
                    }
                }
                loop {
                    if let Some(status) = child.try_wait().map_err(transport)? {
                        break status;
                    }
                    if Instant::now() >= deadline {
                        return Err(HelperEngineError::Timeout("helper process reaping"));
                    }
                    thread::sleep(HELPER_CLEANUP_POLL);
                }
            }
        };
        drop(child);
        // Discard buffered requests without flushing during retirement.
        if let Some(writer) = cleanup_lock(&self.writer, deadline)?.take() {
            let _ = writer.into_parts();
        }
        cleanup_lock(&self.responses, deadline)?.take();
        let mut reader = cleanup_lock(&self.reader_handle, deadline)?;
        if let Some(handle) = reader.as_ref() {
            while !handle.is_finished() {
                if Instant::now() >= deadline {
                    return Err(HelperEngineError::Timeout("helper reader completion"));
                }
                thread::sleep(HELPER_CLEANUP_POLL);
            }
        }
        if let Some(handle) = reader.take() {
            // A panicked reader has also finished; it cannot retain the child or its pipe.
            let _ = handle.join();
        }
        info!(
            engine_id = self.engine_id,
            child_id = self.child_id,
            status = ?exit_status,
            "TTS helper process reaped and reader finished"
        );
        Ok(())
    }
}

impl Drop for ProcessHelperConnection {
    fn drop(&mut self) {
        if let Err(error) = self.terminate() {
            warn!(engine_id = self.engine_id, child_id = self.child_id, %error,
                  "Could not confirm TTS helper cleanup");
        }
    }
}

#[derive(Debug)]
pub(crate) enum HelperSynthesisResult {
    Completed(HelperCompletedSynthesis),
    Cancelled,
}

#[derive(Debug)]
pub(crate) struct HelperCompletedSynthesis {
    samples: Vec<i16>,
    sample_rate: u32,
    channels: u16,
    actual_voice_id: String,
    markers: Vec<HelperMarker>,
}

impl HelperCompletedSynthesis {
    fn into_result(self, descriptor: &EngineDescriptor) -> Result<SynthesisResult, TtsError> {
        let voice = PhysicalVoiceId::new(descriptor.id.clone(), self.actual_voice_id);
        let (markers, anchors) = split_helper_markers(self.markers);
        if descriptor.capabilities.audio_output != AudioOutputMode::StreamingPcm
            || self.sample_rate == crate::STANDARD_SAMPLE_RATE
        {
            return SynthesisResult::from_native_i16(
                descriptor.id.clone(),
                Some(voice),
                &self.samples,
                self.sample_rate,
                self.channels,
                markers,
                anchors,
            );
        }

        // A caller collecting a progressive stream (e.g. WAV export) needs
        // the same filter tail and clock as a live consumer. Bound the expanded
        // size before allocating or resampling even a very low-rate input.
        let failure = |e: omnivox_audio::AudioError| TtsError::SynthesisFailed(e.to_string());
        let mut converter =
            ProgressivePcmCanonicalizer::new(self.sample_rate, self.channels).map_err(failure)?;
        let frames = (self.samples.len() / usize::from(self.channels)) as u64;
        let output = converter.canonical_frame_offset(frames).map_err(failure)?;
        if output
            > (MAX_HELPER_SYNTHESIS_BYTES / size_of::<i16>() / usize::from(STANDARD_CHANNELS))
                as u64
        {
            return Err(TtsError::SynthesisFailed(
                HelperEngineError::SynthesisTooLarge.to_string(),
            ));
        }
        let mut audio = AudioBuffer::empty();
        audio
            .samples
            .try_reserve_exact(output as usize * usize::from(STANDARD_CHANNELS))
            .map_err(|e| TtsError::SynthesisFailed(e.to_string()))?;
        for chunk in self.samples.chunks(4096 * usize::from(self.channels)) {
            for window in converter.push_interleaved_i16(chunk).map_err(failure)? {
                audio.samples.extend(window.samples);
            }
        }
        for window in converter.finish().map_err(failure)? {
            audio.samples.extend(window.samples);
        }
        let mut result = SynthesisResult::new(descriptor.id.clone(), Some(voice), audio, markers);
        result.anchors = anchors;
        result.rescale_timing(self.sample_rate);
        Ok(result)
    }
}

fn split_helper_markers(markers: Vec<HelperMarker>) -> (Vec<SynthesisMarker>, Vec<ResolvedAnchor>) {
    let mut synthesis_markers = Vec::new();
    let mut anchors = Vec::new();
    for marker in markers {
        let kind = match marker.kind {
            HelperMarkerKind::Word => SynthesisMarkerKind::Word,
            HelperMarkerKind::Sentence => SynthesisMarkerKind::Sentence,
            HelperMarkerKind::Phoneme => SynthesisMarkerKind::Phoneme,
            HelperMarkerKind::NativeIndex => SynthesisMarkerKind::NativeIndex,
            HelperMarkerKind::RequestedAnchor => {
                let resolution = marker.resolution.unwrap_or(AnchorResolution::Exact);
                anchors.push(ResolvedAnchor {
                    id: marker
                        .value
                        .expect("validated requested-anchor marker has an ID"),
                    frame_offset: (resolution != AnchorResolution::Omitted)
                        .then_some(marker.frame_offset),
                    resolution,
                });
                continue;
            }
        };
        synthesis_markers.push(SynthesisMarker {
            kind,
            frame_offset: marker.frame_offset,
            text_start: marker.text_start,
            text_length: marker.text_length,
            value: marker.value,
        });
    }
    (synthesis_markers, anchors)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SynthesisPhase {
    AwaitingStart,
    StreamingAudio,
    StreamingMarkers,
    Terminal,
}

pub(crate) struct HelperSynthesisCollector {
    request_id: u64,
    protocol_version: u16,
    progressive: bool,
    expected_voice_id: Option<String>,
    phase: SynthesisPhase,
    format: Option<HelperAudioFormat>,
    actual_voice_id: Option<String>,
    next_sequence: u32,
    samples: Vec<i16>,
    markers: Vec<HelperMarker>,
    last_marker_offset: Option<u64>,
}

impl HelperSynthesisCollector {
    pub(crate) fn new(
        protocol_version: u16,
        request_id: u64,
        expected_voice_id: Option<String>,
    ) -> Self {
        Self {
            request_id,
            protocol_version,
            progressive: false,
            expected_voice_id,
            phase: SynthesisPhase::AwaitingStart,
            format: None,
            actual_voice_id: None,
            next_sequence: 0,
            samples: Vec::new(),
            markers: Vec::new(),
            last_marker_offset: None,
        }
    }

    pub(crate) fn new_progressive(
        protocol_version: u16,
        request_id: u64,
        expected_voice_id: Option<String>,
    ) -> Self {
        debug_assert!(protocol_version >= HELPER_PROTOCOL_V5);
        Self {
            progressive: true,
            ..Self::new(protocol_version, request_id, expected_voice_id)
        }
    }

    pub(crate) fn accept(
        &mut self,
        response: HelperResponse,
    ) -> Result<Option<HelperSynthesisResult>, HelperEngineError> {
        response.validate()?;
        if response.protocol_version != self.protocol_version {
            return Err(HelperEngineError::UnexpectedResponse(
                "response uses a different negotiated protocol version",
            ));
        }
        if response.request_id != Some(self.request_id) {
            return Err(HelperEngineError::RequestMismatch {
                expected: self.request_id,
                received: response.request_id,
            });
        }
        if self.phase == SynthesisPhase::Terminal {
            return Err(HelperEngineError::UnexpectedResponse(
                "response after terminal result",
            ));
        }

        match response.body {
            HelperResponseBody::SynthesisStarted {
                format,
                actual_voice_id,
            } if self.phase == SynthesisPhase::AwaitingStart => {
                if let Some(expected_voice_id) = &self.expected_voice_id {
                    if actual_voice_id != *expected_voice_id {
                        return Err(HelperEngineError::ActualVoiceMismatch {
                            expected: expected_voice_id.clone(),
                            received: actual_voice_id,
                        });
                    }
                }
                self.format = Some(format);
                self.actual_voice_id = Some(actual_voice_id);
                self.phase = SynthesisPhase::StreamingAudio;
                Ok(None)
            }
            HelperResponseBody::AudioChunk { chunk }
                if self.phase == SynthesisPhase::StreamingAudio =>
            {
                if chunk.sequence != self.next_sequence {
                    return Err(HelperEngineError::AudioSequenceMismatch {
                        expected: self.next_sequence,
                        received: chunk.sequence,
                    });
                }
                let bytes = chunk.decode_bytes()?;
                let format = self
                    .format
                    .expect("streaming synthesis has an audio format");
                let audio_frame_bytes = usize::from(format.channels) * size_of::<i16>();
                if !bytes.chunks_exact(audio_frame_bytes).remainder().is_empty() {
                    return Err(HelperEngineError::AudioFrameAlignment);
                }
                let decoded_length = self
                    .samples
                    .len()
                    .checked_mul(size_of::<i16>())
                    .and_then(|length| length.checked_add(bytes.len()));
                if match decoded_length {
                    Some(length) => length > MAX_HELPER_SYNTHESIS_BYTES,
                    None => true,
                } {
                    return Err(HelperEngineError::SynthesisTooLarge);
                }
                self.samples.extend(
                    bytes
                        .chunks_exact(2)
                        .map(|sample| i16::from_le_bytes([sample[0], sample[1]])),
                );
                self.next_sequence = self.next_sequence.wrapping_add(1);
                Ok(None)
            }
            HelperResponseBody::Markers { markers }
                if matches!(
                    self.phase,
                    SynthesisPhase::StreamingAudio | SynthesisPhase::StreamingMarkers
                ) =>
            {
                if self.markers.len().saturating_add(markers.len()) > MAX_HELPER_MARKERS {
                    return Err(crate::helper_protocol::HelperProtocolError::TooManyMarkers.into());
                }
                if self.progressive {
                    let format = self
                        .format
                        .expect("streaming synthesis has an audio format");
                    let received_frames = self.samples.len() as u64 / u64::from(format.channels);
                    for marker in &markers {
                        if marker.frame_offset < received_frames {
                            return Err(HelperEngineError::MarkerBehindAudio {
                                offset: marker.frame_offset,
                                received: received_frames,
                            });
                        }
                        if self
                            .last_marker_offset
                            .is_some_and(|previous| marker.frame_offset < previous)
                        {
                            return Err(HelperEngineError::MarkerOrderMismatch {
                                previous: self.last_marker_offset.unwrap(),
                                received: marker.frame_offset,
                            });
                        }
                        self.last_marker_offset = Some(marker.frame_offset);
                    }
                }
                self.markers.extend(markers);
                if !self.progressive {
                    self.phase = SynthesisPhase::StreamingMarkers;
                }
                Ok(None)
            }
            HelperResponseBody::SynthesisCompleted { frame_count }
                if matches!(
                    self.phase,
                    SynthesisPhase::StreamingAudio | SynthesisPhase::StreamingMarkers
                ) =>
            {
                let format = self
                    .format
                    .expect("streaming synthesis has an audio format");
                let received_frame_count = self.samples.len() as u64 / u64::from(format.channels);
                if frame_count != received_frame_count {
                    return Err(HelperEngineError::FrameCountMismatch {
                        reported: frame_count,
                        received: received_frame_count,
                    });
                }
                if let Some(marker) = self
                    .markers
                    .iter()
                    .find(|marker| marker.frame_offset > frame_count)
                {
                    return Err(HelperEngineError::MarkerOutOfRange {
                        offset: marker.frame_offset,
                        frame_count,
                    });
                }
                self.phase = SynthesisPhase::Terminal;
                Ok(Some(HelperSynthesisResult::Completed(
                    HelperCompletedSynthesis {
                        samples: std::mem::take(&mut self.samples),
                        sample_rate: format.sample_rate,
                        channels: format.channels,
                        actual_voice_id: self
                            .actual_voice_id
                            .take()
                            .expect("streaming synthesis has an actual voice"),
                        markers: std::mem::take(&mut self.markers),
                    },
                )))
            }
            HelperResponseBody::SynthesisCancelled => {
                self.phase = SynthesisPhase::Terminal;
                Ok(Some(HelperSynthesisResult::Cancelled))
            }
            HelperResponseBody::Error {
                code,
                message,
                retryable,
            } => {
                self.phase = SynthesisPhase::Terminal;
                Err(HelperEngineError::Remote {
                    code,
                    message,
                    retryable,
                })
            }
            HelperResponseBody::SynthesisStarted { .. } => Err(
                HelperEngineError::UnexpectedResponse("duplicate synthesis_started"),
            ),
            HelperResponseBody::AudioChunk { .. }
                if self.phase == SynthesisPhase::StreamingMarkers =>
            {
                Err(HelperEngineError::UnexpectedResponse(
                    "audio_chunk after marker stream",
                ))
            }
            HelperResponseBody::AudioChunk { .. }
            | HelperResponseBody::Markers { .. }
            | HelperResponseBody::SynthesisCompleted { .. } => Err(
                HelperEngineError::UnexpectedResponse("synthesis data before synthesis_started"),
            ),
            HelperResponseBody::Hello { .. }
            | HelperResponseBody::Descriptor { .. }
            | HelperResponseBody::Pong
            | HelperResponseBody::CancelAccepted { .. }
            | HelperResponseBody::ShuttingDown => Err(HelperEngineError::UnexpectedResponse(
                "non-synthesis response in synthesis stream",
            )),
        }
    }
}

struct ProgressiveHelperCollector<'a> {
    request_id: u64,
    protocol_version: u16,
    engine_id: String,
    expected_voice_id: Option<String>,
    degraded_acss: Vec<crate::contracts::AcssDimension>,
    phase: SynthesisPhase,
    next_sequence: u32,
    format: Option<HelperAudioFormat>,
    canonicalizer: Option<ProgressivePcmCanonicalizer>,
    source_frame_count: u64,
    frame_count: u64,
    pcm_bytes: usize,
    canonical_pcm_bytes: usize,
    marker_count: usize,
    last_marker_offset: Option<u64>,
    sink: &'a mut dyn SynthesisStreamSink,
    consumer_stopped: bool,
    consumer_error: Option<TtsError>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProgressiveHelperSynthesisResult {
    Completed,
    Cancelled,
}

impl<'a> ProgressiveHelperCollector<'a> {
    fn new(
        request_id: u64,
        protocol_version: u16,
        engine_id: String,
        expected_voice_id: Option<String>,
        degraded_acss: Vec<crate::contracts::AcssDimension>,
        sink: &'a mut dyn SynthesisStreamSink,
    ) -> Self {
        debug_assert!(protocol_version >= HELPER_PROTOCOL_V5);
        Self {
            request_id,
            protocol_version,
            engine_id,
            expected_voice_id,
            degraded_acss,
            phase: SynthesisPhase::AwaitingStart,
            next_sequence: 0,
            format: None,
            canonicalizer: None,
            source_frame_count: 0,
            frame_count: 0,
            pcm_bytes: 0,
            canonical_pcm_bytes: 0,
            marker_count: 0,
            last_marker_offset: None,
            sink,
            consumer_stopped: false,
            consumer_error: None,
        }
    }

    fn take_consumer_error(&mut self) -> Option<TtsError> {
        self.consumer_error.take()
    }

    fn accept(
        &mut self,
        response: HelperResponse,
    ) -> Result<Option<ProgressiveHelperSynthesisResult>, HelperEngineError> {
        response.validate()?;
        if response.protocol_version != self.protocol_version {
            return Err(HelperEngineError::UnexpectedResponse(
                "response uses a different negotiated protocol version",
            ));
        }
        if response.request_id != Some(self.request_id) {
            return Err(HelperEngineError::RequestMismatch {
                expected: self.request_id,
                received: response.request_id,
            });
        }
        if self.phase == SynthesisPhase::Terminal {
            return Err(HelperEngineError::UnexpectedResponse(
                "response after terminal result",
            ));
        }

        match response.body {
            HelperResponseBody::SynthesisStarted {
                format,
                actual_voice_id,
            } if self.phase == SynthesisPhase::AwaitingStart => {
                if let Some(expected_voice_id) = &self.expected_voice_id {
                    if actual_voice_id != *expected_voice_id {
                        return Err(HelperEngineError::ActualVoiceMismatch {
                            expected: expected_voice_id.clone(),
                            received: actual_voice_id,
                        });
                    }
                }
                let canonicalizer =
                    ProgressivePcmCanonicalizer::new(format.sample_rate, format.channels).map_err(
                        |error| {
                            HelperEngineError::Transport(format!(
                                "progressive helper PCM cannot be canonicalized: {error}"
                            ))
                        },
                    )?;
                let start = SynthesisStreamStart {
                    engine_id: self.engine_id.clone(),
                    actual_voice: Some(PhysicalVoiceId::new(
                        self.engine_id.clone(),
                        actual_voice_id,
                    )),
                    degraded_acss: self.degraded_acss.clone(),
                };
                self.format = Some(format);
                self.canonicalizer = Some(canonicalizer);
                self.phase = SynthesisPhase::StreamingAudio;
                if let Err(error) = self.sink.start(start) {
                    self.consumer_stopped = true;
                    self.consumer_error = Some(error);
                }
                Ok(None)
            }
            HelperResponseBody::AudioChunk { chunk }
                if self.phase == SynthesisPhase::StreamingAudio =>
            {
                if chunk.sequence != self.next_sequence {
                    return Err(HelperEngineError::AudioSequenceMismatch {
                        expected: self.next_sequence,
                        received: chunk.sequence,
                    });
                }
                let bytes = chunk.decode_bytes()?;
                let format = self
                    .format
                    .expect("progressive synthesis has an audio format");
                let frame_bytes = usize::from(format.channels) * std::mem::size_of::<i16>();
                if !bytes.len().is_multiple_of(frame_bytes) {
                    return Err(HelperEngineError::AudioFrameAlignment);
                }
                self.pcm_bytes = self
                    .pcm_bytes
                    .checked_add(bytes.len())
                    .filter(|size| *size <= MAX_HELPER_SYNTHESIS_BYTES)
                    .ok_or(HelperEngineError::SynthesisTooLarge)?;
                let samples = bytes
                    .chunks_exact(std::mem::size_of::<i16>())
                    .map(|sample| i16::from_le_bytes([sample[0], sample[1]]))
                    .collect::<Vec<_>>();
                self.source_frame_count = self
                    .source_frame_count
                    .checked_add((bytes.len() / frame_bytes) as u64)
                    .ok_or(HelperEngineError::SynthesisTooLarge)?;
                let windows = self
                    .canonicalizer
                    .as_mut()
                    .expect("progressive synthesis has a PCM canonicalizer")
                    .push_interleaved_i16(&samples)
                    .map_err(|error| HelperEngineError::Transport(error.to_string()))?;
                self.forward_audio(windows)?;
                self.next_sequence = self.next_sequence.checked_add(1).ok_or_else(|| {
                    HelperEngineError::Transport("helper PCM sequence overflowed".to_owned())
                })?;
                Ok(None)
            }
            HelperResponseBody::Markers { mut markers }
                if self.phase == SynthesisPhase::StreamingAudio =>
            {
                self.marker_count = self
                    .marker_count
                    .checked_add(markers.len())
                    .filter(|count| *count <= MAX_HELPER_MARKERS)
                    .ok_or(crate::helper_protocol::HelperProtocolError::TooManyMarkers)?;
                for marker in &markers {
                    if marker.frame_offset < self.source_frame_count {
                        return Err(HelperEngineError::MarkerBehindAudio {
                            offset: marker.frame_offset,
                            received: self.source_frame_count,
                        });
                    }
                    if self
                        .last_marker_offset
                        .is_some_and(|previous| marker.frame_offset < previous)
                    {
                        return Err(HelperEngineError::MarkerOrderMismatch {
                            previous: self.last_marker_offset.unwrap(),
                            received: marker.frame_offset,
                        });
                    }
                    self.last_marker_offset = Some(marker.frame_offset);
                }
                let canonicalizer = self
                    .canonicalizer
                    .as_ref()
                    .expect("progressive synthesis has a PCM canonicalizer");
                for marker in &mut markers {
                    marker.frame_offset = canonicalizer
                        .canonical_frame_offset(marker.frame_offset)
                        .map_err(|error| HelperEngineError::Transport(error.to_string()))?;
                }
                let (markers, anchors) = split_helper_markers(markers);
                if !self.consumer_stopped {
                    if let Err(error) = self.sink.markers(markers, anchors) {
                        self.consumer_stopped = true;
                        self.consumer_error = Some(error);
                    }
                }
                Ok(None)
            }
            HelperResponseBody::SynthesisCompleted { frame_count }
                if self.phase == SynthesisPhase::StreamingAudio =>
            {
                if frame_count != self.source_frame_count {
                    return Err(HelperEngineError::FrameCountMismatch {
                        reported: frame_count,
                        received: self.source_frame_count,
                    });
                }
                if let Some(offset) = self
                    .last_marker_offset
                    .filter(|offset| *offset > frame_count)
                {
                    return Err(HelperEngineError::MarkerOutOfRange {
                        offset,
                        frame_count,
                    });
                }
                let windows = self
                    .canonicalizer
                    .as_mut()
                    .expect("progressive synthesis has a PCM canonicalizer")
                    .finish()
                    .map_err(|error| HelperEngineError::Transport(error.to_string()))?;
                self.forward_audio(windows)?;
                self.phase = SynthesisPhase::Terminal;
                Ok(Some(ProgressiveHelperSynthesisResult::Completed))
            }
            HelperResponseBody::SynthesisCancelled => {
                self.phase = SynthesisPhase::Terminal;
                Ok(Some(ProgressiveHelperSynthesisResult::Cancelled))
            }
            HelperResponseBody::Error {
                code,
                message,
                retryable,
            } => {
                self.phase = SynthesisPhase::Terminal;
                Err(HelperEngineError::Remote {
                    code,
                    message,
                    retryable,
                })
            }
            HelperResponseBody::SynthesisStarted { .. } => Err(
                HelperEngineError::UnexpectedResponse("duplicate synthesis_started"),
            ),
            HelperResponseBody::AudioChunk { .. }
            | HelperResponseBody::Markers { .. }
            | HelperResponseBody::SynthesisCompleted { .. } => Err(
                HelperEngineError::UnexpectedResponse("synthesis data before synthesis_started"),
            ),
            HelperResponseBody::Hello { .. }
            | HelperResponseBody::Descriptor { .. }
            | HelperResponseBody::Pong
            | HelperResponseBody::CancelAccepted { .. }
            | HelperResponseBody::ShuttingDown => Err(HelperEngineError::UnexpectedResponse(
                "non-synthesis response in synthesis stream",
            )),
        }
    }

    fn forward_audio(&mut self, windows: Vec<AudioBuffer>) -> Result<(), HelperEngineError> {
        for window in windows {
            let bytes = window
                .frame_count()
                .checked_mul(usize::from(STANDARD_CHANNELS))
                .and_then(|samples| samples.checked_mul(std::mem::size_of::<i16>()))
                .ok_or(HelperEngineError::SynthesisTooLarge)?;
            self.canonical_pcm_bytes = self
                .canonical_pcm_bytes
                .checked_add(bytes)
                .filter(|bytes| *bytes <= MAX_HELPER_SYNTHESIS_BYTES)
                .ok_or(HelperEngineError::SynthesisTooLarge)?;
            self.frame_count = self
                .frame_count
                .checked_add(window.frame_count() as u64)
                .ok_or(HelperEngineError::SynthesisTooLarge)?;
            if !self.consumer_stopped {
                if let Err(error) = self.sink.audio(window) {
                    self.consumer_stopped = true;
                    self.consumer_error = Some(error);
                }
            }
        }
        Ok(())
    }
}

const CANCELLATION_ACTIVE: u8 = 0;
const CANCELLATION_TERMINAL: u8 = 1;
const CANCELLATION_RETIRING: u8 = 2;

/// One cancellation/watchdog owner retained until both protocol requests finish.
struct TargetCancellation {
    cancel_request_id: u64,
    state: AtomicU8,
    response_consumed: AtomicBool,
}

impl TargetCancellation {
    fn new(cancel_request_id: u64) -> Self {
        Self {
            cancel_request_id,
            state: AtomicU8::new(CANCELLATION_ACTIVE),
            response_consumed: AtomicBool::new(false),
        }
    }

    fn mark_target_terminal(&self) {
        let _ = self.state.compare_exchange(
            CANCELLATION_ACTIVE,
            CANCELLATION_TERMINAL,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }

    fn begin_retirement(&self) -> bool {
        self.state
            .compare_exchange(
                CANCELLATION_ACTIVE,
                CANCELLATION_RETIRING,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
    }

    fn mark_response_consumed(&self) {
        self.response_consumed.store(true, Ordering::Release);
    }

    fn response_consumed(&self) -> bool {
        self.response_consumed.load(Ordering::Acquire)
    }

    fn target_is_terminal(&self) -> bool {
        self.state.load(Ordering::Acquire) != CANCELLATION_ACTIVE
    }

    fn retirement_started(&self) -> bool {
        self.state.load(Ordering::Acquire) == CANCELLATION_RETIRING
    }
}

pub struct HelperTtsEngine {
    config: HelperEngineConfig,
    connector: Arc<dyn HelperConnector>,
    connection: RwLock<Option<Arc<dyn HelperConnection>>>,
    // Holds ownership until cleanup succeeds; also serializes retirement with admission.
    retiring_connection: Mutex<Option<Arc<dyn HelperConnection>>>,
    descriptor: RwLock<Option<EngineDescriptor>>,
    descriptor_is_deferred: AtomicBool,
    protocol_version: AtomicU64,
    parameter_cache_epoch: AtomicU64,
    next_request_id: AtomicU64,
    stop_epoch: AtomicU64,
    active_request_id: Arc<AtomicU64>,
    cancellations_by_target: Mutex<HashMap<u64, Arc<TargetCancellation>>>,
    // A timed-out initialization keeps its handle here and an Arc to this owner
    // in the worker. Only finished workers are joined, before another admission.
    initialization: Mutex<Option<JoinHandle<()>>>,
    lifecycle: Mutex<()>,
    dispatch: Mutex<()>,
    applied_plans: Mutex<VecDeque<AppliedPlan>>,
}

impl HelperTtsEngine {
    /// Retain ownership before the first launch. Hosts that support explicit
    /// rescans keep this object on failure, so unconfirmed cleanup prevents a
    /// replacement process instead of being lost with a failed constructor.
    pub fn prepare(config: HelperEngineConfig) -> Result<Self, HelperEngineError> {
        let connector = Arc::new(ProcessHelperConnector::new(&config));
        Self::without_connection(config, connector, None)
    }

    /// Explicit live discovery on the retained owner, including after a host
    /// rejects a negotiated descriptor. Replacement waits for prior cleanup.
    pub fn refresh_connection(&self) -> Result<(), HelperEngineError> {
        let _lifecycle = self.lifecycle.lock().unwrap();
        self.install_fresh_connection()
    }

    pub fn new(config: HelperEngineConfig) -> Result<Self, HelperEngineError> {
        let connector = Arc::new(ProcessHelperConnector::new(&config));
        Self::with_connector(config, connector)
    }

    /// Register a helper from a validated cached descriptor and connect on first use.
    pub fn new_deferred(
        config: HelperEngineConfig,
        descriptor: EngineDescriptor,
    ) -> Result<Self, HelperEngineError> {
        let connector = Arc::new(ProcessHelperConnector::new(&config));
        Self::with_deferred_connector(config, connector, descriptor)
    }

    fn with_connector(
        config: HelperEngineConfig,
        connector: Arc<dyn HelperConnector>,
    ) -> Result<Self, HelperEngineError> {
        let engine = Self::without_connection(config, connector, None)?;
        engine.install_fresh_connection()?;
        Ok(engine)
    }

    fn with_deferred_connector(
        config: HelperEngineConfig,
        connector: Arc<dyn HelperConnector>,
        descriptor: EngineDescriptor,
    ) -> Result<Self, HelperEngineError> {
        let descriptor = prepare_helper_descriptor(&config.engine_id, descriptor, None)?;
        Self::without_connection(config, connector, Some(descriptor))
    }

    fn without_connection(
        config: HelperEngineConfig,
        connector: Arc<dyn HelperConnector>,
        descriptor: Option<EngineDescriptor>,
    ) -> Result<Self, HelperEngineError> {
        if config.engine_id.is_empty() {
            return Err(HelperEngineError::InvalidDescriptor(
                "configured engine ID is empty".to_owned(),
            ));
        }
        if config.startup_timeout.is_zero()
            || config.request_timeout.is_zero()
            || config.synthesis_idle_timeout.is_zero()
        {
            return Err(HelperEngineError::InvalidDescriptor(
                "helper timeouts must be positive".to_owned(),
            ));
        }

        let descriptor_is_deferred = descriptor.is_some();
        Ok(Self {
            config,
            connector,
            connection: RwLock::new(None),
            retiring_connection: Mutex::new(None),
            descriptor: RwLock::new(descriptor),
            descriptor_is_deferred: AtomicBool::new(descriptor_is_deferred),
            protocol_version: AtomicU64::new(0),
            parameter_cache_epoch: AtomicU64::new(0),
            next_request_id: AtomicU64::new(1),
            stop_epoch: AtomicU64::new(0),
            active_request_id: Arc::new(AtomicU64::new(0)),
            cancellations_by_target: Mutex::new(HashMap::new()),
            initialization: Mutex::new(None),
            lifecycle: Mutex::new(()),
            dispatch: Mutex::new(()),
            applied_plans: Mutex::new(VecDeque::new()),
        })
    }

    fn allocate_request_id(&self) -> u64 {
        loop {
            let request_id = self.next_request_id.fetch_add(1, Ordering::AcqRel);
            if request_id != 0 {
                return request_id;
            }
        }
    }

    /// Start and retain a deferred helper connection without synthesizing.
    ///
    /// Returns `true` when this call installed a connection and `false` when
    /// one was already ready. A later synthesis retries normally after an
    /// unsuccessful pre-warm attempt.
    pub fn prewarm_connection(&self) -> Result<bool, HelperEngineError> {
        let _lifecycle = self.lifecycle.lock().unwrap();
        if self.current_connection().is_ok() {
            return Ok(false);
        }
        info!(
            engine_id = self.config.engine_id,
            "Pre-warming deferred TTS helper connection"
        );
        self.install_fresh_connection()?;
        Ok(true)
    }

    fn install_fresh_connection(&self) -> Result<(), HelperEngineError> {
        self.install_fresh_connection_with(None, |connection, descriptor, protocol_version| {
            self.publish_connection(connection, descriptor, protocol_version, None)
        })
    }

    fn install_fresh_connection_with(
        &self,
        deadline: Option<Instant>,
        publish: impl FnOnce(
            Arc<dyn HelperConnection>,
            EngineDescriptor,
            u16,
        ) -> Result<(), HelperEngineError>,
    ) -> Result<(), HelperEngineError> {
        let started_at = Instant::now();
        info!(
            engine_id = self.config.engine_id,
            "Installing fresh TTS helper connection"
        );
        let mut retiring = self.retiring_connection.lock().unwrap();
        if let Some(connection) = retiring.as_ref() {
            connection.terminate()?;
        }
        *retiring = self.connection.write().unwrap().take();
        if let Some(connection) = retiring.as_ref() {
            connection.terminate()?;
        }
        *retiring = None;
        self.cancellations_by_target.lock().unwrap().clear();
        self.applied_plans.lock().unwrap().clear();

        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(HelperEngineError::Timeout("external startup budget"));
        }
        let connection = self.connector.connect()?;
        // A failed greeting also owns a process that must be reaped before retrying.
        *retiring = Some(Arc::clone(&connection));
        let (descriptor, protocol_version) = match self.negotiate(&connection, deadline) {
            Ok(negotiated) => negotiated,
            Err(error) => {
                connection.terminate()?;
                *retiring = None;
                return Err(error);
            }
        };
        if self.descriptor_is_deferred.load(Ordering::Acquire) {
            let cached_descriptor = self.descriptor.read().unwrap();
            if cached_descriptor.as_ref() != Some(&descriptor) {
                drop(cached_descriptor);
                connection.terminate()?;
                *retiring = None;
                return Err(HelperEngineError::InvalidDescriptor(
                    "live helper descriptor differs from its cached voice inventory".to_owned(),
                ));
            }
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            connection.terminate()?;
            *retiring = None;
            return Err(HelperEngineError::Timeout("external startup budget"));
        }
        if let Err(error) = publish(Arc::clone(&connection), descriptor, protocol_version) {
            connection.terminate()?;
            *retiring = None;
            return Err(error);
        }
        *retiring = None;
        info!(
            engine_id = self.config.engine_id,
            protocol_version,
            elapsed_ms = started_at.elapsed().as_millis(),
            "TTS helper connection ready"
        );
        Ok(())
    }

    // The installer retains lifecycle and retirement ownership while publishing,
    // including when the admission caller accepts an owned worker's result.
    fn publish_connection(
        &self,
        connection: Arc<dyn HelperConnection>,
        descriptor: EngineDescriptor,
        protocol_version: u16,
        deadline: Option<Instant>,
    ) -> Result<(), HelperEngineError> {
        let mut published_descriptor =
            initialization::publication_lock(&self.descriptor, deadline)?;
        let mut current = initialization::publication_lock(&self.connection, deadline)?;
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            return Err(HelperEngineError::Timeout("external startup budget"));
        }
        // All potentially waiting locks are acquired before deciding to publish.
        // The admission caller alone commits this state, before returning success.
        *published_descriptor = Some(descriptor);
        self.descriptor_is_deferred.store(false, Ordering::Release);
        self.protocol_version
            .store(u64::from(protocol_version), Ordering::Release);
        let epoch = self
            .parameter_cache_epoch
            .load(Ordering::Relaxed)
            .saturating_add(1);
        self.parameter_cache_epoch.store(epoch, Ordering::Release);
        *current = Some(connection);
        Ok(())
    }

    fn negotiate(
        &self,
        connection: &Arc<dyn HelperConnection>,
        deadline: Option<Instant>,
    ) -> Result<(EngineDescriptor, u16), HelperEngineError> {
        let mut negotiated_response = None;
        for (index, protocol_version) in session::VERSIONS.iter().enumerate() {
            let hello_id = self.allocate_request_id();
            let request = HelperRequest::with_version(
                *protocol_version,
                hello_id,
                HelperRequestBody::Hello {
                    supported_protocol_versions: session::VERSIONS[index..].to_vec(),
                },
            );
            let response = initialization_exchange(
                connection,
                &request,
                self.config.startup_timeout,
                deadline,
            )?;
            let try_older = matches!(
                response.body,
                HelperResponseBody::Error {
                    code: HelperErrorCode::UnsupportedVersion,
                    ..
                }
            ) && index + 1 < session::VERSIONS.len();
            if try_older {
                continue;
            }
            negotiated_response = Some(response);
            break;
        }
        let response = negotiated_response.expect("helper protocol version list is nonempty");
        let response_version = response.protocol_version;
        let selected_protocol_version = match response.body {
            HelperResponseBody::Hello {
                selected_protocol_version,
                ..
            } if session::VERSIONS.contains(&selected_protocol_version)
                && selected_protocol_version == response_version =>
            {
                selected_protocol_version
            }
            HelperResponseBody::Error {
                code,
                message,
                retryable,
            } => {
                return Err(HelperEngineError::Remote {
                    code,
                    message,
                    retryable,
                });
            }
            _ => {
                return Err(HelperEngineError::UnexpectedResponse(
                    "expected hello response",
                ));
            }
        };

        let describe_id = self.allocate_request_id();
        let request = HelperRequest::with_version(
            selected_protocol_version,
            describe_id,
            HelperRequestBody::Describe,
        );
        let response =
            initialization_exchange(connection, &request, self.config.request_timeout, deadline)?;
        if response.protocol_version != selected_protocol_version {
            return Err(HelperEngineError::UnexpectedResponse(
                "descriptor uses a different negotiated protocol version",
            ));
        }
        let descriptor = match response.body {
            HelperResponseBody::Descriptor { descriptor } => descriptor,
            HelperResponseBody::Error {
                code,
                message,
                retryable,
            } => {
                return Err(HelperEngineError::Remote {
                    code,
                    message,
                    retryable,
                });
            }
            _ => {
                return Err(HelperEngineError::UnexpectedResponse(
                    "expected descriptor response",
                ));
            }
        };
        let descriptor = prepare_helper_descriptor(
            &self.config.engine_id,
            descriptor,
            Some(selected_protocol_version),
        )?;
        Ok((descriptor, selected_protocol_version))
    }

    fn current_connection(&self) -> Result<Arc<dyn HelperConnection>, HelperEngineError> {
        self.connection
            .read()
            .unwrap()
            .as_ref()
            .cloned()
            .ok_or(HelperEngineError::Exited)
    }

    fn connection_for_synthesis(&self) -> Result<Arc<dyn HelperConnection>, HelperEngineError> {
        match self.current_connection() {
            Ok(connection) => Ok(connection),
            Err(HelperEngineError::Exited) => {
                if self.descriptor_is_deferred.load(Ordering::Acquire) {
                    info!(
                        engine_id = self.config.engine_id,
                        "Starting deferred TTS helper before first synthesis"
                    );
                } else {
                    info!(
                        engine_id = self.config.engine_id,
                        "Restarting invalidated TTS helper before synthesis"
                    );
                }
                self.install_fresh_connection()?;
                self.current_connection()
            }
            Err(error) => Err(error),
        }
    }

    fn consume_cancel_response(
        &self,
        response: &HelperResponse,
    ) -> Result<bool, HelperEngineError> {
        let Some(request_id) = response.request_id else {
            return Ok(false);
        };
        let mut cancellations = self.cancellations_by_target.lock().unwrap();
        let Some(expected_target) = cancellations.iter().find_map(|(target, cancellation)| {
            (cancellation.cancel_request_id == request_id).then_some(*target)
        }) else {
            return Ok(false);
        };
        match &response.body {
            HelperResponseBody::CancelAccepted { target_request_id }
                if *target_request_id == expected_target => {}
            HelperResponseBody::CancelAccepted { target_request_id } => {
                return Err(HelperEngineError::CancelTargetMismatch {
                    expected: expected_target,
                    received: *target_request_id,
                });
            }
            // A failed cancel still retains the target owner so its one
            // watchdog can retire a helper that never becomes terminal.
            HelperResponseBody::Error { .. } => {}
            _ => return Ok(false),
        }
        let remove = cancellations
            .get(&expected_target)
            .is_some_and(|cancellation| {
                // A target may finish before this response is read.  Retain
                // its tombstone until both sides of the cancellation finish.
                cancellation.mark_response_consumed();
                cancellation.target_is_terminal()
            });
        if remove {
            cancellations.remove(&expected_target);
        }
        Ok(true)
    }

    fn invalidate_connection(&self, connection: &Arc<dyn HelperConnection>) {
        let mut retiring = self.retiring_connection.lock().unwrap();
        let removed = {
            let mut current = self.connection.write().unwrap();
            if current
                .as_ref()
                .is_some_and(|candidate| Arc::ptr_eq(candidate, connection))
            {
                current.take()
            } else {
                None
            }
        };
        if let Some(connection) = removed {
            *retiring = Some(connection);
            if let Err(error) = retiring.as_ref().unwrap().terminate() {
                warn!(engine_id = self.config.engine_id, %error,
                      "Helper cleanup unconfirmed; replacement remains blocked");
            } else {
                *retiring = None;
            }
        }
    }

    fn synthesis_error(
        &self,
        connection: &Arc<dyn HelperConnection>,
        request_id: u64,
        error: HelperEngineError,
    ) -> TtsError {
        warn!(
            engine_id = self.config.engine_id,
            request_id,
            %error,
            "TTS helper synthesis failed"
        );
        let invalidates_connection = match &error {
            HelperEngineError::Remote {
                code: HelperErrorCode::SynthesisFailed,
                retryable: true,
                ..
            } => true,
            HelperEngineError::Remote { .. } => false,
            _ => true,
        };
        if invalidates_connection {
            self.invalidate_connection(connection);
        }
        Self::map_error(error)
    }

    fn map_error(error: HelperEngineError) -> TtsError {
        match error {
            HelperEngineError::Remote {
                code: HelperErrorCode::VoiceNotFound,
                message,
                ..
            } => TtsError::VoiceNotFound(message),
            HelperEngineError::Remote {
                code: HelperErrorCode::NotAvailable | HelperErrorCode::UnsupportedVersion,
                ..
            } => TtsError::NotAvailable,
            HelperEngineError::Remote {
                code:
                    HelperErrorCode::InvalidRequest
                    | HelperErrorCode::PayloadTooLarge
                    | HelperErrorCode::InvalidParameter,
                message,
                ..
            } => TtsError::InvalidParameter(message),
            other => TtsError::SynthesisFailed(other.to_string()),
        }
    }
}

impl HelperTtsEngine {
    fn dispatch_synthesis_request(
        &self,
        connection: &Arc<dyn HelperConnection>,
        request_id: u64,
        stop_epoch: u64,
        exchange: &ParameterExchange,
    ) -> Result<ActiveRequestGuard<'_>, TtsError> {
        // Construct the owner before the dispatch guard so an error releases
        // dispatch before ActiveRequestGuard takes it again during Drop.
        let active = ActiveRequestGuard {
            request_id,
            active_request_id: &self.active_request_id,
            cancellations_by_target: &self.cancellations_by_target,
            dispatch: &self.dispatch,
        };
        let dispatch = self.dispatch.lock().unwrap();
        {
            // Stop uses this short-held lock to select its target and arm a
            // watchdog, even when the request write still holds dispatch.
            let _cancellations = self.cancellations_by_target.lock().unwrap();
            if self.stop_epoch.load(Ordering::Acquire) != stop_epoch {
                return Err(TtsError::SynthesisFailed(
                    "helper synthesis cancelled before dispatch".to_owned(),
                ));
            }
            self.active_request_id.store(request_id, Ordering::Release);
        }
        let result = with_connection_deadline(
            connection,
            Instant::now() + self.config.synthesis_idle_timeout,
            "helper synthesis write",
            |_| exchange.send(connection),
        );
        drop(dispatch);
        result.map_err(|error| self.synthesis_error(connection, request_id, error))?;
        Ok(active)
    }

    fn synthesize_inner(
        &self,
        request: &SynthesisRequest,
        parameters: Option<&parameters::VoiceParameters>,
        application: &mut dyn FnMut(&parameters::NativeApplication),
    ) -> Result<SynthesisResult, TtsError> {
        let stop_epoch = self.stop_epoch.load(Ordering::Acquire);
        let _lifecycle = self.lifecycle.lock().unwrap();
        let connection = self.connection_for_synthesis().map_err(Self::map_error)?;
        let descriptor = self.descriptor();
        let protocol_version = self.protocol_version.load(Ordering::Acquire) as u16;
        let request_id = self.allocate_request_id();
        let started_at = Instant::now();
        let voice_id = request.voice_id_for_engine(&descriptor.id)?;
        let requested_voice_id = if voice_id.is_empty() {
            None
        } else {
            Some(voice_id.to_owned())
        };
        let acss = &request.normalized_acss;
        let supported_acss = &descriptor.capabilities.acss;
        let extended_acss = protocol_version >= HELPER_PROTOCOL_V3;
        let maximum_rate = if protocol_version >= HELPER_PROTOCOL_V4 {
            2.0
        } else {
            1.0
        };
        let helper_rate = if request.settings.rate > maximum_rate {
            maximum_rate
        } else {
            request.settings.rate
        };
        let helper_request = HelperRequest::with_version(
            protocol_version.min(HELPER_PROTOCOL_V5),
            request_id,
            HelperRequestBody::Synthesize {
                text: request.text.clone(),
                settings: HelperSynthesisSettings {
                    voice_id: requested_voice_id.clone(),
                    rate: helper_rate,
                    pitch: request.settings.pitch,
                    volume: request.settings.volume,
                    pitch_range: (extended_acss && supported_acss.pitch_range)
                        .then_some(acss.pitch_range)
                        .flatten(),
                    stress: (extended_acss && supported_acss.stress)
                        .then_some(acss.stress)
                        .flatten(),
                    richness: (extended_acss && supported_acss.richness)
                        .then_some(acss.richness)
                        .flatten(),
                },
                anchors: (protocol_version >= HELPER_PROTOCOL_V2).then(|| request.anchors.clone()),
            },
        );
        helper_request.validate().map_err(|error| {
            TtsError::InvalidParameter(format!("invalid helper synthesis request: {error}"))
        })?;
        let mut exchange = ParameterExchange::new(protocol_version, &helper_request, parameters)
            .map_err(Self::map_error)?;
        info!(
            engine_id = self.config.engine_id,
            request_id,
            voice_id,
            text_bytes = request.text.len(),
            anchors = request.anchors.len(),
            "Sending TTS helper synthesis request"
        );

        let active =
            self.dispatch_synthesis_request(&connection, request_id, stop_epoch, &exchange)?;
        let mut collector = if descriptor.capabilities.audio_output == AudioOutputMode::StreamingPcm
        {
            HelperSynthesisCollector::new_progressive(
                protocol_version.min(HELPER_PROTOCOL_V5),
                request_id,
                requested_voice_id,
            )
        } else {
            HelperSynthesisCollector::new(
                protocol_version.min(HELPER_PROTOCOL_V5),
                request_id,
                requested_voice_id,
            )
        };
        loop {
            let response =
                match self.receive_synthesis_response(&connection, &mut exchange, application) {
                    Ok(response) => response,
                    Err(error) => return Err(self.synthesis_error(&connection, request_id, error)),
                };
            let target_is_terminal = response.body.is_synthesis_terminal();
            let progress = match collector.accept(response) {
                Ok(progress) => progress,
                Err(error) => {
                    if target_is_terminal {
                        active.mark_target_terminal();
                    }
                    return Err(self.synthesis_error(&connection, request_id, error));
                }
            };
            if target_is_terminal {
                active.mark_target_terminal();
            }
            match progress {
                Some(HelperSynthesisResult::Completed(completed)) => {
                    let mut result = completed.into_result(&descriptor)?;
                    result.resolve_anchors(
                        request,
                        descriptor.capabilities.markers.requested_anchors,
                    );
                    result.validate(request)?;
                    info!(
                        engine_id = self.config.engine_id,
                        request_id,
                        frames = result.audio.frame_count(),
                        markers = result.markers.len(),
                        elapsed_ms = started_at.elapsed().as_millis(),
                        "TTS helper synthesis completed"
                    );
                    return Ok(result);
                }
                Some(HelperSynthesisResult::Cancelled) => {
                    return Err(TtsError::SynthesisFailed(
                        "helper synthesis cancelled".to_owned(),
                    ));
                }
                None => {}
            }
        }
    }

    fn synthesize_stream_inner(
        &self,
        request: &SynthesisRequest,
        sink: &mut dyn SynthesisStreamSink,
        parameters: Option<&parameters::VoiceParameters>,
        application: &mut dyn FnMut(&parameters::NativeApplication),
    ) -> Result<SynthesisStreamCompletion, TtsError> {
        if self.descriptor().capabilities.audio_output != AudioOutputMode::StreamingPcm {
            let result = self.synthesize_inner(request, parameters, application)?;
            return crate::synthesis::stream_buffered_result(
                request,
                self.descriptor().capabilities.markers.requested_anchors,
                result,
                sink,
            );
        }

        let stop_epoch = self.stop_epoch.load(Ordering::Acquire);
        let _lifecycle = self.lifecycle.lock().unwrap();
        let connection = self.connection_for_synthesis().map_err(Self::map_error)?;
        let descriptor = self.descriptor();
        let protocol_version = self.protocol_version.load(Ordering::Acquire) as u16;
        if protocol_version < HELPER_PROTOCOL_V5 {
            return Err(TtsError::SynthesisFailed(
                "progressive helper did not negotiate protocol version 5".to_owned(),
            ));
        }
        let request_id = self.allocate_request_id();
        let started_at = Instant::now();
        let voice_id = request.voice_id_for_engine(&descriptor.id)?;
        let requested_voice_id = if voice_id.is_empty() {
            None
        } else {
            Some(voice_id.to_owned())
        };
        let acss = &request.normalized_acss;
        let supported_acss = &descriptor.capabilities.acss;
        let helper_request = HelperRequest::with_version(
            protocol_version.min(HELPER_PROTOCOL_V5),
            request_id,
            HelperRequestBody::Synthesize {
                text: request.text.clone(),
                settings: HelperSynthesisSettings {
                    voice_id: requested_voice_id.clone(),
                    rate: request.settings.rate.min(2.0),
                    pitch: request.settings.pitch,
                    volume: request.settings.volume,
                    pitch_range: supported_acss
                        .pitch_range
                        .then_some(acss.pitch_range)
                        .flatten(),
                    stress: supported_acss.stress.then_some(acss.stress).flatten(),
                    richness: supported_acss.richness.then_some(acss.richness).flatten(),
                },
                anchors: Some(request.anchors.clone()),
            },
        );
        helper_request.validate().map_err(|error| {
            TtsError::InvalidParameter(format!("invalid helper synthesis request: {error}"))
        })?;
        let mut exchange = ParameterExchange::new(protocol_version, &helper_request, parameters)
            .map_err(Self::map_error)?;
        info!(
            engine_id = self.config.engine_id,
            request_id,
            voice_id,
            text_bytes = request.text.len(),
            anchors = request.anchors.len(),
            "Sending progressive TTS helper synthesis request"
        );

        let active =
            self.dispatch_synthesis_request(&connection, request_id, stop_epoch, &exchange)?;
        let degraded_acss = request
            .normalized_acss
            .clone()
            .degrade_for(&descriptor.capabilities.acss)
            .omitted;
        let mut collector = ProgressiveHelperCollector::new(
            request_id,
            protocol_version.min(HELPER_PROTOCOL_V5),
            descriptor.id.clone(),
            requested_voice_id,
            degraded_acss,
            sink,
        );
        let mut draining_cancelled_output = false;
        loop {
            let response =
                match self.receive_synthesis_response(&connection, &mut exchange, application) {
                    Ok(response) => response,
                    Err(error) => return Err(self.synthesis_error(&connection, request_id, error)),
                };
            let target_is_terminal = response.body.is_synthesis_terminal();
            let progress = match collector.accept(response) {
                Ok(progress) => progress,
                Err(error) => {
                    if target_is_terminal {
                        active.mark_target_terminal();
                    }
                    return Err(self.synthesis_error(&connection, request_id, error));
                }
            };
            if target_is_terminal {
                active.mark_target_terminal();
            }
            if let Some(error) = collector.take_consumer_error() {
                if self.stop_epoch.load(Ordering::Acquire) == stop_epoch {
                    return Err(self.synthesis_error(
                        &connection,
                        request_id,
                        HelperEngineError::Transport(format!(
                            "progressive synthesis consumer stopped: {error}"
                        )),
                    ));
                }
                draining_cancelled_output = true;
                info!(
                    engine_id = self.config.engine_id,
                    request_id, "Draining cancelled progressive TTS helper response"
                );
            }
            match progress {
                Some(ProgressiveHelperSynthesisResult::Completed) => {
                    if draining_cancelled_output {
                        return Err(TtsError::SynthesisFailed(
                            "helper synthesis cancelled".to_owned(),
                        ));
                    }
                    info!(
                        engine_id = self.config.engine_id,
                        request_id,
                        frames = collector.frame_count,
                        elapsed_ms = started_at.elapsed().as_millis(),
                        "Progressive TTS helper synthesis completed"
                    );
                    return Ok(SynthesisStreamCompletion {
                        frame_count: collector.frame_count,
                    });
                }
                Some(ProgressiveHelperSynthesisResult::Cancelled) => {
                    return Err(TtsError::SynthesisFailed(
                        "helper synthesis cancelled".to_owned(),
                    ));
                }
                None => {}
            }
        }
    }
}

fn receive_owned_response(
    connection: &Arc<dyn HelperConnection>,
    request_id: u64,
    timeout: Duration,
) -> Result<HelperResponse, HelperEngineError> {
    let message = connection.receive_message(timeout)?;
    message.validate()?;
    let session::Response::Common(response) = message else {
        return Err(HelperEngineError::UnexpectedResponse(
            "expected common helper response",
        ));
    };
    if response.request_id != Some(request_id) {
        return Err(HelperEngineError::RequestMismatch {
            expected: request_id,
            received: response.request_id,
        });
    }
    Ok(response)
}

struct ActiveRequestGuard<'a> {
    request_id: u64,
    active_request_id: &'a AtomicU64,
    cancellations_by_target: &'a Mutex<HashMap<u64, Arc<TargetCancellation>>>,
    dispatch: &'a Mutex<()>,
}

impl ActiveRequestGuard<'_> {
    fn mark_target_terminal(&self) {
        let mut cancellations = self.cancellations_by_target.lock().unwrap();
        let remove = cancellations
            .get(&self.request_id)
            .is_some_and(|cancellation| {
                cancellation.mark_target_terminal();
                cancellation.response_consumed() || cancellation.retirement_started()
            });
        if remove {
            cancellations.remove(&self.request_id);
        }
        // Stop selects its target under this same short-held lock. Once the
        // target is terminal, another Stop must not create a second watchdog.
        let _ = self.active_request_id.compare_exchange(
            self.request_id,
            0,
            Ordering::AcqRel,
            Ordering::Acquire,
        );
    }
}

impl Drop for ActiveRequestGuard<'_> {
    fn drop(&mut self) {
        let _dispatch = self.dispatch.lock().unwrap();
        self.mark_target_terminal();
    }
}

impl TtsEngine for HelperTtsEngine {
    fn parameter_cache_epoch(&self) -> Option<u64> {
        // Ordinary speech holds lifecycle, but does not invalidate metadata.
        // The connection lock qualifies this snapshot, not a runtime lease.
        let connection = self.connection.try_read().ok()?;
        connection.as_ref()?;
        if self.protocol_version.load(Ordering::Acquire) != u64::from(parameters::PROTOCOL_VERSION)
        {
            return None;
        }
        let epoch = self.parameter_cache_epoch.load(Ordering::Acquire);
        (epoch > 0 && epoch < u64::MAX).then_some(epoch)
    }

    fn synthesize_with_parameters(
        &self,
        request: &SynthesisRequest,
        parameters: &parameters::VoiceParameters,
    ) -> Result<(SynthesisResult, parameters::NativeApplication), TtsError> {
        HelperTtsEngine::synthesize_with_parameters(self, request, parameters)
    }

    fn synthesize_stream_with_parameters(
        &self,
        request: &SynthesisRequest,
        parameters: &parameters::VoiceParameters,
        sink: &mut dyn SynthesisStreamSink,
        application: &mut dyn FnMut(&parameters::NativeApplication),
    ) -> Result<SynthesisStreamCompletion, TtsError> {
        HelperTtsEngine::synthesize_stream_with_parameters(
            self,
            request,
            parameters,
            sink,
            application,
        )
    }

    fn explain_voice_parameters(
        &self,
        source: parameters::ExplanationSource,
    ) -> Result<parameters::ExplanationResult, crate::engine_parameters::CatalogueError> {
        crate::voice_explanation::validate_helper_source(&source)
            .map_err(crate::engine_parameters::CatalogueError::Invalid)?;
        let applied = matches!(&source, parameters::ExplanationSource::Applied { .. });
        match self.explain_parameters(source) {
            Ok(result) => Ok(result),
            Err(HelperEngineError::Remote {
                code: HelperErrorCode::InvalidParameter,
                message,
                ..
            }) => Err(crate::engine_parameters::CatalogueError::Invalid(message)),
            Err(error) => {
                warn!(%error, "Native parameter explanation unavailable");
                Ok(parameters::ExplanationResult::Unavailable {
                    reason: if applied {
                        parameters::ExplanationUnavailable::PlanExpired
                    } else {
                        parameters::ExplanationUnavailable::NativeUnavailable
                    },
                    message: "The current helper could not return a parameter explanation".into(),
                })
            }
        }
    }

    fn engine_parameters(
        &self,
        query: crate::engine_parameters::CatalogueQuery,
    ) -> Result<crate::engine_parameters::CatalogueResult, crate::engine_parameters::CatalogueError>
    {
        use crate::engine_parameters::{
            unavailable, validate_query, CatalogueError, CatalogueUnavailable,
        };
        validate_query(&query)?;
        let guarded = query.cursor.is_some() || query.expected_catalogue_revision.is_some();
        let expected = query.expected_catalogue_revision.clone();
        let mut submitted = query;
        // A conditional first-page check is evaluated against the actual ready
        // identity, without turning a stale client guard into a bad-helper fault.
        if submitted.cursor.is_none() {
            submitted.expected_catalogue_revision = None;
        }
        match self.query_parameters(submitted) {
            Ok(parameters::CatalogueResult::Ready { ref identity, .. })
                if expected
                    .as_ref()
                    .is_some_and(|r| r != &identity.catalogue_revision) =>
            {
                Err(CatalogueError::Stale(
                    "Catalogue revision changed; start a fresh query".into(),
                ))
            }
            Ok(result) => Ok(result),
            Err(HelperEngineError::Remote {
                code: HelperErrorCode::InvalidParameter,
                message,
                ..
            }) => Err(if guarded {
                CatalogueError::Stale(message)
            } else {
                CatalogueError::Invalid(message)
            }),
            Err(error) => {
                warn!(%error, "Engine parameter catalogue unavailable");
                Ok(unavailable(
                    CatalogueUnavailable::EngineUnavailable,
                    "The current helper could not return a parameter catalogue",
                ))
            }
        }
    }

    fn descriptor(&self) -> EngineDescriptor {
        self.descriptor
            .read()
            .unwrap()
            .as_ref()
            .expect("a constructed helper engine has a descriptor")
            .clone()
    }

    fn prepare_recovery_probe(&self) -> Result<(), TtsError> {
        info!(
            engine_id = self.config.engine_id,
            "Preparing TTS helper recovery probe"
        );
        let _lifecycle = self.lifecycle.lock().unwrap();
        self.install_fresh_connection().map_err(|error| {
            warn!(
                engine_id = self.config.engine_id,
                %error,
                "TTS helper recovery preparation failed"
            );
            Self::map_error(error)
        })
    }

    fn synthesize(&self, request: &SynthesisRequest) -> Result<SynthesisResult, TtsError> {
        self.synthesize_inner(request, None, &mut |_| {})
    }

    fn synthesize_stream(
        &self,
        request: &SynthesisRequest,
        sink: &mut dyn SynthesisStreamSink,
    ) -> Result<SynthesisStreamCompletion, TtsError> {
        self.synthesize_stream_inner(request, sink, None, &mut |_| {})
    }

    fn stop(&self) {
        let deadline = Instant::now() + HELPER_CANCEL_GRACE;
        self.stop_epoch.fetch_add(1, Ordering::AcqRel);
        let (target_request_id, connection, cancellation) = {
            let mut cancellations = self.cancellations_by_target.lock().unwrap();
            let target_request_id = self.active_request_id.load(Ordering::Acquire);
            if target_request_id == 0 || cancellations.contains_key(&target_request_id) {
                return;
            }
            let Ok(connection) = self.current_connection() else {
                return;
            };
            let cancellation = Arc::new(TargetCancellation::new(self.allocate_request_id()));
            cancellations.insert(target_request_id, Arc::clone(&cancellation));
            (target_request_id, connection, cancellation)
        };

        // Arm before waiting for dispatch: the synthesis writer may hold it
        // while a helper no longer consumes stdin. The captured connection and
        // target state keep this watchdog from retiring a replacement request.
        let watchdog_connection = Arc::clone(&connection);
        let watchdog_cancellation = Arc::clone(&cancellation);
        let engine_id = self.config.engine_id.clone();
        let watchdog = thread::Builder::new()
            .name(format!("omnivox-{engine_id}-cancel-watchdog"))
            .spawn(move || {
                thread::sleep(deadline.saturating_duration_since(Instant::now()));
                if watchdog_cancellation.begin_retirement() {
                    warn!(
                        engine_id,
                        target_request_id,
                        grace_ms = HELPER_CANCEL_GRACE.as_millis(),
                        "TTS helper did not finish cancellation; terminating it"
                    );
                    if let Err(error) = watchdog_connection.terminate() {
                        warn!(engine_id, %error, "Cancellation watchdog could not confirm helper cleanup");
                    }
                }
            });
        if let Err(error) = watchdog {
            warn!(
                engine_id = self.config.engine_id,
                target_request_id,
                %error,
                "Could not start TTS helper cancellation watchdog; terminating it"
            );
            if cancellation.begin_retirement() {
                if let Err(error) = connection.terminate() {
                    warn!(engine_id = self.config.engine_id, %error,
                          "Could not confirm cancelled helper cleanup");
                }
            }
            return;
        }

        let Ok(_dispatch) = cleanup_lock(&self.dispatch, deadline) else {
            // No cancel was sent, so no acknowledgement will arrive. Retain the
            // target for the watchdog until synthesis is terminal, then remove it.
            let mut cancellations = self.cancellations_by_target.lock().unwrap();
            cancellation.mark_response_consumed();
            if cancellation.target_is_terminal() {
                cancellations.remove(&target_request_id);
            }
            return;
        };
        if self.active_request_id.load(Ordering::Acquire) != target_request_id
            || cancellation.target_is_terminal()
        {
            self.cancellations_by_target
                .lock()
                .unwrap()
                .remove(&target_request_id);
            return;
        }
        let request = HelperRequest::with_version(
            self.protocol_version.load(Ordering::Acquire) as u16,
            cancellation.cancel_request_id,
            HelperRequestBody::Cancel { target_request_id },
        );
        // A target terminal reply may disarm its watchdog while this write is
        // still blocked. Bound the write independently through the same grace.
        if let Err(error) =
            with_connection_deadline(&connection, deadline, "helper cancellation write", |_| {
                connection.send(&request)
            })
        {
            self.cancellations_by_target
                .lock()
                .unwrap()
                .remove(&target_request_id);
            cancellation.mark_target_terminal();
            warn!("Could not cancel helper synthesis {target_request_id}: {error}");
            self.invalidate_connection(&connection);
        }
    }

    fn is_speaking(&self) -> bool {
        self.active_request_id.load(Ordering::Acquire) != 0
    }

    fn available_voices(&self) -> Vec<VoiceInfo> {
        self.descriptor()
            .voices
            .into_iter()
            .map(|voice| VoiceInfo {
                identifier: voice.id.voice_id,
                name: voice.display_name,
                language: voice.language.unwrap_or_default(),
                quality: voice.quality,
            })
            .collect()
    }

    fn voice_info(&self, identifier: &str) -> Option<VoiceInfo> {
        self.available_voices()
            .into_iter()
            .find(|voice| voice.identifier == identifier)
    }
}

impl Drop for HelperTtsEngine {
    fn drop(&mut self) {
        // An initialization worker retains this engine until its I/O and
        // lifecycle work end. If it releases the last Arc, Drop runs there:
        // never join its own handle. Its engine resources remain owned through
        // the existing final cleanup below.
        if let Ok(connection) = self.connection.get_mut() {
            if let Some(connection) = connection.take() {
                if let Err(error) = connection.terminate() {
                    warn!(engine_id = self.config.engine_id, %error,
                          "Could not confirm helper cleanup during engine drop");
                }
            }
        }
        if let Ok(retiring) = self.retiring_connection.get_mut() {
            if let Some(connection) = retiring.take() {
                if let Err(error) = connection.terminate() {
                    warn!(engine_id = self.config.engine_id, %error,
                          "Retired helper cleanup remains unconfirmed during engine drop");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    include!("helper_engine/cancellation_tests.rs");
    include!("helper_engine/native_tests.rs");
    include!("helper_engine/initialization_tests.rs");
    use std::collections::VecDeque;
    use std::fs;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::sync::Condvar;
    use std::time::Instant;

    use super::*;
    use crate::contracts::{
        AcssCapabilities, AnchorSupport, Availability, EngineCapabilities, EngineHealth,
        MarkerCapabilities, NormalizedAcss, PhysicalVoiceId, VoiceDescriptor,
    };
    use crate::helper_protocol::{
        HelperMarkerKind, HelperPcmChunk, HelperResponseBody, HelperSampleFormat,
        HELPER_PROTOCOL_V1, HELPER_PROTOCOL_VERSION,
    };
    use crate::{AnchorAffinity, RequestedAnchor, TtsSettings, VoiceQuality};

    #[derive(Debug, Clone, Copy)]
    enum MockSynthesisMode {
        Complete,
        StreamComplete,
        StreamNativeComplete,
        StreamWaitForCancel,
        CompleteBeforeCancelResponse,
        WaitForCancel,
        DelayAfterCancelAccepted,
        IgnoreCancel,
        VoiceMissing,
        RetryableSynthesisFailure,
    }

    struct MockConnection {
        descriptor: EngineDescriptor,
        protocol_version: u16,
        mode: Mutex<MockSynthesisMode>,
        sent: Mutex<Vec<HelperRequest>>,
        responses: Mutex<VecDeque<HelperResponse>>,
        response_ready: Condvar,
        cancel_accepted_received: AtomicBool,
        terminated: AtomicBool,
        termination_count: AtomicUsize,
        cleanup_fails: AtomicBool,
    }

    impl MockConnection {
        fn new(descriptor: EngineDescriptor, mode: MockSynthesisMode) -> Self {
            Self {
                descriptor,
                protocol_version: HELPER_PROTOCOL_VERSION,
                mode: Mutex::new(mode),
                sent: Mutex::new(Vec::new()),
                responses: Mutex::new(VecDeque::new()),
                response_ready: Condvar::new(),
                cancel_accepted_received: AtomicBool::new(false),
                terminated: AtomicBool::new(false),
                termination_count: AtomicUsize::new(0),
                cleanup_fails: AtomicBool::new(false),
            }
        }

        fn legacy(descriptor: EngineDescriptor, mode: MockSynthesisMode) -> Self {
            let mut connection = Self::new(descriptor, mode);
            connection.protocol_version = HELPER_PROTOCOL_V1;
            connection
        }

        fn push(&self, response: HelperResponse) {
            self.responses.lock().unwrap().push_back(response);
            self.response_ready.notify_all();
        }

        fn set_mode(&self, mode: MockSynthesisMode) {
            *self.mode.lock().unwrap() = mode;
        }

        fn response(&self, request_id: u64, body: HelperResponseBody) -> HelperResponse {
            HelperResponse::for_request_version(self.protocol_version, request_id, body)
        }
    }

    impl HelperConnection for MockConnection {
        fn send(&self, request: &HelperRequest) -> Result<(), HelperEngineError> {
            session::validate_common_request(request)?;
            self.sent.lock().unwrap().push(request.clone());
            let mode = *self.mode.lock().unwrap();
            if request.protocol_version != self.protocol_version {
                if matches!(request.body, HelperRequestBody::Hello { .. }) {
                    self.push(self.response(
                        request.request_id,
                        HelperResponseBody::Error {
                            code: HelperErrorCode::UnsupportedVersion,
                            message: format!(
                                "mock helper supports protocol v{}",
                                self.protocol_version
                            ),
                            retryable: false,
                        },
                    ));
                    return Ok(());
                }
                return Err(HelperEngineError::UnexpectedResponse(
                    "mock request uses a different protocol version",
                ));
            }
            match &request.body {
                HelperRequestBody::Hello { .. } => self.push(self.response(
                    request.request_id,
                    HelperResponseBody::Hello {
                        selected_protocol_version: self.protocol_version,
                        helper_name: "mock x86 helper".to_owned(),
                        helper_version: "0.1.0".to_owned(),
                    },
                )),
                HelperRequestBody::Describe => {
                    let mut descriptor = self.descriptor.clone();
                    if self.protocol_version == HELPER_PROTOCOL_V1 {
                        descriptor.capabilities.markers.requested_anchors = AnchorSupport::None;
                    }
                    self.push(self.response(
                        request.request_id,
                        HelperResponseBody::Descriptor { descriptor },
                    ));
                }
                HelperRequestBody::Synthesize {
                    settings, anchors, ..
                } => match mode {
                    MockSynthesisMode::Complete => {
                        self.push(
                            self.response(
                                request.request_id,
                                HelperResponseBody::SynthesisStarted {
                                    format: HelperAudioFormat {
                                        sample_rate: 22_050,
                                        channels: 1,
                                        sample_format: HelperSampleFormat::PcmS16Le,
                                    },
                                    actual_voice_id: settings
                                        .voice_id
                                        .clone()
                                        .unwrap_or_else(|| "reed".to_owned()),
                                },
                            ),
                        );
                        let bytes = [-32_768_i16, 0, 16_384, 32_767]
                            .into_iter()
                            .flat_map(i16::to_le_bytes)
                            .collect::<Vec<_>>();
                        self.push(self.response(
                            request.request_id,
                            HelperResponseBody::AudioChunk {
                                chunk: HelperPcmChunk::from_bytes(0, &bytes).unwrap(),
                            },
                        ));
                        let mut markers = vec![HelperMarker {
                            kind: HelperMarkerKind::Word,
                            frame_offset: 1,
                            text_start: Some(0),
                            text_length: Some(5),
                            value: None,
                            resolution: None,
                        }];
                        if let Some(anchors) = anchors {
                            markers.extend(anchors.iter().map(|anchor| HelperMarker {
                                kind: HelperMarkerKind::RequestedAnchor,
                                frame_offset: u64::from(anchor.text_offset).min(4),
                                text_start: Some(anchor.text_offset),
                                text_length: Some(0),
                                value: Some(anchor.id.clone()),
                                resolution: None,
                            }));
                        }
                        self.push(
                            self.response(
                                request.request_id,
                                HelperResponseBody::Markers { markers },
                            ),
                        );
                        self.push(self.response(
                            request.request_id,
                            HelperResponseBody::SynthesisCompleted { frame_count: 4 },
                        ));
                    }
                    MockSynthesisMode::StreamComplete => {
                        self.push(
                            self.response(
                                request.request_id,
                                HelperResponseBody::SynthesisStarted {
                                    format: HelperAudioFormat {
                                        sample_rate: crate::STANDARD_SAMPLE_RATE,
                                        channels: STANDARD_CHANNELS,
                                        sample_format: HelperSampleFormat::PcmS16Le,
                                    },
                                    actual_voice_id: settings
                                        .voice_id
                                        .clone()
                                        .unwrap_or_else(|| "reed".to_owned()),
                                },
                            ),
                        );
                        self.push(self.response(
                            request.request_id,
                            HelperResponseBody::Markers {
                                markers: vec![HelperMarker {
                                    kind: HelperMarkerKind::Word,
                                    frame_offset: 2,
                                    text_start: Some(0),
                                    text_length: Some(5),
                                    value: None,
                                    resolution: None,
                                }],
                            },
                        ));
                        for (sequence, samples) in [
                            [-32_768_i16, -32_768, 0, 0],
                            [16_384_i16, 16_384, 32_767, 32_767],
                        ]
                        .into_iter()
                        .enumerate()
                        {
                            let bytes = samples
                                .into_iter()
                                .flat_map(i16::to_le_bytes)
                                .collect::<Vec<_>>();
                            self.push(
                                self.response(
                                    request.request_id,
                                    HelperResponseBody::AudioChunk {
                                        chunk: HelperPcmChunk::from_bytes(sequence as u32, &bytes)
                                            .unwrap(),
                                    },
                                ),
                            );
                        }
                        self.push(self.response(
                            request.request_id,
                            HelperResponseBody::SynthesisCompleted { frame_count: 4 },
                        ));
                    }
                    MockSynthesisMode::StreamNativeComplete => {
                        self.push(
                            self.response(
                                request.request_id,
                                HelperResponseBody::SynthesisStarted {
                                    format: HelperAudioFormat {
                                        sample_rate: 11_025,
                                        channels: 1,
                                        sample_format: HelperSampleFormat::PcmS16Le,
                                    },
                                    actual_voice_id: settings
                                        .voice_id
                                        .clone()
                                        .unwrap_or_else(|| "reed".to_owned()),
                                },
                            ),
                        );
                        for sequence in 0..2 {
                            let bytes = (0..512)
                                .map(|sample| ((sample + sequence * 512) as i16).wrapping_mul(31))
                                .flat_map(i16::to_le_bytes)
                                .collect::<Vec<_>>();
                            self.push(self.response(
                                request.request_id,
                                HelperResponseBody::AudioChunk {
                                    chunk: HelperPcmChunk::from_bytes(sequence, &bytes).unwrap(),
                                },
                            ));
                            if sequence == 0 {
                                self.push(self.response(
                                    request.request_id,
                                    HelperResponseBody::Markers {
                                        markers: vec![HelperMarker {
                                            kind: HelperMarkerKind::Word,
                                            frame_offset: 512,
                                            text_start: Some(0),
                                            text_length: Some(5),
                                            value: None,
                                            resolution: None,
                                        }],
                                    },
                                ));
                            }
                        }
                        self.push(self.response(
                            request.request_id,
                            HelperResponseBody::SynthesisCompleted { frame_count: 1_024 },
                        ));
                    }
                    MockSynthesisMode::StreamWaitForCancel => {
                        self.push(
                            self.response(
                                request.request_id,
                                HelperResponseBody::SynthesisStarted {
                                    format: HelperAudioFormat {
                                        sample_rate: crate::STANDARD_SAMPLE_RATE,
                                        channels: STANDARD_CHANNELS,
                                        sample_format: HelperSampleFormat::PcmS16Le,
                                    },
                                    actual_voice_id: settings
                                        .voice_id
                                        .clone()
                                        .unwrap_or_else(|| "reed".to_owned()),
                                },
                            ),
                        );
                        let bytes = vec![0_u8; 512 * usize::from(STANDARD_CHANNELS) * 2];
                        self.push(self.response(
                            request.request_id,
                            HelperResponseBody::AudioChunk {
                                chunk: HelperPcmChunk::from_bytes(0, &bytes).unwrap(),
                            },
                        ));
                    }
                    MockSynthesisMode::CompleteBeforeCancelResponse
                    | MockSynthesisMode::WaitForCancel
                    | MockSynthesisMode::IgnoreCancel
                    | MockSynthesisMode::DelayAfterCancelAccepted => {
                        self.push(HelperResponse::for_request_version(
                            self.protocol_version,
                            request.request_id,
                            HelperResponseBody::SynthesisStarted {
                                format: HelperAudioFormat {
                                    sample_rate: 22_050,
                                    channels: 1,
                                    sample_format: HelperSampleFormat::PcmS16Le,
                                },
                                actual_voice_id: "reed".to_owned(),
                            },
                        ))
                    }
                    MockSynthesisMode::VoiceMissing => self.push(self.response(
                        request.request_id,
                        HelperResponseBody::Error {
                            code: HelperErrorCode::VoiceNotFound,
                            message: "requested voice is missing".to_owned(),
                            retryable: false,
                        },
                    )),
                    MockSynthesisMode::RetryableSynthesisFailure => self.push(self.response(
                        request.request_id,
                        HelperResponseBody::Error {
                            code: HelperErrorCode::SynthesisFailed,
                            message: "native synchronization failed".to_owned(),
                            retryable: true,
                        },
                    )),
                },
                HelperRequestBody::Cancel { target_request_id } => {
                    if matches!(mode, MockSynthesisMode::IgnoreCancel) {
                        return Ok(());
                    }
                    if matches!(mode, MockSynthesisMode::CompleteBeforeCancelResponse) {
                        let bytes = [-32_768_i16, 0, 16_384, 32_767]
                            .into_iter()
                            .flat_map(i16::to_le_bytes)
                            .collect::<Vec<_>>();
                        self.push(self.response(
                            *target_request_id,
                            HelperResponseBody::AudioChunk {
                                chunk: HelperPcmChunk::from_bytes(0, &bytes).unwrap(),
                            },
                        ));
                        self.push(self.response(
                            *target_request_id,
                            HelperResponseBody::SynthesisCompleted { frame_count: 4 },
                        ));
                        self.push(self.response(
                            request.request_id,
                            HelperResponseBody::Error {
                                code: HelperErrorCode::InvalidRequest,
                                message: "target synthesis is not active".to_owned(),
                                retryable: false,
                            },
                        ));
                        return Ok(());
                    }
                    self.push(self.response(
                        request.request_id,
                        HelperResponseBody::CancelAccepted {
                            target_request_id: *target_request_id,
                        },
                    ));
                    if !matches!(mode, MockSynthesisMode::DelayAfterCancelAccepted) {
                        self.push(
                            self.response(
                                *target_request_id,
                                HelperResponseBody::SynthesisCancelled,
                            ),
                        );
                    }
                }
                HelperRequestBody::Ping => {
                    self.push(self.response(request.request_id, HelperResponseBody::Pong));
                }
                HelperRequestBody::Shutdown => {
                    self.push(self.response(request.request_id, HelperResponseBody::ShuttingDown));
                }
            }
            Ok(())
        }

        fn receive(&self, timeout: Duration) -> Result<HelperResponse, HelperEngineError> {
            let deadline = Instant::now() + timeout;
            let mut responses = self.responses.lock().unwrap();
            loop {
                if self.terminated.load(Ordering::Acquire) {
                    return Err(HelperEngineError::Exited);
                }
                if let Some(response) = responses.pop_front() {
                    if matches!(&response.body, HelperResponseBody::CancelAccepted { .. }) {
                        self.cancel_accepted_received.store(true, Ordering::Release);
                    }
                    return Ok(response);
                }
                let now = Instant::now();
                if now >= deadline {
                    return Err(HelperEngineError::Timeout("mock response"));
                }
                // Windows may report a timed-out wait just before the Instant
                // deadline. Recheck the clock, as the real connection does,
                // rather than ending the exchange early with a mock timeout.
                responses = self
                    .response_ready
                    .wait_timeout(responses, deadline.saturating_duration_since(now))
                    .unwrap()
                    .0;
            }
        }

        fn terminate(&self) -> Result<(), HelperEngineError> {
            if self.cleanup_fails.load(Ordering::Acquire) {
                return Err(HelperEngineError::Timeout("mock cleanup"));
            }
            if self.terminated.swap(true, Ordering::AcqRel) {
                return Ok(());
            }
            self.termination_count.fetch_add(1, Ordering::AcqRel);
            self.response_ready.notify_all();
            Ok(())
        }
    }

    struct MockConnector {
        connections: Mutex<VecDeque<Arc<MockConnection>>>,
    }

    impl MockConnector {
        fn new(connections: Vec<Arc<MockConnection>>) -> Self {
            Self {
                connections: Mutex::new(connections.into()),
            }
        }
    }

    impl HelperConnector for MockConnector {
        fn connect(&self) -> Result<Arc<dyn HelperConnection>, HelperEngineError> {
            self.connections
                .lock()
                .unwrap()
                .pop_front()
                .map(|connection| connection as Arc<dyn HelperConnection>)
                .ok_or_else(|| HelperEngineError::Transport("no mock helper available".to_owned()))
        }
    }

    fn helper_descriptor(engine_id: &str, version: &str) -> EngineDescriptor {
        EngineDescriptor {
            id: engine_id.to_owned(),
            display_name: "Mock Eloquence".to_owned(),
            version: Some(version.to_owned()),
            availability: Availability::Available,
            health: EngineHealth::Healthy,
            capabilities: EngineCapabilities {
                acss: AcssCapabilities {
                    rate: true,
                    average_pitch: true,
                    pitch_range: true,
                    stress: true,
                    richness: true,
                    volume: true,
                },
                audio_output: AudioOutputMode::BufferedPcm,
                cancellation: CancellationSupport::SynthesisAndPlayback,
                concurrency: ConcurrencyModel::Serialized,
                markers: MarkerCapabilities {
                    word: true,
                    native_index: true,
                    requested_anchors: AnchorSupport::Exact,
                    ..MarkerCapabilities::default()
                },
                language_switching: false,
                text_repertoire: crate::contracts::TextRepertoire::Unicode,
                post_synthesis_dimensions: Vec::new(),
                native_extensions: Vec::new(),
            },
            voices: vec![VoiceDescriptor {
                id: PhysicalVoiceId::new(engine_id, "reed"),
                display_name: "Reed".to_owned(),
                language: Some("en-US".to_owned()),
                gender: None,
                quality: VoiceQuality::Compact,
                availability: Availability::Available,
            }],
            espeak_variants: Vec::new(),
            default_voice_id: Some("reed".to_owned()),
        }
    }

    fn mock_config(engine_id: &str) -> HelperEngineConfig {
        let mut config = HelperEngineConfig::new(engine_id, "unused-mock-helper");
        config.startup_timeout = Duration::from_secs(1);
        config.request_timeout = Duration::from_secs(1);
        config.synthesis_idle_timeout = Duration::from_secs(1);
        config
    }

    fn helper_settings() -> TtsSettings {
        TtsSettings {
            voice: "reed".to_owned(),
            ..TtsSettings::default()
        }
    }

    fn synthesis_request(text: &str) -> SynthesisRequest {
        SynthesisRequest::new(text, helper_settings())
    }

    fn descriptor_cache_path() -> PathBuf {
        static SEQUENCE: AtomicUsize = AtomicUsize::new(0);
        std::env::temp_dir().join(format!(
            "omnivox-helper-descriptor-cache-{}-{}.json",
            std::process::id(),
            SEQUENCE.fetch_add(1, Ordering::AcqRel)
        ))
    }

    fn mock_engine(
        connections: Vec<Arc<MockConnection>>,
    ) -> Result<HelperTtsEngine, HelperEngineError> {
        HelperTtsEngine::with_connector(
            mock_config("eloquence"),
            Arc::new(MockConnector::new(connections)),
        )
    }

    #[derive(Default)]
    struct RecordingStreamSink {
        starts: Vec<SynthesisStreamStart>,
        audio: Vec<AudioBuffer>,
        markers: Vec<SynthesisMarker>,
        anchors: Vec<ResolvedAnchor>,
    }

    impl SynthesisStreamSink for RecordingStreamSink {
        fn start(&mut self, start: SynthesisStreamStart) -> Result<(), TtsError> {
            self.starts.push(start);
            Ok(())
        }

        fn audio(&mut self, audio: AudioBuffer) -> Result<(), TtsError> {
            self.audio.push(audio);
            Ok(())
        }

        fn markers(
            &mut self,
            markers: Vec<SynthesisMarker>,
            anchors: Vec<ResolvedAnchor>,
        ) -> Result<(), TtsError> {
            self.markers.extend(markers);
            self.anchors.extend(anchors);
            Ok(())
        }
    }

    struct BlockingFailureStreamSink {
        audio_started: mpsc::SyncSender<()>,
        release_audio: mpsc::Receiver<()>,
    }

    impl SynthesisStreamSink for BlockingFailureStreamSink {
        fn start(&mut self, _start: SynthesisStreamStart) -> Result<(), TtsError> {
            Ok(())
        }

        fn audio(&mut self, _audio: AudioBuffer) -> Result<(), TtsError> {
            self.audio_started.send(()).unwrap();
            self.release_audio.recv().unwrap();
            Err(TtsError::SynthesisFailed(
                "stream consumer stopped".to_owned(),
            ))
        }

        fn markers(
            &mut self,
            _markers: Vec<SynthesisMarker>,
            _anchors: Vec<ResolvedAnchor>,
        ) -> Result<(), TtsError> {
            Ok(())
        }
    }

    struct ImmediateFailureStreamSink;

    impl SynthesisStreamSink for ImmediateFailureStreamSink {
        fn start(&mut self, _start: SynthesisStreamStart) -> Result<(), TtsError> {
            Ok(())
        }

        fn audio(&mut self, _audio: AudioBuffer) -> Result<(), TtsError> {
            Err(TtsError::SynthesisFailed("playback failed".to_owned()))
        }

        fn markers(
            &mut self,
            _markers: Vec<SynthesisMarker>,
            _anchors: Vec<ResolvedAnchor>,
        ) -> Result<(), TtsError> {
            Ok(())
        }
    }

    fn response(request_id: u64, body: HelperResponseBody) -> HelperResponse {
        HelperResponse::for_request(request_id, body)
    }

    fn at_version(mut response: HelperResponse, protocol_version: u16) -> HelperResponse {
        response.protocol_version = protocol_version;
        response
    }

    fn started(request_id: u64, channels: u16) -> HelperResponse {
        response(
            request_id,
            HelperResponseBody::SynthesisStarted {
                format: HelperAudioFormat {
                    sample_rate: 22_050,
                    channels,
                    sample_format: HelperSampleFormat::PcmS16Le,
                },
                actual_voice_id: "reed".to_owned(),
            },
        )
    }

    fn audio(request_id: u64, sequence: u32, samples: &[i16]) -> HelperResponse {
        let bytes: Vec<u8> = samples
            .iter()
            .flat_map(|sample| sample.to_le_bytes())
            .collect();
        response(
            request_id,
            HelperResponseBody::AudioChunk {
                chunk: HelperPcmChunk::from_bytes(sequence, &bytes).unwrap(),
            },
        )
    }

    #[test]
    fn assembles_valid_pcm_and_markers_after_terminal_frame_count() {
        let mut collector = HelperSynthesisCollector::new(HELPER_PROTOCOL_VERSION, 11, None);
        assert!(collector.accept(started(11, 1)).unwrap().is_none());
        assert!(collector
            .accept(audio(11, 0, &[-32_768, 0]))
            .unwrap()
            .is_none());
        assert!(collector
            .accept(audio(11, 1, &[16_384, 32_767]))
            .unwrap()
            .is_none());
        assert!(collector
            .accept(response(
                11,
                HelperResponseBody::Markers {
                    markers: vec![HelperMarker {
                        kind: HelperMarkerKind::Word,
                        frame_offset: 4,
                        text_start: Some(0),
                        text_length: Some(5),
                        value: None,
                        resolution: None,
                    }],
                },
            ))
            .unwrap()
            .is_none());

        let result = collector
            .accept(response(
                11,
                HelperResponseBody::SynthesisCompleted { frame_count: 4 },
            ))
            .unwrap()
            .unwrap();
        let HelperSynthesisResult::Completed(completed) = result else {
            panic!("expected completed synthesis");
        };
        assert_eq!(completed.sample_rate, 22_050);
        assert_eq!(completed.channels, 1);
        assert_eq!(completed.samples.len(), 4);
        assert_eq!(completed.actual_voice_id, "reed");
        assert_eq!(completed.markers.len(), 1);
        assert_eq!(completed.samples[0], -32_768);
        assert_eq!(completed.samples[2], 16_384);
    }

    #[test]
    fn rejects_wrong_request_and_out_of_order_chunks() {
        let mut collector = HelperSynthesisCollector::new(HELPER_PROTOCOL_VERSION, 11, None);
        let error = collector.accept(started(12, 1)).unwrap_err();
        assert!(matches!(
            error,
            HelperEngineError::RequestMismatch {
                expected: 11,
                received: Some(12)
            }
        ));

        collector.accept(started(11, 1)).unwrap();
        let error = collector.accept(audio(11, 1, &[0])).unwrap_err();
        assert!(matches!(
            error,
            HelperEngineError::AudioSequenceMismatch {
                expected: 0,
                received: 1
            }
        ));
    }

    #[test]
    fn rejects_audio_after_the_marker_stream_begins() {
        let mut collector = HelperSynthesisCollector::new(HELPER_PROTOCOL_V4, 12, None);
        collector
            .accept(at_version(started(12, 1), HELPER_PROTOCOL_V4))
            .unwrap();
        collector
            .accept(at_version(
                response(
                    12,
                    HelperResponseBody::Markers {
                        markers: vec![HelperMarker {
                            kind: HelperMarkerKind::Word,
                            frame_offset: 0,
                            text_start: Some(0),
                            text_length: Some(1),
                            value: None,
                            resolution: None,
                        }],
                    },
                ),
                HELPER_PROTOCOL_V4,
            ))
            .unwrap();

        assert!(matches!(
            collector.accept(at_version(audio(12, 0, &[1]), HELPER_PROTOCOL_V4)),
            Err(HelperEngineError::UnexpectedResponse(
                "audio_chunk after marker stream"
            ))
        ));
    }

    #[test]
    fn protocol_v5_accepts_markers_before_their_audio() {
        let mut collector = HelperSynthesisCollector::new_progressive(HELPER_PROTOCOL_V5, 14, None);
        collector.accept(started(14, 1)).unwrap();
        collector
            .accept(response(
                14,
                HelperResponseBody::Markers {
                    markers: vec![HelperMarker {
                        kind: HelperMarkerKind::Word,
                        frame_offset: 1,
                        text_start: Some(0),
                        text_length: Some(1),
                        value: None,
                        resolution: None,
                    }],
                },
            ))
            .unwrap();
        collector.accept(audio(14, 0, &[1, 2])).unwrap();
        collector
            .accept(response(
                14,
                HelperResponseBody::Markers {
                    markers: vec![HelperMarker {
                        kind: HelperMarkerKind::Sentence,
                        frame_offset: 2,
                        text_start: Some(0),
                        text_length: Some(1),
                        value: None,
                        resolution: None,
                    }],
                },
            ))
            .unwrap();
        assert!(collector
            .accept(response(
                14,
                HelperResponseBody::SynthesisCompleted { frame_count: 2 },
            ))
            .unwrap()
            .is_some());
    }

    #[test]
    fn protocol_v5_rejects_markers_behind_published_audio() {
        let mut collector = HelperSynthesisCollector::new_progressive(HELPER_PROTOCOL_V5, 15, None);
        collector.accept(started(15, 1)).unwrap();
        collector.accept(audio(15, 0, &[1, 2])).unwrap();

        assert!(matches!(
            collector.accept(response(
                15,
                HelperResponseBody::Markers {
                    markers: vec![HelperMarker {
                        kind: HelperMarkerKind::Word,
                        frame_offset: 1,
                        text_start: Some(0),
                        text_length: Some(1),
                        value: None,
                        resolution: None,
                    }],
                },
            )),
            Err(HelperEngineError::MarkerBehindAudio {
                offset: 1,
                received: 2
            })
        ));
    }

    #[test]
    fn streams_canonical_helper_windows_and_markers_to_the_consumer() {
        let mut descriptor = helper_descriptor("eloquence", "0.1.0");
        descriptor.capabilities.audio_output = AudioOutputMode::StreamingPcm;
        let connection = Arc::new(MockConnection::new(
            descriptor,
            MockSynthesisMode::StreamComplete,
        ));
        let engine = mock_engine(vec![connection]).unwrap();
        let mut sink = RecordingStreamSink::default();

        let completed = engine
            .synthesize_stream(&synthesis_request("hello"), &mut sink)
            .unwrap();

        assert_eq!(completed.frame_count, 4);
        assert_eq!(sink.starts.len(), 1);
        assert_eq!(sink.starts[0].engine_id, "eloquence");
        assert_eq!(sink.audio.len(), 2);
        assert_eq!(sink.audio[0].frame_count(), 2);
        assert_eq!(sink.audio[1].frame_count(), 2);
        assert_eq!(sink.markers.len(), 1);
        assert_eq!(sink.markers[0].frame_offset, 2);
        assert!(sink.anchors.is_empty());
    }

    #[test]
    fn canonicalizes_native_progressive_windows_and_marker_frames() {
        let mut descriptor = helper_descriptor("eloquence", "0.1.0");
        descriptor.capabilities.audio_output = AudioOutputMode::StreamingPcm;
        let connection = Arc::new(MockConnection::new(
            descriptor,
            MockSynthesisMode::StreamNativeComplete,
        ));
        let engine = mock_engine(vec![connection]).unwrap();
        let mut sink = RecordingStreamSink::default();

        let completed = engine
            .synthesize_stream(&synthesis_request("hello"), &mut sink)
            .unwrap();

        assert_eq!(completed.frame_count, 4_096);
        assert_eq!(
            sink.audio
                .iter()
                .map(AudioBuffer::frame_count)
                .sum::<usize>(),
            4_096
        );
        assert!(sink.audio.len() >= 3);
        assert_eq!(sink.markers.len(), 1);
        assert_eq!(sink.markers[0].frame_offset, 2_048);
    }

    #[test]
    fn cancelled_progressive_consumer_keeps_the_helper_for_next_synthesis() {
        let mut descriptor = helper_descriptor("eloquence", "0.1.0");
        descriptor.capabilities.audio_output = AudioOutputMode::StreamingPcm;
        let connection = Arc::new(MockConnection::new(
            descriptor,
            MockSynthesisMode::StreamWaitForCancel,
        ));
        let engine = Arc::new(mock_engine(vec![Arc::clone(&connection)]).unwrap());
        let (audio_started_tx, audio_started_rx) = mpsc::sync_channel(0);
        let (release_audio_tx, release_audio_rx) = mpsc::sync_channel(0);
        let worker_engine = Arc::clone(&engine);
        let synthesis = std::thread::spawn(move || {
            let mut sink = BlockingFailureStreamSink {
                audio_started: audio_started_tx,
                release_audio: release_audio_rx,
            };
            worker_engine.synthesize_stream(&synthesis_request("stale utterance"), &mut sink)
        });

        audio_started_rx
            .recv_timeout(Duration::from_secs(1))
            .unwrap();
        engine.stop();
        release_audio_tx.send(()).unwrap();

        let error = synthesis.join().unwrap().unwrap_err();
        assert!(matches!(
            error,
            TtsError::SynthesisFailed(message) if message.contains("cancelled")
        ));
        assert!(!connection.terminated.load(Ordering::Acquire));

        connection.set_mode(MockSynthesisMode::StreamComplete);
        let mut sink = RecordingStreamSink::default();
        assert!(engine
            .synthesize_stream(&synthesis_request("next utterance"), &mut sink)
            .is_ok());
        std::thread::sleep(HELPER_CANCEL_GRACE + Duration::from_millis(25));
        assert!(!connection.terminated.load(Ordering::Acquire));
        assert_eq!(connection.termination_count.load(Ordering::Acquire), 0);
    }

    #[test]
    fn unexpected_progressive_consumer_failure_still_retires_the_helper() {
        let mut descriptor = helper_descriptor("eloquence", "0.1.0");
        descriptor.capabilities.audio_output = AudioOutputMode::StreamingPcm;
        let connection = Arc::new(MockConnection::new(
            descriptor,
            MockSynthesisMode::StreamComplete,
        ));
        let engine = mock_engine(vec![Arc::clone(&connection)]).unwrap();

        let error = engine
            .synthesize_stream(
                &synthesis_request("broken playback"),
                &mut ImmediateFailureStreamSink,
            )
            .unwrap_err();

        assert!(matches!(
            error,
            TtsError::SynthesisFailed(message) if message.contains("playback failed")
        ));
        assert!(connection.terminated.load(Ordering::Acquire));
        assert_eq!(connection.termination_count.load(Ordering::Acquire), 1);
    }

    #[test]
    fn rejects_a_helper_that_synthesizes_with_the_wrong_voice() {
        let mut collector =
            HelperSynthesisCollector::new(HELPER_PROTOCOL_VERSION, 13, Some("paul".to_owned()));
        let error = collector.accept(started(13, 1)).unwrap_err();
        assert!(matches!(
            error,
            HelperEngineError::ActualVoiceMismatch {
                expected,
                received
            } if expected == "paul" && received == "reed"
        ));
    }

    #[test]
    fn rejects_channel_misalignment_and_false_frame_counts() {
        let mut collector = HelperSynthesisCollector::new(HELPER_PROTOCOL_VERSION, 7, None);
        collector.accept(started(7, 2)).unwrap();
        let error = collector.accept(audio(7, 0, &[1])).unwrap_err();
        assert!(matches!(error, HelperEngineError::AudioFrameAlignment));

        let mut collector = HelperSynthesisCollector::new(HELPER_PROTOCOL_VERSION, 8, None);
        collector.accept(started(8, 1)).unwrap();
        collector.accept(audio(8, 0, &[1, 2])).unwrap();
        let error = collector
            .accept(response(
                8,
                HelperResponseBody::SynthesisCompleted { frame_count: 3 },
            ))
            .unwrap_err();
        assert!(matches!(
            error,
            HelperEngineError::FrameCountMismatch {
                reported: 3,
                received: 2
            }
        ));
    }

    #[test]
    fn cancellation_and_remote_errors_are_terminal() {
        let mut cancelled = HelperSynthesisCollector::new(HELPER_PROTOCOL_VERSION, 4, None);
        assert!(matches!(
            cancelled
                .accept(response(4, HelperResponseBody::SynthesisCancelled))
                .unwrap(),
            Some(HelperSynthesisResult::Cancelled)
        ));
        assert!(matches!(
            cancelled.accept(started(4, 1)),
            Err(HelperEngineError::UnexpectedResponse(
                "response after terminal result"
            ))
        ));

        let mut failed = HelperSynthesisCollector::new(HELPER_PROTOCOL_VERSION, 5, None);
        let error = failed
            .accept(response(
                5,
                HelperResponseBody::Error {
                    code: HelperErrorCode::VoiceNotFound,
                    message: "Paul is unavailable".to_owned(),
                    retryable: false,
                },
            ))
            .unwrap_err();
        assert!(matches!(
            error,
            HelperEngineError::Remote {
                code: HelperErrorCode::VoiceNotFound,
                ..
            }
        ));
    }

    #[test]
    fn rejects_unowned_and_wrong_version_responses_before_assembly() {
        let mut collector = HelperSynthesisCollector::new(HELPER_PROTOCOL_VERSION, 9, None);
        let error = collector
            .accept(HelperResponse {
                protocol_version: HELPER_PROTOCOL_VERSION + 1,
                request_id: Some(9),
                body: HelperResponseBody::SynthesisCancelled,
            })
            .unwrap_err();
        assert!(matches!(error, HelperEngineError::Protocol(_)));
    }

    #[test]
    fn helper_engine_negotiates_inventory_and_returns_validated_pcm() {
        let connection = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.0"),
            MockSynthesisMode::Complete,
        ));
        let engine = mock_engine(vec![Arc::clone(&connection)]).unwrap();

        assert_eq!(engine.descriptor().id, "eloquence");
        assert_eq!(engine.available_voices()[0].identifier, "reed");
        let result = engine
            .synthesize(
                &SynthesisRequest::new(
                    "hello",
                    TtsSettings {
                        voice: "reed".to_owned(),
                        rate: 1.32,
                        pitch: 1.1,
                        volume: 0.8,
                    },
                )
                .with_normalized_acss(NormalizedAcss {
                    pitch_range: Some(0.2),
                    stress: Some(0.6),
                    richness: Some(0.8),
                    ..NormalizedAcss::default()
                })
                .with_route("logical-reed", PhysicalVoiceId::new("eloquence", "reed")),
            )
            .unwrap();
        assert_eq!(result.audio.sample_rate(), crate::STANDARD_SAMPLE_RATE);
        assert_eq!(result.audio.channels(), crate::STANDARD_CHANNELS);
        assert_eq!(result.audio.samples.len() % 2, 0);
        assert!(!result.audio.samples.is_empty());
        assert_eq!(
            result.actual_voice,
            Some(PhysicalVoiceId::new("eloquence", "reed"))
        );
        assert_eq!(result.markers.len(), 1);
        assert_eq!(result.markers[0].kind, SynthesisMarkerKind::Word);
        assert!(!engine.is_speaking());

        let sent = connection.sent.lock().unwrap();
        assert!(matches!(sent[0].body, HelperRequestBody::Hello { .. }));
        assert_eq!(sent[2].body, HelperRequestBody::Describe);
        let HelperRequestBody::Synthesize { settings, .. } = &sent[3].body else {
            panic!("expected synthesis request");
        };
        assert_eq!(settings.voice_id.as_deref(), Some("reed"));
        assert_eq!(settings.rate, 1.32);
        assert_eq!(settings.pitch_range, Some(0.2));
        assert_eq!(settings.stress, Some(0.6));
        assert_eq!(settings.richness, Some(0.8));
    }

    #[test]
    fn current_helper_protocol_returns_exact_requested_anchors() {
        let connection = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.0"),
            MockSynthesisMode::Complete,
        ));
        let engine = mock_engine(vec![Arc::clone(&connection)]).unwrap();
        let mut request = synthesis_request("hello")
            .with_anchors(vec![RequestedAnchor::new(
                "capital-1",
                3,
                AnchorAffinity::Before,
            )])
            .unwrap();
        request.settings.rate = 1.32;

        let result = engine.synthesize(&request).unwrap();

        assert_eq!(
            result.anchors,
            vec![ResolvedAnchor {
                id: "capital-1".to_owned(),
                frame_offset: Some(6),
                resolution: AnchorResolution::Exact,
            }]
        );
        let sent = connection.sent.lock().unwrap();
        let HelperRequestBody::Synthesize { anchors, .. } = &sent[3].body else {
            panic!("expected synthesis request");
        };
        assert_eq!(anchors.as_deref(), Some(request.anchors.as_slice()));
    }

    #[test]
    fn helper_markers_preserve_progressive_anchor_resolution() {
        let (_, anchors) = split_helper_markers(vec![
            HelperMarker {
                kind: HelperMarkerKind::RequestedAnchor,
                frame_offset: 7,
                text_start: None,
                text_length: None,
                value: Some("word".to_owned()),
                resolution: Some(AnchorResolution::WordBoundary),
            },
            HelperMarker {
                kind: HelperMarkerKind::RequestedAnchor,
                frame_offset: 0,
                text_start: None,
                text_length: None,
                value: Some("missing".to_owned()),
                resolution: Some(AnchorResolution::Omitted),
            },
        ]);

        assert_eq!(
            anchors,
            [
                ResolvedAnchor {
                    id: "word".to_owned(),
                    frame_offset: Some(7),
                    resolution: AnchorResolution::WordBoundary,
                },
                ResolvedAnchor {
                    id: "missing".to_owned(),
                    frame_offset: None,
                    resolution: AnchorResolution::Omitted,
                },
            ]
        );
    }

    #[test]
    fn helper_host_retries_negotiation_with_protocol_v1() {
        let connection = Arc::new(MockConnection::legacy(
            helper_descriptor("eloquence", "legacy"),
            MockSynthesisMode::Complete,
        ));
        let engine = mock_engine(vec![Arc::clone(&connection)]).unwrap();
        let mut request = synthesis_request("hello")
            .with_anchors(vec![RequestedAnchor::new(
                "legacy-anchor",
                2,
                AnchorAffinity::After,
            )])
            .unwrap();
        request.settings.rate = 1.32;

        let result = engine.synthesize(&request).unwrap();

        assert_eq!(
            result.anchors,
            vec![ResolvedAnchor {
                id: "legacy-anchor".to_owned(),
                frame_offset: None,
                resolution: AnchorResolution::Omitted,
            }]
        );
        assert_eq!(
            engine.descriptor().capabilities.markers.requested_anchors,
            AnchorSupport::None
        );
        let sent = connection.sent.lock().unwrap();
        assert_eq!(sent[0].protocol_version, 6);
        assert_eq!(sent[1].protocol_version, HELPER_PROTOCOL_VERSION);
        assert_eq!(sent[2].protocol_version, HELPER_PROTOCOL_V4);
        assert_eq!(sent[3].protocol_version, HELPER_PROTOCOL_V3);
        assert_eq!(sent[4].protocol_version, HELPER_PROTOCOL_V2);
        assert_eq!(sent[5].protocol_version, HELPER_PROTOCOL_V1);
        assert_eq!(sent[6].body, HelperRequestBody::Describe);
        let HelperRequestBody::Synthesize {
            anchors, settings, ..
        } = &sent[7].body
        else {
            panic!("expected synthesis request");
        };
        assert!(anchors.is_none());
        assert_eq!(settings.rate, 1.0);
        assert!(settings.pitch_range.is_none());
        assert!(settings.stress.is_none());
        assert!(settings.richness.is_none());
    }

    #[test]
    fn helper_engine_maps_physical_voice_failures() {
        let connection = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.0"),
            MockSynthesisMode::VoiceMissing,
        ));
        let engine = mock_engine(vec![Arc::clone(&connection)]).unwrap();

        let error = engine.synthesize(&synthesis_request("hello")).unwrap_err();
        assert!(matches!(
            error,
            TtsError::VoiceNotFound(message) if message == "requested voice is missing"
        ));
        assert!(!connection.terminated.load(Ordering::Acquire));
    }

    #[test]
    fn retryable_native_failure_retires_the_helper_before_next_synthesis() {
        let failed = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.0"),
            MockSynthesisMode::RetryableSynthesisFailure,
        ));
        let recovered = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.1"),
            MockSynthesisMode::Complete,
        ));
        let engine = mock_engine(vec![Arc::clone(&failed), Arc::clone(&recovered)]).unwrap();

        let error = engine
            .synthesize(&synthesis_request("failing utterance"))
            .unwrap_err();
        assert!(matches!(
            error,
            TtsError::SynthesisFailed(message) if message.contains("native synchronization failed")
        ));
        assert!(failed.terminated.load(Ordering::Acquire));

        assert!(engine
            .synthesize(&synthesis_request("next utterance"))
            .is_ok());
        assert!(!recovered.terminated.load(Ordering::Acquire));
    }

    #[test]
    fn unconfirmed_cleanup_blocks_replacement_until_retry_succeeds() {
        let failed = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.0"),
            MockSynthesisMode::RetryableSynthesisFailure,
        ));
        let recovered = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.1"),
            MockSynthesisMode::Complete,
        ));
        let engine = mock_engine(vec![Arc::clone(&failed), Arc::clone(&recovered)]).unwrap();
        failed.cleanup_fails.store(true, Ordering::Release);
        assert!(engine.synthesize(&synthesis_request("fail")).is_err());
        assert!(engine.current_connection().is_err());
        for _ in 0..2 {
            assert!(matches!(
                engine.prewarm_connection(),
                Err(HelperEngineError::Timeout("mock cleanup"))
            ));
            assert!(engine.synthesize(&synthesis_request("retry")).is_err());
            assert!(recovered.sent.lock().unwrap().is_empty());
        }
        failed.cleanup_fails.store(false, Ordering::Release);
        assert!(engine.synthesize(&synthesis_request("recovered")).is_ok());
        assert!(failed.terminated.load(Ordering::Acquire));
        assert_eq!(engine.descriptor().version.as_deref(), Some("1.1"));
    }

    #[test]
    fn failed_negotiation_retains_cleanup_ownership_before_retry() {
        let failed = Arc::new(MockConnection::new(
            helper_descriptor("wrong-engine", "1.0"),
            MockSynthesisMode::Complete,
        ));
        failed.cleanup_fails.store(true, Ordering::Release);
        let descriptor = helper_descriptor("eloquence", "1.0");
        let recovered = Arc::new(MockConnection::new(
            descriptor.clone(),
            MockSynthesisMode::Complete,
        ));
        let connector = Arc::new(MockConnector::new(vec![
            Arc::clone(&failed),
            Arc::clone(&recovered),
        ]));
        let engine = HelperTtsEngine::with_deferred_connector(
            HelperEngineConfig::new("eloquence", "unused"),
            connector,
            descriptor,
        )
        .unwrap();
        for _ in 0..2 {
            assert!(matches!(
                engine.prewarm_connection(),
                Err(HelperEngineError::Timeout("mock cleanup"))
            ));
            assert!(engine.current_connection().is_err());
            assert!(recovered.sent.lock().unwrap().is_empty());
        }
        failed.cleanup_fails.store(false, Ordering::Release);
        assert!(engine.prewarm_connection().unwrap());
        assert!(failed.terminated.load(Ordering::Acquire));
    }

    #[cfg(unix)]
    #[test]
    fn process_connector_reuses_the_owned_environment_after_retirement() {
        let mut config = HelperEngineConfig::new("environment-fixture", "/bin/sh");
        config.environment = LaunchEnvironment::from_variables([(
            "OMNIVOX_ENVIRONMENT_FIXTURE".into(),
            "captured".into(),
        )]);
        config.arguments = vec!["-c".into(), r#"printf '{"protocol_version":1,"request_id":1,"type":"hello","selected_protocol_version":1,"helper_name":"%s","helper_version":"fixture"}\n' "$OMNIVOX_ENVIRONMENT_FIXTURE""#.into()];
        let connector = ProcessHelperConnector::new(&config);
        config.environment = LaunchEnvironment::from_variables([(
            "OMNIVOX_ENVIRONMENT_FIXTURE".into(),
            "changed".into(),
        )]);
        for _ in 0..2 {
            let connection = connector.connect().unwrap();
            let response = connection.receive(Duration::from_secs(2)).unwrap();
            assert!(
                matches!(response.body, HelperResponseBody::Hello { helper_name, .. } if helper_name == "captured")
            );
            connection.terminate().unwrap();
        }
        let connection = ProcessHelperConnector::new(&config).connect().unwrap();
        let response = connection.receive(Duration::from_secs(2)).unwrap();
        assert!(
            matches!(response.body, HelperResponseBody::Hello { helper_name, .. } if helper_name == "changed")
        );
        connection.terminate().unwrap();
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn process_cleanup_kills_before_waiting_for_a_blocked_writer() {
        use std::io::Write;
        #[cfg(unix)]
        let (program, arguments) = ("/bin/sh", vec!["-c".into(), "exec sleep 10".into()]);
        #[cfg(windows)]
        let (program, arguments) = (
            "powershell.exe",
            vec![
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-Command".into(),
                "Start-Sleep -Seconds 10".into(),
            ],
        );
        let connection = Arc::new(
            ProcessHelperConnection::spawn(
                "cleanup-test",
                Path::new(program),
                &arguments,
                &LaunchEnvironment::capture(),
            )
            .unwrap(),
        );
        let writer_connection = Arc::clone(&connection);
        let (locked, ready) = mpsc::channel();
        let writer = thread::spawn(move || {
            let mut writer = writer_connection.writer.lock().unwrap();
            locked.send(()).unwrap();
            writer.as_mut().unwrap().write_all(&vec![0; 1024 * 1024])
        });
        ready.recv_timeout(Duration::from_secs(2)).unwrap();
        connection
            .terminate_before(Instant::now() + Duration::from_secs(2))
            .unwrap();
        assert!(writer.join().unwrap().is_err());
        assert!(connection
            .child
            .lock()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_some());
        assert!(connection.reader_handle.lock().unwrap().is_none());
        connection.terminate().unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn process_cleanup_retains_unfinished_reader_for_bounded_retry() {
        // The finite descendant holds stdout after the immediate child exits.
        let connection = ProcessHelperConnection::spawn(
            "cleanup-test",
            Path::new("/bin/sh"),
            &["-c".into(), "sleep 0.5 & exit 0".into()],
            &LaunchEnvironment::capture(),
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while connection
            .child
            .lock()
            .unwrap()
            .try_wait()
            .unwrap()
            .is_none()
        {
            assert!(Instant::now() < deadline);
            thread::sleep(HELPER_CLEANUP_POLL);
        }
        assert!(matches!(
            connection.terminate_before(Instant::now() + Duration::from_millis(30)),
            Err(HelperEngineError::Timeout("helper reader completion"))
        ));
        assert!(connection.reader_handle.lock().unwrap().is_some());
        connection.terminate().unwrap();
        assert!(connection.reader_handle.lock().unwrap().is_none());
    }

    #[test]
    fn cancel_acceptance_does_not_release_the_target_owner() {
        let connection = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.0"),
            MockSynthesisMode::Complete,
        ));
        let engine = mock_engine(vec![connection]).unwrap();
        engine
            .cancellations_by_target
            .lock()
            .unwrap()
            .insert(444, Arc::new(TargetCancellation::new(445)));

        assert!(engine
            .consume_cancel_response(&response(
                445,
                HelperResponseBody::CancelAccepted {
                    target_request_id: 444,
                },
            ))
            .unwrap());
        assert!(engine
            .cancellations_by_target
            .lock()
            .unwrap()
            .contains_key(&444));
    }

    #[test]
    fn target_cancellation_has_one_terminal_or_retirement_winner() {
        let completed = TargetCancellation::new(1);
        completed.mark_target_terminal();
        assert!(!completed.begin_retirement());
        assert_eq!(
            completed.state.load(Ordering::Acquire),
            CANCELLATION_TERMINAL
        );

        let expired = TargetCancellation::new(2);
        assert!(expired.begin_retirement());
        assert!(!expired.begin_retirement());
        expired.mark_target_terminal();
        assert_eq!(expired.state.load(Ordering::Acquire), CANCELLATION_RETIRING);
    }

    #[test]
    fn stop_cancels_an_active_helper_request_without_waiting_for_synthesis() {
        let connection = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.0"),
            MockSynthesisMode::WaitForCancel,
        ));
        let engine = Arc::new(mock_engine(vec![Arc::clone(&connection)]).unwrap());
        let worker_engine = Arc::clone(&engine);
        let synthesis = std::thread::spawn(move || {
            worker_engine.synthesize(&synthesis_request("long utterance"))
        });

        let deadline = Instant::now() + Duration::from_secs(1);
        while !engine.is_speaking() && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(engine.is_speaking());
        engine.stop();

        let error = synthesis.join().unwrap().unwrap_err();
        assert!(matches!(
            error,
            TtsError::SynthesisFailed(message) if message.contains("cancelled")
        ));
        assert!(!engine.is_speaking());
        assert_eq!(
            connection
                .sent
                .lock()
                .unwrap()
                .iter()
                .filter(|request| matches!(request.body, HelperRequestBody::Cancel { .. }))
                .count(),
            1
        );
        assert!(engine.cancellations_by_target.lock().unwrap().is_empty());
    }

    #[test]
    fn completed_target_retains_late_cancel_response_ownership() {
        let connection = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.0"),
            MockSynthesisMode::CompleteBeforeCancelResponse,
        ));
        let engine = Arc::new(mock_engine(vec![Arc::clone(&connection)]).unwrap());
        let worker_engine = Arc::clone(&engine);
        let synthesis = std::thread::spawn(move || {
            worker_engine.synthesize(&synthesis_request("finishing utterance"))
        });

        let deadline = Instant::now() + Duration::from_secs(1);
        while !engine.is_speaking() && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(engine.is_speaking());
        engine.stop();

        assert!(synthesis.join().unwrap().is_ok());
        assert_eq!(engine.cancellations_by_target.lock().unwrap().len(), 1);

        connection.set_mode(MockSynthesisMode::Complete);
        assert!(engine
            .synthesize(&synthesis_request("next utterance"))
            .is_ok());
        assert!(engine.cancellations_by_target.lock().unwrap().is_empty());
        std::thread::sleep(HELPER_CANCEL_GRACE + Duration::from_millis(25));
        assert!(!connection.terminated.load(Ordering::Acquire));
        assert_eq!(connection.termination_count.load(Ordering::Acquire), 0);
    }

    #[test]
    fn repeated_stop_after_cancel_acceptance_keeps_one_target_owner() {
        let connection = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.0"),
            MockSynthesisMode::DelayAfterCancelAccepted,
        ));
        let engine = Arc::new(mock_engine(vec![Arc::clone(&connection)]).unwrap());
        let worker_engine = Arc::clone(&engine);
        let synthesis = std::thread::spawn(move || {
            worker_engine.synthesize(&synthesis_request("long utterance"))
        });

        let deadline = Instant::now() + Duration::from_secs(1);
        while !engine.is_speaking() && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(engine.is_speaking());
        let target_request_id = engine.active_request_id.load(Ordering::Acquire);
        engine.stop();

        let deadline = Instant::now() + Duration::from_secs(1);
        while !connection.cancel_accepted_received.load(Ordering::Acquire)
            && Instant::now() < deadline
        {
            std::thread::yield_now();
        }
        assert!(connection.cancel_accepted_received.load(Ordering::Acquire));
        engine.stop();
        engine.stop();
        assert_eq!(
            connection
                .sent
                .lock()
                .unwrap()
                .iter()
                .filter(|request| matches!(request.body, HelperRequestBody::Cancel { .. }))
                .count(),
            1
        );
        assert_eq!(engine.cancellations_by_target.lock().unwrap().len(), 1);

        connection
            .push(connection.response(target_request_id, HelperResponseBody::SynthesisCancelled));
        let error = synthesis.join().unwrap().unwrap_err();
        assert!(matches!(
            error,
            TtsError::SynthesisFailed(message) if message.contains("cancelled")
        ));
        assert!(engine.cancellations_by_target.lock().unwrap().is_empty());

        connection.set_mode(MockSynthesisMode::Complete);
        assert!(engine
            .synthesize(&synthesis_request("next utterance"))
            .is_ok());
        std::thread::sleep(HELPER_CANCEL_GRACE + Duration::from_millis(25));
        assert!(!connection.terminated.load(Ordering::Acquire));
        assert_eq!(connection.termination_count.load(Ordering::Acquire), 0);
    }

    #[test]
    fn stop_restarts_a_helper_that_ignores_cancellation_before_next_synthesis() {
        let connection = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.0"),
            MockSynthesisMode::IgnoreCancel,
        ));
        let recovered = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.1"),
            MockSynthesisMode::Complete,
        ));
        let engine =
            Arc::new(mock_engine(vec![Arc::clone(&connection), Arc::clone(&recovered)]).unwrap());
        let worker_engine = Arc::clone(&engine);
        let synthesis = std::thread::spawn(move || {
            worker_engine.synthesize(&synthesis_request("hung utterance"))
        });

        let deadline = Instant::now() + Duration::from_secs(1);
        while !engine.is_speaking() && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert!(engine.is_speaking());
        let started_at = Instant::now();
        engine.stop();
        engine.stop();
        engine.stop();
        assert_eq!(
            connection
                .sent
                .lock()
                .unwrap()
                .iter()
                .filter(|request| matches!(request.body, HelperRequestBody::Cancel { .. }))
                .count(),
            1
        );

        let error = synthesis.join().unwrap().unwrap_err();
        assert!(matches!(
            error,
            TtsError::SynthesisFailed(message) if message.contains("exited")
        ));
        assert!(started_at.elapsed() < Duration::from_secs(1));
        assert!(connection.terminated.load(Ordering::Acquire));
        assert_eq!(connection.termination_count.load(Ordering::Acquire), 1);
        assert!(!engine.is_speaking());
        assert!(engine
            .synthesize(&synthesis_request("next utterance"))
            .is_ok());
        assert!(!recovered.terminated.load(Ordering::Acquire));
    }

    #[test]
    fn descriptor_cache_loads_and_canonicalizes_a_valid_inventory() {
        let path = descriptor_cache_path();
        let encoded = serde_json::json!({
            "schema_version": 1,
            "engine_id": "eloquence",
            "source_identity": "0".repeat(64),
            "descriptor": helper_descriptor("eloquence", "1.0"),
        });
        fs::write(&path, serde_json::to_vec(&encoded).unwrap()).unwrap();

        let loaded = load_helper_descriptor_cache(&path, "eloquence").unwrap();
        let _ = fs::remove_file(&path);

        assert_eq!(loaded.version.as_deref(), Some("1.0"));
        assert_eq!(
            loaded.capabilities.post_synthesis_dimensions,
            crate::contracts::buffered_post_synthesis_dimensions()
        );
    }

    #[test]
    fn deferred_helper_uses_cached_descriptor_and_connects_on_first_synthesis() {
        let descriptor = helper_descriptor("eloquence", "1.0");
        let connection = Arc::new(MockConnection::new(
            descriptor.clone(),
            MockSynthesisMode::Complete,
        ));
        let engine = HelperTtsEngine::with_deferred_connector(
            mock_config("eloquence"),
            Arc::new(MockConnector::new(vec![Arc::clone(&connection)])),
            descriptor,
        )
        .unwrap();

        assert_eq!(engine.descriptor().version.as_deref(), Some("1.0"));
        assert!(connection.sent.lock().unwrap().is_empty());

        engine.synthesize(&synthesis_request("deferred")).unwrap();

        let sent = connection.sent.lock().unwrap();
        assert!(matches!(sent[0].body, HelperRequestBody::Hello { .. }));
        assert!(matches!(sent[2].body, HelperRequestBody::Describe));
        assert!(matches!(sent[3].body, HelperRequestBody::Synthesize { .. }));
    }

    #[test]
    fn deferred_helper_can_prewarm_without_synthesizing() {
        let descriptor = helper_descriptor("eloquence", "1.0");
        let connection = Arc::new(MockConnection::new(
            descriptor.clone(),
            MockSynthesisMode::Complete,
        ));
        let engine = HelperTtsEngine::with_deferred_connector(
            mock_config("eloquence"),
            Arc::new(MockConnector::new(vec![Arc::clone(&connection)])),
            descriptor,
        )
        .unwrap();

        assert!(engine.prewarm_connection().unwrap());
        assert!(!engine.prewarm_connection().unwrap());
        {
            let sent = connection.sent.lock().unwrap();
            assert_eq!(sent.len(), 3);
            assert!(matches!(sent[0].body, HelperRequestBody::Hello { .. }));
            assert!(matches!(sent[2].body, HelperRequestBody::Describe));
        }

        engine.synthesize(&synthesis_request("warmed")).unwrap();
        assert!(matches!(
            connection.sent.lock().unwrap()[3].body,
            HelperRequestBody::Synthesize { .. }
        ));
    }

    #[test]
    fn deferred_helper_rejects_a_live_descriptor_that_differs_from_cache() {
        let connection = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.1"),
            MockSynthesisMode::Complete,
        ));
        let engine = HelperTtsEngine::with_deferred_connector(
            mock_config("eloquence"),
            Arc::new(MockConnector::new(vec![Arc::clone(&connection)])),
            helper_descriptor("eloquence", "1.0"),
        )
        .unwrap();

        let error = engine
            .synthesize(&synthesis_request("mismatch"))
            .unwrap_err();

        assert!(matches!(
            error,
            TtsError::SynthesisFailed(message)
                if message.contains("differs from its cached voice inventory")
        ));
        assert!(connection.terminated.load(Ordering::Acquire));
        assert_eq!(engine.descriptor().version.as_deref(), Some("1.0"));
    }

    #[test]
    fn recovery_probe_replaces_and_renegotiates_the_helper() {
        let failed = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.0"),
            MockSynthesisMode::VoiceMissing,
        ));
        let recovered = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.1"),
            MockSynthesisMode::Complete,
        ));
        let engine = mock_engine(vec![Arc::clone(&failed), recovered]).unwrap();

        engine.prepare_recovery_probe().unwrap();

        assert!(failed.terminated.load(Ordering::Acquire));
        assert_eq!(engine.descriptor().version.as_deref(), Some("1.1"));
        assert!(engine.synthesize(&synthesis_request("recovered")).is_ok());
    }

    #[test]
    fn synthesis_timeout_invalidates_the_child_until_recovery_restarts_it() {
        let hung = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.0"),
            MockSynthesisMode::WaitForCancel,
        ));
        let recovered = Arc::new(MockConnection::new(
            helper_descriptor("eloquence", "1.1"),
            MockSynthesisMode::Complete,
        ));
        let mut config = mock_config("eloquence");
        config.synthesis_idle_timeout = Duration::from_millis(10);
        let engine = HelperTtsEngine::with_connector(
            config,
            Arc::new(MockConnector::new(vec![Arc::clone(&hung), recovered])),
        )
        .unwrap();

        let error = engine.synthesize(&synthesis_request("hung")).unwrap_err();
        assert!(matches!(
            error,
            TtsError::SynthesisFailed(message) if message.contains("timed out")
        ));
        assert!(hung.terminated.load(Ordering::Acquire));

        engine.prepare_recovery_probe().unwrap();
        assert!(engine.synthesize(&synthesis_request("recovered")).is_ok());
    }

    #[test]
    fn negotiation_rejects_a_helper_for_the_wrong_engine() {
        let connection = Arc::new(MockConnection::new(
            helper_descriptor("dectalk", "1.0"),
            MockSynthesisMode::Complete,
        ));
        let result = mock_engine(vec![Arc::clone(&connection)]);
        let Err(error) = result else {
            panic!("wrong helper engine ID was accepted");
        };
        assert!(matches!(
            error,
            HelperEngineError::EngineIdMismatch {
                expected,
                received
            } if expected == "eloquence" && received == "dectalk"
        ));
        assert!(connection.terminated.load(Ordering::Acquire));
    }
}
