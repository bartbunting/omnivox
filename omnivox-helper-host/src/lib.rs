//! Engine-neutral helper-protocol host for isolated Omnivox TTS adapters.

use omnivox_tts::helper_protocol::parameters as native;
use std::cell::RefCell;
use std::rc::Rc;

use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::panic::{self, AssertUnwindSafe};
use std::sync::{Arc, Mutex};
use std::thread;

use omnivox_tts::contracts::{
    AudioOutputMode, CancellationSupport, ConcurrencyModel, EngineDescriptor, NormalizedAcss,
    PhysicalVoiceId,
};
use omnivox_tts::helper_protocol::{
    read_frame, write_frame, HelperAudioFormat, HelperErrorCode, HelperMarker, HelperMarkerKind,
    HelperPcmChunk, HelperProtocolError, HelperRequest, HelperRequestBody, HelperResponse,
    HelperResponseBody, HelperSampleFormat, HelperSynthesisSettings, HELPER_PROTOCOL_V5,
    HELPER_PROTOCOL_VERSION, MAX_HELPER_AUDIO_CHUNK_BYTES, MAX_HELPER_MARKERS,
    MAX_HELPER_SYNTHESIS_BYTES, SUPPORTED_HELPER_PROTOCOL_VERSIONS,
};
use omnivox_tts::{
    AudioBuffer, ResolvedAnchor, SynthesisCancellationToken, SynthesisMarker, SynthesisMarkerKind,
    SynthesisRequest, SynthesisResult, SynthesisStreamSink, SynthesisStreamStart, TtsEngine,
    TtsError, TtsSettings, STANDARD_CHANNELS, STANDARD_SAMPLE_RATE,
};
use thiserror::Error;

const MAX_HELPER_MESSAGE_BYTES: usize = 16 * 1024;

#[derive(Debug, Error)]
pub enum HelperServerError {
    #[error(transparent)]
    Protocol(#[from] HelperProtocolError),

    #[error("could not start helper synthesis thread: {0}")]
    Thread(#[from] io::Error),

    #[error("invalid helper engine descriptor: {0}")]
    Descriptor(String),
}

/// Serve the helper protocol over standard input and output.
pub fn run_stdio(
    engine: Arc<dyn TtsEngine>,
    helper_name: impl Into<String>,
    helper_version: impl Into<String>,
) -> Result<(), HelperServerError> {
    run_helper(
        BufReader::new(io::stdin()),
        BufWriter::new(io::stdout()),
        engine,
        helper_name,
        helper_version,
    )
}

/// Serve helper 6 for an adapter implementing native catalogues and synthesis.
pub fn run_stdio_with_parameters(
    engine: Arc<dyn TtsEngine>,
    helper_name: impl Into<String>,
    helper_version: impl Into<String>,
) -> Result<(), HelperServerError> {
    run_session(
        BufReader::new(io::stdin()),
        BufWriter::new(io::stdout()),
        engine,
        helper_name.into(),
        helper_version.into(),
        true,
    )
}

/// Serve one helper session over caller-owned streams.
pub fn run_helper<R, W>(
    reader: R,
    writer: W,
    engine: Arc<dyn TtsEngine>,
    helper_name: impl Into<String>,
    helper_version: impl Into<String>,
) -> Result<(), HelperServerError>
where
    R: BufRead,
    W: Write + Send + 'static,
{
    run_session(
        reader,
        writer,
        engine,
        helper_name.into(),
        helper_version.into(),
        false,
    )
}

fn run_session<R: BufRead, W: Write + Send + 'static>(
    mut reader: R,
    writer: W,
    engine: Arc<dyn TtsEngine>,
    helper_name: String,
    helper_version: String,
    native_enabled: bool,
) -> Result<(), HelperServerError> {
    let mut host = HelperRuntime::new(engine, writer, helper_name, helper_version)?;
    host.native_enabled = native_enabled;
    let runtime = Arc::new(host);
    loop {
        let request = match read_frame::<_, native::HostRequest>(&mut reader) {
            Ok(Some(request)) => request,
            Ok(None) => break,
            Err(error) => {
                runtime.send_error(
                    None,
                    HELPER_PROTOCOL_VERSION,
                    protocol_error_code(&error),
                    &error.to_string(),
                    false,
                )?;
                return Err(error.into());
            }
        };
        let outcome = match request {
            native::HostRequest::Common(request) => runtime.handle(request)?,
            native::HostRequest::Parameters(request) => runtime.handle_parameters(request)?,
        };
        if outcome == HandleOutcome::Shutdown {
            break;
        }
    }
    runtime.cancel_active();
    Ok(())
}

#[derive(Debug, Clone)]
struct ActiveSynthesis {
    request_id: u64,
    cancelled: SynthesisCancellationToken,
}

#[derive(Default)]
struct RuntimeState {
    protocol_version: Option<u16>,
    active: Option<ActiveSynthesis>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HandleOutcome {
    Continue,
    Shutdown,
}

struct HelperRuntime<W> {
    engine: Arc<dyn TtsEngine>,
    descriptor: EngineDescriptor,
    helper_name: String,
    helper_version: String,
    native_enabled: bool,
    writer: Arc<Mutex<W>>,
    state: Mutex<RuntimeState>,
}

impl<W> HelperRuntime<W>
where
    W: Write + Send + 'static,
{
    fn new(
        engine: Arc<dyn TtsEngine>,
        writer: W,
        helper_name: String,
        helper_version: String,
    ) -> Result<Self, HelperServerError> {
        let mut descriptor = engine.descriptor();
        if descriptor.id.is_empty() {
            return Err(HelperServerError::Descriptor(
                "engine must have a non-empty ID".to_owned(),
            ));
        }
        if descriptor.can_synthesize()
            && descriptor.capabilities.audio_output == AudioOutputMode::ExternalPlayback
        {
            return Err(HelperServerError::Descriptor(
                "engine must return PCM".to_owned(),
            ));
        }
        if descriptor.can_synthesize()
            && descriptor.default_voice_id.as_ref().is_none_or(|default| {
                !descriptor
                    .voices
                    .iter()
                    .any(|voice| voice.id.voice_id == *default)
            })
        {
            return Err(HelperServerError::Descriptor(
                "engine must advertise a valid default voice".to_owned(),
            ));
        }

        // The process boundary supplies cancellation: the host first requests
        // cancellation and then forcibly retires a helper that does not finish.
        descriptor.capabilities.cancellation = CancellationSupport::SynthesisAndPlayback;
        descriptor.capabilities.concurrency = ConcurrencyModel::Serialized;

        Ok(Self {
            engine,
            descriptor,
            helper_name,
            helper_version,
            native_enabled: false,
            writer: Arc::new(Mutex::new(writer)),
            state: Mutex::new(RuntimeState::default()),
        })
    }

    fn handle(
        self: &Arc<Self>,
        request: HelperRequest,
    ) -> Result<HandleOutcome, HelperServerError> {
        let request_id = request.request_id;
        let request_version = request.protocol_version;
        let validation = if request_version == native::PROTOCOL_VERSION && self.native_enabled {
            Ok(()) // HostRequest has validated the complete shared frame.
        } else {
            request.validate()
        };
        if let Err(error) = validation {
            self.send_protocol_error(request_id, request_version, error)?;
            return Ok(HandleOutcome::Continue);
        }

        if let HelperRequestBody::Hello {
            supported_protocol_versions,
        } = &request.body
        {
            return self.handle_hello(
                request_id,
                request_version,
                supported_protocol_versions.clone(),
            );
        }

        let protocol_version = match self.state.lock().unwrap().protocol_version {
            Some(version) if version == request_version => version,
            Some(_) => {
                self.send_error(
                    Some(request_id),
                    request_version,
                    HelperErrorCode::UnsupportedVersion,
                    "request does not use the negotiated protocol version",
                    false,
                )?;
                return Ok(HandleOutcome::Continue);
            }
            None => {
                self.send_error(
                    Some(request_id),
                    request_version,
                    HelperErrorCode::InvalidRequest,
                    "hello must negotiate the helper protocol first",
                    false,
                )?;
                return Ok(HandleOutcome::Continue);
            }
        };

        let result = match request.body {
            HelperRequestBody::Describe => {
                if !self.descriptor.can_synthesize() {
                    self.send_error(
                        Some(request_id),
                        protocol_version,
                        HelperErrorCode::NotAvailable,
                        unavailable_reason(&self.descriptor),
                        true,
                    )?;
                    return Ok(HandleOutcome::Continue);
                }
                let mut descriptor = self.descriptor.clone();
                if protocol_version < HELPER_PROTOCOL_V5
                    && descriptor.capabilities.audio_output == AudioOutputMode::StreamingPcm
                {
                    descriptor.capabilities.audio_output = AudioOutputMode::BufferedPcm;
                }
                self.send(
                    Some(request_id),
                    protocol_version,
                    HelperResponseBody::Descriptor { descriptor },
                )?;
                Ok(HandleOutcome::Continue)
            }
            HelperRequestBody::Ping => {
                self.send(Some(request_id), protocol_version, HelperResponseBody::Pong)?;
                Ok(HandleOutcome::Continue)
            }
            HelperRequestBody::Shutdown => {
                self.cancel_active();
                self.send(
                    Some(request_id),
                    protocol_version,
                    HelperResponseBody::ShuttingDown,
                )?;
                Ok(HandleOutcome::Shutdown)
            }
            HelperRequestBody::Cancel { target_request_id } => {
                self.handle_cancel(request_id, target_request_id, protocol_version)
            }
            HelperRequestBody::Synthesize {
                text,
                settings,
                anchors,
            } => self.handle_synthesis(
                request_id,
                protocol_version,
                text,
                settings,
                anchors.unwrap_or_default(),
                None,
            ),
            HelperRequestBody::Hello { .. } => unreachable!("hello was handled above"),
        };

        match result {
            Ok(outcome) => Ok(outcome),
            Err(fault) => {
                self.send_error(
                    Some(request_id),
                    protocol_version,
                    fault.code,
                    &fault.message,
                    fault.retryable,
                )?;
                Ok(HandleOutcome::Continue)
            }
        }
    }

    fn send_native(
        &self,
        request_id: u64,
        body: native::ResponseBody,
        active: Option<&ActiveSynthesis>,
    ) -> Result<(), HelperServerError> {
        let response = native::Response {
            protocol_version: native::PROTOCOL_VERSION,
            request_id,
            body,
        };
        response.validate()?;
        if let Some(mut writer) = self.response_writer(active) {
            write_frame(&mut *writer, &response)?;
        }
        Ok(())
    }

    fn send_native_started(
        &self,
        active: &ActiveSynthesis,
        actual_voice_id: String,
        format: HelperAudioFormat,
        native_application: Option<native::NativeApplication>,
    ) -> Result<(), HelperServerError> {
        self.send_native(
            active.request_id,
            native::ResponseBody::SynthesisStarted {
                format,
                actual_voice_id,
                native_application,
            },
            Some(active),
        )
    }

    fn handle_parameters(
        self: &Arc<Self>,
        request: native::Request,
    ) -> Result<HandleOutcome, HelperServerError> {
        let id = request.request_id;
        if !self.native_enabled
            || self.state.lock().unwrap().protocol_version != Some(native::PROTOCOL_VERSION)
        {
            self.send_error(
                Some(id),
                HELPER_PROTOCOL_VERSION,
                HelperErrorCode::UnsupportedVersion,
                "helper 6 must be negotiated first",
                false,
            )?;
            return Ok(HandleOutcome::Continue);
        }
        let result = match request.body {
            native::RequestBody::Synthesize {
                text,
                settings,
                anchors,
                voice_parameters,
            } => self.handle_synthesis(
                id,
                native::PROTOCOL_VERSION,
                text,
                settings,
                anchors,
                voice_parameters,
            ),
            native::RequestBody::GetEngineParametersV1(query) => {
                let engine_id = query.engine_id.clone();
                match self.engine.engine_parameters(query) {
                    Ok(result) => {
                        self.send_native(
                            id,
                            native::ResponseBody::EngineParametersV1 { engine_id, result },
                            None,
                        )?;
                        Ok(HandleOutcome::Continue)
                    }
                    Err(e) => Err(RemoteFault::new(
                        HelperErrorCode::InvalidRequest,
                        e.to_string(),
                        false,
                    )),
                }
            }
            native::RequestBody::ExplainVoiceParametersV1 { source } => {
                match self.engine.explain_voice_parameters(source) {
                    Ok(result) => {
                        self.send_native(
                            id,
                            native::ResponseBody::VoiceParametersExplainedV1 { result },
                            None,
                        )?;
                        Ok(HandleOutcome::Continue)
                    }
                    Err(e) => Err(RemoteFault::new(
                        HelperErrorCode::InvalidRequest,
                        e.to_string(),
                        false,
                    )),
                }
            }
        };
        match result {
            Ok(outcome) => Ok(outcome),
            Err(e) => {
                self.send_error(
                    Some(id),
                    native::PROTOCOL_VERSION,
                    e.code,
                    &e.message,
                    e.retryable,
                )?;
                Ok(HandleOutcome::Continue)
            }
        }
    }

    fn handle_hello(
        &self,
        request_id: u64,
        request_version: u16,
        offered: Vec<u16>,
    ) -> Result<HandleOutcome, HelperServerError> {
        let selected = offered
            .iter()
            .copied()
            .filter(|version| {
                SUPPORTED_HELPER_PROTOCOL_VERSIONS.contains(version)
                    || (self.native_enabled && *version == native::PROTOCOL_VERSION)
            })
            .max();
        let mut state = self.state.lock().unwrap();
        if state.protocol_version.is_some() {
            drop(state);
            self.send_error(
                Some(request_id),
                request_version,
                HelperErrorCode::InvalidRequest,
                "helper protocol is already negotiated",
                false,
            )?;
            return Ok(HandleOutcome::Continue);
        }
        let Some(selected) = selected else {
            drop(state);
            self.send_error(
                Some(request_id),
                request_version,
                HelperErrorCode::UnsupportedVersion,
                "no supported helper protocol version was offered",
                false,
            )?;
            return Ok(HandleOutcome::Continue);
        };
        state.protocol_version = Some(selected);
        drop(state);
        self.send(
            Some(request_id),
            selected,
            HelperResponseBody::Hello {
                selected_protocol_version: selected,
                helper_name: self.helper_name.clone(),
                helper_version: self.helper_version.clone(),
            },
        )?;
        Ok(HandleOutcome::Continue)
    }

    fn handle_cancel(
        &self,
        request_id: u64,
        target_request_id: u64,
        protocol_version: u16,
    ) -> Result<HandleOutcome, RemoteFault> {
        let state = self.state.lock().unwrap();
        let active = state
            .active
            .as_ref()
            .filter(|active| active.request_id == target_request_id)
            .ok_or_else(|| {
                RemoteFault::new(
                    HelperErrorCode::InvalidRequest,
                    format!("synthesis request {target_request_id} is not active"),
                    false,
                )
            })?;
        active.cancelled.cancel();
        self.engine.stop();
        // Retain the state lock through the acknowledgement. The synthesis
        // worker therefore cannot publish a conflicting successful terminal
        // response after cancellation has been accepted.
        self.send(
            Some(request_id),
            protocol_version,
            HelperResponseBody::CancelAccepted { target_request_id },
        )
        .map_err(RemoteFault::internal)?;
        drop(state);
        Ok(HandleOutcome::Continue)
    }

    fn handle_synthesis(
        self: &Arc<Self>,
        request_id: u64,
        protocol_version: u16,
        text: String,
        settings: HelperSynthesisSettings,
        anchors: Vec<omnivox_tts::RequestedAnchor>,
        parameters: Option<native::VoiceParameters>,
    ) -> Result<HandleOutcome, RemoteFault> {
        if !self.descriptor.can_synthesize() {
            return Err(RemoteFault::new(
                HelperErrorCode::NotAvailable,
                unavailable_reason(&self.descriptor),
                true,
            ));
        }
        let voice_id = settings
            .voice_id
            .clone()
            .or_else(|| self.descriptor.default_voice_id.clone())
            .ok_or_else(|| {
                RemoteFault::new(
                    HelperErrorCode::VoiceNotFound,
                    "helper has no default voice",
                    false,
                )
            })?;
        if !self
            .descriptor
            .voices
            .iter()
            .any(|voice| voice.id.voice_id == voice_id)
        {
            return Err(RemoteFault::new(
                HelperErrorCode::VoiceNotFound,
                format!("voice was not found: {voice_id}"),
                false,
            ));
        }

        let mut request = SynthesisRequest::new(
            text,
            TtsSettings {
                voice: voice_id.clone(),
                rate: settings.rate,
                pitch: settings.pitch,
                volume: settings.volume,
            },
        );
        request.requested_voice = Some(PhysicalVoiceId::new(
            self.descriptor.id.clone(),
            voice_id.clone(),
        ));
        request.normalized_acss = NormalizedAcss {
            rate: None,
            average_pitch: None,
            pitch_range: settings.pitch_range,
            stress: settings.stress,
            richness: settings.richness,
            volume: None,
        };
        request.anchors = anchors;

        let active = ActiveSynthesis {
            request_id,
            cancelled: SynthesisCancellationToken::new(),
        };
        request.cancellation = Some(active.cancelled.clone());
        {
            let mut state = self.state.lock().unwrap();
            if state.active.is_some() {
                return Err(RemoteFault::new(
                    HelperErrorCode::Busy,
                    "the helper engine permits one active synthesis",
                    true,
                ));
            }
            state.active = Some(active.clone());
        }

        let progressive = protocol_version >= HELPER_PROTOCOL_V5
            && self.descriptor.capabilities.audio_output == AudioOutputMode::StreamingPcm;
        if !progressive && protocol_version != native::PROTOCOL_VERSION {
            if let Err(error) = self.send_synthesis_started(
                &active,
                protocol_version,
                voice_id.clone(),
                CANONICAL_PCM,
            ) {
                self.clear_active(request_id);
                return Err(RemoteFault::internal(error));
            }
        }

        let runtime = Arc::clone(self);
        let spawn = thread::Builder::new()
            .name("omnivox-helper-native".to_owned())
            .spawn(move || {
                runtime.synthesis_worker(protocol_version, active, request, progressive, parameters)
            });
        if let Err(error) = spawn {
            self.clear_active(request_id);
            return Err(RemoteFault::internal(error));
        }
        Ok(HandleOutcome::Continue)
    }

    fn synthesis_worker(
        self: Arc<Self>,
        protocol_version: u16,
        active: ActiveSynthesis,
        request: SynthesisRequest,
        progressive: bool,
        parameters: Option<native::VoiceParameters>,
    ) {
        if progressive {
            self.progressive_synthesis_worker(protocol_version, active, request, parameters);
            return;
        }
        let synthesis = panic::catch_unwind(AssertUnwindSafe(|| {
            let (result, receipt) = if let Some(p) = &parameters {
                let (result, receipt) = self.engine.synthesize_with_parameters(&request, p)?;
                omnivox_tts::native_synthesis::validate_application(
                    &self.descriptor.id,
                    p,
                    &receipt,
                )?;
                (result, Some(receipt))
            } else {
                (self.engine.synthesize(&request)?, None)
            };
            if protocol_version == native::PROTOCOL_VERSION {
                self.send_native_started(
                    &active,
                    request.settings.voice.clone(),
                    CANONICAL_PCM,
                    receipt,
                )
                .map_err(|e| TtsError::SynthesisFailed(e.to_string()))?;
            }
            Ok(result)
        }));
        let terminal = if active.cancelled.is_cancelled() {
            HelperResponseBody::SynthesisCancelled
        } else {
            match synthesis {
                Ok(Ok(result)) => {
                    match self.emit_result(protocol_version, &active, &request, result) {
                        Ok(Some(frame_count)) => {
                            HelperResponseBody::SynthesisCompleted { frame_count }
                        }
                        Ok(None) => HelperResponseBody::SynthesisCancelled,
                        Err(error) => error_response_body(map_tts_error(error)),
                    }
                }
                Ok(Err(error)) => error_response_body(map_tts_error(error)),
                Err(_) => error_response_body(RemoteFault::new(
                    HelperErrorCode::Internal,
                    "helper synthesis panicked",
                    false,
                )),
            }
        };
        let _ = self.finish_synthesis(protocol_version, &active, terminal);
    }

    fn progressive_synthesis_worker(
        self: Arc<Self>,
        protocol_version: u16,
        active: ActiveSynthesis,
        request: SynthesisRequest,
        parameters: Option<native::VoiceParameters>,
    ) {
        let expected_voice_id = request
            .voice_id_for_engine(&self.descriptor.id)
            .expect("validated helper request targets its descriptor")
            .to_owned();
        let mut sink =
            ProgressiveWireSink::new(&self, protocol_version, &active, expected_voice_id.clone());
        let receipt = Rc::clone(&sink.native_application);
        let synthesis = panic::catch_unwind(AssertUnwindSafe(|| {
            if let Some(p) = &parameters {
                sink.native_parameters = Some(p.clone());
                let mut callback = |app: &native::NativeApplication| {
                    *receipt.borrow_mut() = Some(app.clone());
                };
                let result = self.engine.synthesize_stream_with_parameters(
                    &request,
                    p,
                    &mut sink,
                    &mut callback,
                );
                if let Some(app) = receipt.borrow().as_ref() {
                    omnivox_tts::native_synthesis::validate_application(
                        &self.descriptor.id,
                        p,
                        app,
                    )?;
                }
                result
            } else {
                self.engine.synthesize_stream(&request, &mut sink)
            }
        }));
        let terminal = if active.cancelled.is_cancelled() {
            HelperResponseBody::SynthesisCancelled
        } else {
            match synthesis {
                Ok(Ok(completion)) => match sink.complete(completion.frame_count) {
                    Ok(()) => HelperResponseBody::SynthesisCompleted {
                        frame_count: completion.frame_count,
                    },
                    Err(error) => error_response_body(map_tts_error(error)),
                },
                Ok(Err(error)) => {
                    if protocol_version != native::PROTOCOL_VERSION {
                        let _ = sink.ensure_started(expected_voice_id);
                    }
                    error_response_body(map_tts_error(error))
                }
                Err(_) => {
                    if protocol_version != native::PROTOCOL_VERSION {
                        let _ = sink.ensure_started(expected_voice_id);
                    }
                    error_response_body(RemoteFault::new(
                        HelperErrorCode::Internal,
                        "helper synthesis panicked",
                        false,
                    ))
                }
            }
        };
        let _ = self.finish_synthesis(protocol_version, &active, terminal);
    }

    fn send_synthesis_started(
        &self,
        active: &ActiveSynthesis,
        protocol_version: u16,
        actual_voice_id: String,
        format: HelperAudioFormat,
    ) -> Result<(), HelperServerError> {
        self.send_progress(
            active,
            protocol_version,
            HelperResponseBody::SynthesisStarted {
                format,
                actual_voice_id,
            },
        )
    }

    fn emit_result(
        &self,
        protocol_version: u16,
        active: &ActiveSynthesis,
        request: &SynthesisRequest,
        mut result: SynthesisResult,
    ) -> Result<Option<u64>, TtsError> {
        result.resolve_anchors(
            request,
            self.descriptor.capabilities.markers.requested_anchors,
        );
        result.validate(request)?;
        let sample_bytes = result
            .audio
            .samples
            .len()
            .checked_mul(std::mem::size_of::<i16>())
            .ok_or_else(|| TtsError::SynthesisFailed("helper PCM size overflowed".to_owned()))?;
        if sample_bytes > MAX_HELPER_SYNTHESIS_BYTES {
            return Err(TtsError::SynthesisFailed(format!(
                "PCM exceeds the {MAX_HELPER_SYNTHESIS_BYTES}-byte helper limit"
            )));
        }

        let samples_per_chunk = MAX_HELPER_AUDIO_CHUNK_BYTES / std::mem::size_of::<i16>();
        for (sequence, samples) in result.audio.samples.chunks(samples_per_chunk).enumerate() {
            if active.cancelled.is_cancelled() {
                return Ok(None);
            }
            let mut bytes = Vec::with_capacity(samples.len() * std::mem::size_of::<i16>());
            for sample in samples {
                bytes.extend_from_slice(&f32_to_i16(*sample).to_le_bytes());
            }
            let chunk = HelperPcmChunk::from_bytes(sequence as u32, &bytes)
                .map_err(|error| TtsError::SynthesisFailed(error.to_string()))?;
            self.send_progress(
                active,
                protocol_version,
                HelperResponseBody::AudioChunk { chunk },
            )
            .map_err(|error| TtsError::SynthesisFailed(error.to_string()))?;
        }

        let markers = helper_markers(&result)?;
        if !markers.is_empty() {
            self.send_progress(
                active,
                protocol_version,
                HelperResponseBody::Markers { markers },
            )
            .map_err(|error| TtsError::SynthesisFailed(error.to_string()))?;
        }
        if active.cancelled.is_cancelled() {
            return Ok(None);
        }
        Ok(Some(result.audio.frame_count() as u64))
    }

    fn clear_active(&self, request_id: u64) {
        let mut state = self.state.lock().unwrap();
        if state
            .active
            .as_ref()
            .is_some_and(|active| active.request_id == request_id)
        {
            state.active = None;
        }
    }

    fn finish_synthesis(
        &self,
        protocol_version: u16,
        active: &ActiveSynthesis,
        completed_terminal: HelperResponseBody,
    ) -> Result<(), HelperServerError> {
        let mut state = self.state.lock().unwrap();
        if !state
            .active
            .as_ref()
            .is_some_and(|current| current.request_id == active.request_id)
        {
            return Ok(());
        }
        let terminal = if active.cancelled.is_cancelled() {
            HelperResponseBody::SynthesisCancelled
        } else {
            completed_terminal
        };
        let result = self.send(Some(active.request_id), protocol_version, terminal);
        state.active = None;
        result
    }

    fn cancel_active(&self) {
        let active = self.state.lock().unwrap().active.clone();
        if let Some(active) = active {
            active.cancelled.cancel();
            self.engine.stop();
        }
    }

    fn send_protocol_error(
        &self,
        request_id: u64,
        request_version: u16,
        error: HelperProtocolError,
    ) -> Result<(), HelperServerError> {
        let code = protocol_error_code(&error);
        let version = if SUPPORTED_HELPER_PROTOCOL_VERSIONS.contains(&request_version) {
            request_version
        } else {
            HELPER_PROTOCOL_VERSION
        };
        self.send_error(Some(request_id), version, code, &error.to_string(), false)
    }

    fn send_error(
        &self,
        request_id: Option<u64>,
        protocol_version: u16,
        code: HelperErrorCode,
        message: &str,
        retryable: bool,
    ) -> Result<(), HelperServerError> {
        self.send(
            request_id,
            protocol_version,
            HelperResponseBody::Error {
                code,
                message: bounded_message(message),
                retryable,
            },
        )
    }

    fn send(
        &self,
        request_id: Option<u64>,
        protocol_version: u16,
        body: HelperResponseBody,
    ) -> Result<(), HelperServerError> {
        self.write_response(
            HelperResponse {
                protocol_version,
                request_id,
                body,
            },
            None,
        )
    }

    fn send_progress(
        &self,
        active: &ActiveSynthesis,
        protocol_version: u16,
        body: HelperResponseBody,
    ) -> Result<(), HelperServerError> {
        self.write_response(
            HelperResponse {
                protocol_version,
                request_id: Some(active.request_id),
                body,
            },
            Some(active),
        )
    }

    // A cancellation can arrive during PCM conversion or while waiting for
    // stdout. Recheck under the same lock that serializes CancelAccepted.
    // Control and terminal responses must still pass after cancellation.
    fn response_writer(
        &self,
        active: Option<&ActiveSynthesis>,
    ) -> Option<std::sync::MutexGuard<'_, W>> {
        let writer = self.writer.lock().unwrap();
        if active.is_some_and(|synthesis| synthesis.cancelled.is_cancelled()) {
            return None;
        }
        Some(writer)
    }

    fn write_response(
        &self,
        response: HelperResponse,
        active: Option<&ActiveSynthesis>,
    ) -> Result<(), HelperServerError> {
        if response.protocol_version == native::PROTOCOL_VERSION {
            native::validate_shared_response(&response)?;
        } else {
            response.validate()?;
        }
        if let Some(mut writer) = self.response_writer(active) {
            write_frame(&mut *writer, &response)?;
        }
        Ok(())
    }
}

const CANONICAL_PCM: HelperAudioFormat = HelperAudioFormat {
    sample_rate: STANDARD_SAMPLE_RATE,
    channels: STANDARD_CHANNELS,
    sample_format: HelperSampleFormat::PcmS16Le,
};

struct ProgressiveWireSink<'a, W> {
    runtime: &'a HelperRuntime<W>,
    protocol_version: u16,
    active: &'a ActiveSynthesis,
    expected_voice_id: String,
    native_application: Rc<RefCell<Option<native::NativeApplication>>>,
    native_parameters: Option<native::VoiceParameters>,
    started: bool,
    format: HelperAudioFormat,
    next_sequence: u32,
    frame_count: u64,
    pcm_bytes: usize,
    marker_count: usize,
    last_marker_offset: Option<u64>,
}

impl<'a, W> ProgressiveWireSink<'a, W>
where
    W: Write + Send + 'static,
{
    fn new(
        runtime: &'a HelperRuntime<W>,
        protocol_version: u16,
        active: &'a ActiveSynthesis,
        expected_voice_id: String,
    ) -> Self {
        Self {
            runtime,
            protocol_version,
            active,
            expected_voice_id,
            native_application: Rc::new(RefCell::new(None)),
            native_parameters: None,
            started: false,
            format: CANONICAL_PCM,
            next_sequence: 0,
            frame_count: 0,
            pcm_bytes: 0,
            marker_count: 0,
            last_marker_offset: None,
        }
    }

    fn ensure_active(&self) -> Result<(), TtsError> {
        if self.active.cancelled.is_cancelled() {
            return Err(TtsError::SynthesisFailed(
                "helper synthesis was cancelled".to_owned(),
            ));
        }
        Ok(())
    }

    fn ensure_started(&mut self, actual_voice_id: String) -> Result<(), TtsError> {
        if self.started {
            return Ok(());
        }
        if self.protocol_version == native::PROTOCOL_VERSION {
            let receipt = self.native_application.borrow().clone();
            if let Some(parameters) = &self.native_parameters {
                let app = receipt.as_ref().ok_or_else(|| {
                    TtsError::SynthesisFailed("Native receipt must precede audio".into())
                })?;
                omnivox_tts::native_synthesis::validate_application(
                    &self.runtime.descriptor.id,
                    parameters,
                    app,
                )?;
            }
            self.runtime
                .send_native_started(self.active, actual_voice_id, self.format, receipt)
                .map_err(|e| TtsError::SynthesisFailed(e.to_string()))?;
        } else {
            self.runtime
                .send_synthesis_started(
                    self.active,
                    self.protocol_version,
                    actual_voice_id,
                    self.format,
                )
                .map_err(|e| TtsError::SynthesisFailed(e.to_string()))?;
        }
        self.started = true;
        Ok(())
    }

    fn write_pcm<T: Copy>(
        &mut self,
        samples: &[T],
        channels: u16,
        encode: impl Fn(T) -> i16,
    ) -> Result<(), TtsError> {
        self.ensure_active()?;
        if !self.started {
            return Err(TtsError::SynthesisFailed(
                "progressive engine emitted audio before starting".to_owned(),
            ));
        }
        if self.format.channels != channels || !samples.len().is_multiple_of(usize::from(channels))
        {
            return Err(TtsError::SynthesisFailed(
                "PCM does not match the selected stream format".into(),
            ));
        }
        if samples.is_empty() {
            return Err(TtsError::SynthesisFailed(
                "progressive engine emitted an empty audio window".to_owned(),
            ));
        }
        let window_bytes = samples
            .len()
            .checked_mul(std::mem::size_of::<i16>())
            .ok_or_else(|| TtsError::SynthesisFailed("helper PCM size overflowed".to_owned()))?;
        self.pcm_bytes = self
            .pcm_bytes
            .checked_add(window_bytes)
            .filter(|size| *size <= MAX_HELPER_SYNTHESIS_BYTES)
            .ok_or_else(|| {
                TtsError::SynthesisFailed(format!(
                    "PCM exceeds the {MAX_HELPER_SYNTHESIS_BYTES}-byte helper limit"
                ))
            })?;

        let samples_per_chunk = MAX_HELPER_AUDIO_CHUNK_BYTES / std::mem::size_of::<i16>();
        for samples in samples.chunks(samples_per_chunk) {
            self.ensure_active()?;
            let mut bytes = Vec::with_capacity(samples.len() * std::mem::size_of::<i16>());
            for sample in samples {
                bytes.extend_from_slice(&encode(*sample).to_le_bytes());
            }
            let chunk = HelperPcmChunk::from_bytes(self.next_sequence, &bytes)
                .map_err(|error| TtsError::SynthesisFailed(error.to_string()))?;
            self.runtime
                .send_progress(
                    self.active,
                    self.protocol_version,
                    HelperResponseBody::AudioChunk { chunk },
                )
                .map_err(|error| TtsError::SynthesisFailed(error.to_string()))?;
            self.next_sequence = self.next_sequence.checked_add(1).ok_or_else(|| {
                TtsError::SynthesisFailed("helper PCM sequence overflowed".to_owned())
            })?;
        }
        self.frame_count = self
            .frame_count
            .checked_add((samples.len() / usize::from(channels)) as u64)
            .ok_or_else(|| TtsError::SynthesisFailed("helper frame count overflowed".to_owned()))?;
        Ok(())
    }

    fn complete(&mut self, reported_frame_count: u64) -> Result<(), TtsError> {
        self.ensure_started(self.expected_voice_id.clone())?;
        if reported_frame_count != self.frame_count {
            return Err(TtsError::SynthesisFailed(format!(
                "progressive engine reported {reported_frame_count} frames after emitting {}",
                self.frame_count
            )));
        }
        if self
            .last_marker_offset
            .is_some_and(|offset| offset > reported_frame_count)
        {
            return Err(TtsError::SynthesisFailed(format!(
                "progressive engine marker exceeds the {reported_frame_count}-frame result"
            )));
        }
        Ok(())
    }
}

impl<W> SynthesisStreamSink for ProgressiveWireSink<'_, W>
where
    W: Write + Send + 'static,
{
    fn start(&mut self, start: SynthesisStreamStart) -> Result<(), TtsError> {
        self.ensure_active()?;
        if self.started {
            return Err(TtsError::SynthesisFailed(
                "progressive engine started one synthesis twice".to_owned(),
            ));
        }
        if start.engine_id != self.runtime.descriptor.id {
            return Err(TtsError::SynthesisFailed(format!(
                "progressive engine reported {}, expected {}",
                start.engine_id, self.runtime.descriptor.id
            )));
        }
        let actual_voice = start.actual_voice.ok_or_else(|| {
            TtsError::SynthesisFailed(
                "progressive engine did not identify its actual voice".to_owned(),
            )
        })?;
        if actual_voice.engine_id != self.runtime.descriptor.id
            || actual_voice.voice_id != self.expected_voice_id
        {
            return Err(TtsError::SynthesisFailed(format!(
                "progressive engine synthesized with {}:{}, expected {}:{}",
                actual_voice.engine_id,
                actual_voice.voice_id,
                self.runtime.descriptor.id,
                self.expected_voice_id
            )));
        }
        self.ensure_started(actual_voice.voice_id)
    }

    fn select_mono_i16(&mut self, sample_rate: u32) -> Result<bool, TtsError> {
        self.ensure_active()?;
        if self.started || self.format != CANONICAL_PCM {
            return Err(TtsError::SynthesisFailed(
                "PCM format must be selected once before stream start".into(),
            ));
        }
        let format = HelperAudioFormat {
            sample_rate,
            channels: 1,
            sample_format: HelperSampleFormat::PcmS16Le,
        };
        format
            .validate()
            .map_err(|e| TtsError::InvalidParameter(e.to_string()))?;
        self.format = format;
        Ok(true)
    }

    fn audio_mono_i16(&mut self, samples: &[i16]) -> Result<(), TtsError> {
        self.write_pcm(samples, 1, std::convert::identity)
    }

    fn audio(&mut self, audio: AudioBuffer) -> Result<(), TtsError> {
        self.write_pcm(&audio.samples, STANDARD_CHANNELS, f32_to_i16)
    }

    fn markers(
        &mut self,
        markers: Vec<SynthesisMarker>,
        anchors: Vec<ResolvedAnchor>,
    ) -> Result<(), TtsError> {
        self.ensure_active()?;
        if !self.started {
            return Err(TtsError::SynthesisFailed(
                "progressive engine emitted markers before starting".to_owned(),
            ));
        }
        let markers = helper_markers_from_parts(&markers, &anchors, true)?;
        if markers.is_empty() {
            return Err(TtsError::SynthesisFailed(
                "progressive engine emitted an empty marker batch".to_owned(),
            ));
        }
        self.marker_count = self
            .marker_count
            .checked_add(markers.len())
            .filter(|count| *count <= MAX_HELPER_MARKERS)
            .ok_or_else(|| {
                TtsError::SynthesisFailed(format!(
                    "the engine returned more than {MAX_HELPER_MARKERS} helper markers"
                ))
            })?;
        for marker in &markers {
            if marker.frame_offset < self.frame_count {
                return Err(TtsError::SynthesisFailed(format!(
                    "progressive marker at frame {} arrived after {} audio frames",
                    marker.frame_offset, self.frame_count
                )));
            }
            if self
                .last_marker_offset
                .is_some_and(|previous| marker.frame_offset < previous)
            {
                return Err(TtsError::SynthesisFailed(
                    "progressive markers are not monotonic".to_owned(),
                ));
            }
            self.last_marker_offset = Some(marker.frame_offset);
        }
        self.runtime
            .send_progress(
                self.active,
                self.protocol_version,
                HelperResponseBody::Markers { markers },
            )
            .map_err(|error| TtsError::SynthesisFailed(error.to_string()))
    }
}

#[derive(Debug)]
struct RemoteFault {
    code: HelperErrorCode,
    message: String,
    retryable: bool,
}

impl RemoteFault {
    fn new(code: HelperErrorCode, message: impl Into<String>, retryable: bool) -> Self {
        Self {
            code,
            message: message.into(),
            retryable,
        }
    }

    fn internal(error: impl std::fmt::Display) -> Self {
        Self::new(HelperErrorCode::Internal, error.to_string(), false)
    }
}

fn error_response_body(fault: RemoteFault) -> HelperResponseBody {
    HelperResponseBody::Error {
        code: fault.code,
        message: bounded_message(&fault.message),
        retryable: fault.retryable,
    }
}

fn unavailable_reason(descriptor: &EngineDescriptor) -> &str {
    match &descriptor.availability {
        omnivox_tts::contracts::Availability::Unavailable { reason } => reason,
        omnivox_tts::contracts::Availability::Available => match &descriptor.health {
            omnivox_tts::contracts::EngineHealth::Failed { reason } => reason,
            _ => "the helper engine is not available",
        },
    }
}

fn map_tts_error(error: TtsError) -> RemoteFault {
    match error {
        TtsError::VoiceNotFound(message) => {
            RemoteFault::new(HelperErrorCode::VoiceNotFound, message, false)
        }
        TtsError::NotAvailable => RemoteFault::new(
            HelperErrorCode::NotAvailable,
            "the helper engine is not available",
            true,
        ),
        TtsError::InvalidParameter(message) => {
            RemoteFault::new(HelperErrorCode::InvalidParameter, message, false)
        }
        TtsError::SynthesisFailed(message) => {
            RemoteFault::new(HelperErrorCode::SynthesisFailed, message, true)
        }
    }
}

fn protocol_error_code(error: &HelperProtocolError) -> HelperErrorCode {
    match error {
        HelperProtocolError::UnsupportedVersion(_) => HelperErrorCode::UnsupportedVersion,
        HelperProtocolError::FrameTooLarge
        | HelperProtocolError::TextTooLarge
        | HelperProtocolError::AudioChunkTooLarge => HelperErrorCode::PayloadTooLarge,
        _ => HelperErrorCode::InvalidRequest,
    }
}

fn helper_markers(result: &SynthesisResult) -> Result<Vec<HelperMarker>, TtsError> {
    helper_markers_from_parts(&result.markers, &result.anchors, false)
}

fn helper_markers_from_parts(
    synthesis_markers: &[SynthesisMarker],
    anchors: &[ResolvedAnchor],
    include_anchor_resolutions: bool,
) -> Result<Vec<HelperMarker>, TtsError> {
    let mut markers = synthesis_markers
        .iter()
        .map(|marker| HelperMarker {
            kind: match marker.kind {
                SynthesisMarkerKind::Word => HelperMarkerKind::Word,
                SynthesisMarkerKind::Sentence => HelperMarkerKind::Sentence,
                SynthesisMarkerKind::Phoneme => HelperMarkerKind::Phoneme,
                SynthesisMarkerKind::NativeIndex => HelperMarkerKind::NativeIndex,
            },
            frame_offset: marker.frame_offset,
            text_start: marker.text_start,
            text_length: marker.text_length,
            value: marker.value.clone(),
            resolution: None,
        })
        .collect::<Vec<_>>();
    markers.extend(
        anchors
            .iter()
            .filter(|anchor| {
                include_anchor_resolutions
                    || anchor.resolution == omnivox_tts::AnchorResolution::Exact
            })
            .map(|anchor| HelperMarker {
                kind: HelperMarkerKind::RequestedAnchor,
                frame_offset: anchor.frame_offset.unwrap_or(0),
                text_start: None,
                text_length: None,
                value: Some(anchor.id.clone()),
                resolution: include_anchor_resolutions.then_some(anchor.resolution),
            }),
    );
    if markers.len() > MAX_HELPER_MARKERS {
        return Err(TtsError::SynthesisFailed(format!(
            "the engine returned more than {MAX_HELPER_MARKERS} helper markers"
        )));
    }
    markers.sort_by_key(|marker| marker.frame_offset);
    Ok(markers)
}

fn f32_to_i16(sample: f32) -> i16 {
    let sample = sample.clamp(-1.0, 1.0);
    if sample <= -1.0 {
        i16::MIN
    } else {
        (sample * f32::from(i16::MAX)).round() as i16
    }
}

fn bounded_message(message: &str) -> String {
    let message = if message.is_empty() {
        "helper error"
    } else {
        message
    };
    if message.len() <= MAX_HELPER_MESSAGE_BYTES {
        return message.to_owned();
    }
    let mut end = MAX_HELPER_MESSAGE_BYTES;
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    message[..end].to_owned()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::Condvar;
    use std::time::{Duration, Instant};

    use omnivox_tts::contracts::{
        AcssCapabilities, Availability, EngineCapabilities, EngineHealth, MarkerCapabilities,
        TextRepertoire, VoiceDescriptor,
    };
    use omnivox_tts::{AudioBuffer, VoiceInfo, VoiceQuality};

    use super::*;

    #[derive(Clone, Default)]
    struct SharedWriter(Arc<Mutex<Vec<u8>>>);

    impl Write for SharedWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.0.lock().unwrap().extend_from_slice(bytes);
            Ok(bytes.len())
        }

        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }

    impl SharedWriter {
        fn responses(&self) -> Vec<HelperResponse> {
            let bytes = self.0.lock().unwrap().clone();
            let mut reader = BufReader::new(Cursor::new(bytes));
            let mut responses = Vec::new();
            while let Some(response) = read_frame(&mut reader).unwrap() {
                responses.push(response);
            }
            responses
        }

        fn wait_for(&self, predicate: impl Fn(&HelperResponseBody) -> bool) {
            let deadline = Instant::now() + Duration::from_secs(2);
            loop {
                if self
                    .responses()
                    .iter()
                    .any(|response| predicate(&response.body))
                {
                    return;
                }
                assert!(Instant::now() < deadline, "helper response did not arrive");
                thread::yield_now();
            }
        }
    }

    fn descriptor() -> EngineDescriptor {
        let voice = VoiceInfo {
            identifier: "mock:test".to_owned(),
            name: "Test".to_owned(),
            language: "en-US".to_owned(),
            quality: VoiceQuality::Enhanced,
        };
        EngineDescriptor {
            id: "mock".to_owned(),
            display_name: "Test helper engine".to_owned(),
            version: Some("test".to_owned()),
            availability: Availability::Available,
            health: EngineHealth::Healthy,
            capabilities: EngineCapabilities {
                acss: AcssCapabilities {
                    rate: true,
                    ..AcssCapabilities::default()
                },
                audio_output: AudioOutputMode::BufferedPcm,
                cancellation: CancellationSupport::PlaybackOnly,
                concurrency: ConcurrencyModel::Serialized,
                markers: MarkerCapabilities::default(),
                language_switching: false,
                text_repertoire: TextRepertoire::Unicode,
                post_synthesis_dimensions: Vec::new(),
                native_extensions: Vec::new(),
            },
            voices: vec![VoiceDescriptor::from_voice_info("mock", voice)],
            espeak_variants: Vec::new(),
            default_voice_id: Some("mock:test".to_owned()),
        }
    }

    struct ImmediateEngine;

    impl TtsEngine for ImmediateEngine {
        fn descriptor(&self) -> EngineDescriptor {
            descriptor()
        }

        fn synthesize(&self, request: &SynthesisRequest) -> Result<SynthesisResult, TtsError> {
            Ok(SynthesisResult::audio(
                "mock",
                request.requested_voice.clone(),
                AudioBuffer::new(vec![0.5, -0.5, 1.0, -1.0]),
            ))
        }

        fn stop(&self) {}

        fn is_speaking(&self) -> bool {
            false
        }

        fn available_voices(&self) -> Vec<VoiceInfo> {
            Vec::new()
        }

        fn voice_info(&self, _identifier: &str) -> Option<VoiceInfo> {
            None
        }
    }

    struct EmptyEngine;

    impl TtsEngine for EmptyEngine {
        fn descriptor(&self) -> EngineDescriptor {
            descriptor()
        }

        fn synthesize(&self, request: &SynthesisRequest) -> Result<SynthesisResult, TtsError> {
            Ok(SynthesisResult::audio(
                "mock",
                request.requested_voice.clone(),
                AudioBuffer::empty(),
            ))
        }

        fn stop(&self) {}

        fn is_speaking(&self) -> bool {
            false
        }

        fn available_voices(&self) -> Vec<VoiceInfo> {
            Vec::new()
        }

        fn voice_info(&self, _identifier: &str) -> Option<VoiceInfo> {
            None
        }
    }

    struct UnavailableEngine;

    impl TtsEngine for UnavailableEngine {
        fn descriptor(&self) -> EngineDescriptor {
            let mut descriptor = descriptor();
            descriptor.availability = Availability::Unavailable {
                reason: "test runtime is missing".to_owned(),
            };
            descriptor.voices.clear();
            descriptor.default_voice_id = None;
            descriptor
        }

        fn synthesize(&self, _request: &SynthesisRequest) -> Result<SynthesisResult, TtsError> {
            Err(TtsError::NotAvailable)
        }

        fn stop(&self) {}

        fn is_speaking(&self) -> bool {
            false
        }

        fn available_voices(&self) -> Vec<VoiceInfo> {
            Vec::new()
        }

        fn voice_info(&self, _identifier: &str) -> Option<VoiceInfo> {
            None
        }
    }

    struct BlockingEngine {
        state: Mutex<bool>,
        changed: Condvar,
        started: AtomicBool,
        stops: AtomicUsize,
        observed_cancellation: AtomicBool,
    }

    impl BlockingEngine {
        fn new() -> Self {
            Self {
                state: Mutex::new(false),
                changed: Condvar::new(),
                started: AtomicBool::new(false),
                stops: AtomicUsize::new(0),
                observed_cancellation: AtomicBool::new(false),
            }
        }

        fn wait_for_start(&self) {
            let deadline = Instant::now() + Duration::from_secs(2);
            while !self.started.load(Ordering::Acquire) {
                assert!(Instant::now() < deadline, "blocking engine did not start");
                thread::yield_now();
            }
        }

        fn release(&self) {
            *self.state.lock().unwrap() = true;
            self.changed.notify_all();
        }
    }

    impl TtsEngine for BlockingEngine {
        fn descriptor(&self) -> EngineDescriptor {
            descriptor()
        }

        fn synthesize(&self, request: &SynthesisRequest) -> Result<SynthesisResult, TtsError> {
            self.started.store(true, Ordering::Release);
            let mut released = self.state.lock().unwrap();
            while !*released {
                released = self.changed.wait(released).unwrap();
            }
            self.observed_cancellation.store(
                request
                    .cancellation
                    .as_ref()
                    .is_some_and(SynthesisCancellationToken::is_cancelled),
                Ordering::Release,
            );
            Ok(SynthesisResult::audio(
                "mock",
                request.requested_voice.clone(),
                AudioBuffer::empty(),
            ))
        }

        fn stop(&self) {
            self.stops.fetch_add(1, Ordering::AcqRel);
        }

        fn is_speaking(&self) -> bool {
            self.started.load(Ordering::Acquire)
        }

        fn available_voices(&self) -> Vec<VoiceInfo> {
            Vec::new()
        }

        fn voice_info(&self, _identifier: &str) -> Option<VoiceInfo> {
            None
        }
    }

    struct ProgressiveEngine {
        release: Mutex<bool>,
        changed: Condvar,
        first_window_sent: AtomicBool,
    }

    impl ProgressiveEngine {
        fn new() -> Self {
            Self {
                release: Mutex::new(false),
                changed: Condvar::new(),
                first_window_sent: AtomicBool::new(false),
            }
        }

        fn release(&self) {
            *self.release.lock().unwrap() = true;
            self.changed.notify_all();
        }
    }

    impl TtsEngine for ProgressiveEngine {
        fn descriptor(&self) -> EngineDescriptor {
            let mut descriptor = descriptor();
            descriptor.capabilities.audio_output = AudioOutputMode::StreamingPcm;
            descriptor
        }

        fn synthesize(&self, request: &SynthesisRequest) -> Result<SynthesisResult, TtsError> {
            Ok(SynthesisResult::audio(
                "mock",
                request.requested_voice.clone(),
                AudioBuffer::new(vec![0.25, -0.25, 0.5, -0.5]),
            ))
        }

        fn synthesize_stream(
            &self,
            request: &SynthesisRequest,
            sink: &mut dyn SynthesisStreamSink,
        ) -> Result<omnivox_tts::SynthesisStreamCompletion, TtsError> {
            sink.start(SynthesisStreamStart {
                engine_id: "mock".to_owned(),
                actual_voice: request.requested_voice.clone(),
                degraded_acss: Vec::new(),
            })?;
            sink.audio(AudioBuffer::new(vec![0.25, -0.25]))?;
            self.first_window_sent.store(true, Ordering::Release);
            let mut release = self.release.lock().unwrap();
            while !*release {
                release = self.changed.wait(release).unwrap();
            }
            sink.audio(AudioBuffer::new(vec![0.5, -0.5]))?;
            Ok(omnivox_tts::SynthesisStreamCompletion { frame_count: 2 })
        }

        fn stop(&self) {
            self.release();
        }

        fn is_speaking(&self) -> bool {
            self.first_window_sent.load(Ordering::Acquire)
        }

        fn available_voices(&self) -> Vec<VoiceInfo> {
            Vec::new()
        }

        fn voice_info(&self, _identifier: &str) -> Option<VoiceInfo> {
            None
        }
    }

    fn hello(request_id: u64) -> HelperRequest {
        HelperRequest::new(
            request_id,
            HelperRequestBody::Hello {
                supported_protocol_versions: SUPPORTED_HELPER_PROTOCOL_VERSIONS.to_vec(),
            },
        )
    }

    fn synthesis(request_id: u64) -> HelperRequest {
        HelperRequest::new(
            request_id,
            HelperRequestBody::Synthesize {
                text: "Helper protocol".to_owned(),
                settings: HelperSynthesisSettings {
                    voice_id: Some("mock:test".to_owned()),
                    rate: 0.5,
                    pitch: 1.0,
                    volume: 1.0,
                    pitch_range: None,
                    stress: None,
                    richness: None,
                },
                anchors: Some(Vec::new()),
            },
        )
    }

    #[test]
    fn native_mono_preserves_signed_samples_and_rejects_format_changes() {
        let writer = SharedWriter::default();
        let runtime = HelperRuntime::new(
            Arc::new(ImmediateEngine),
            writer.clone(),
            "Test helper".into(),
            "1".into(),
        )
        .unwrap();
        let active = ActiveSynthesis {
            request_id: 1,
            cancelled: SynthesisCancellationToken::new(),
        };
        let mut sink =
            ProgressiveWireSink::new(&runtime, HELPER_PROTOCOL_V5, &active, "mock:test".into());
        assert!(sink.select_mono_i16(0).is_err());
        assert!(sink.select_mono_i16(11_025).unwrap());
        assert!(sink.audio_mono_i16(&[1]).is_err());
        assert!(sink.select_mono_i16(22_050).is_err());
        sink.start(SynthesisStreamStart {
            engine_id: "mock".into(),
            actual_voice: Some(PhysicalVoiceId::new("mock", "mock:test")),
            degraded_acss: vec![],
        })
        .unwrap();
        assert!(sink.select_mono_i16(11_025).is_err());
        assert!(sink.audio(AudioBuffer::new(vec![0.0; 2])).is_err());
        assert!(sink.audio_mono_i16(&[]).is_err());
        let mut pcm = vec![0; MAX_HELPER_AUDIO_CHUNK_BYTES / 2 - 1];
        pcm.extend([i16::MIN, -1, 0, i16::MAX]);
        sink.audio_mono_i16(&pcm).unwrap();
        sink.complete(pcm.len() as u64).unwrap();
        active.cancelled.cancel();
        assert!(sink.audio_mono_i16(&[1]).is_err());
        let frames = writer.responses();
        assert_eq!(frames.len(), 3);
        let HelperResponseBody::SynthesisStarted { format, .. } = frames[0].body else {
            panic!("missing start");
        };
        assert_eq!((format.sample_rate, format.channels), (11_025, 1));
        let mut received = Vec::new();
        for (index, frame) in frames[1..].iter().enumerate() {
            let HelperResponseBody::AudioChunk { chunk } = &frame.body else {
                panic!("missing chunk");
            };
            assert_eq!(chunk.sequence, index as u32);
            received.extend(chunk.decode_samples().unwrap());
        }
        assert_eq!(received, pcm);
    }

    #[test]
    fn negotiates_and_streams_bounded_canonical_pcm() {
        let writer = SharedWriter::default();
        let engine: Arc<dyn TtsEngine> = Arc::new(ImmediateEngine);
        let runtime = Arc::new(
            HelperRuntime::new(
                engine,
                writer.clone(),
                "Test helper".to_owned(),
                "1".to_owned(),
            )
            .unwrap(),
        );

        runtime.handle(hello(1)).unwrap();
        runtime
            .handle(HelperRequest::new(2, HelperRequestBody::Describe))
            .unwrap();
        runtime.handle(synthesis(3)).unwrap();
        writer.wait_for(|body| matches!(body, HelperResponseBody::SynthesisCompleted { .. }));

        let responses = writer.responses();
        assert!(responses.iter().all(|response| response.validate().is_ok()));
        let described = responses.iter().find_map(|response| match &response.body {
            HelperResponseBody::Descriptor { descriptor } => Some(descriptor),
            _ => None,
        });
        assert_eq!(
            described.unwrap().capabilities.cancellation,
            CancellationSupport::SynthesisAndPlayback
        );
        let chunks = responses
            .iter()
            .filter_map(|response| match &response.body {
                HelperResponseBody::AudioChunk { chunk } => Some(chunk.decode_samples().unwrap()),
                _ => None,
            })
            .flatten()
            .collect::<Vec<_>>();
        assert_eq!(chunks, vec![16384, -16384, 32767, -32768]);
        assert!(responses.iter().any(|response| matches!(
            response.body,
            HelperResponseBody::SynthesisCompleted { frame_count: 2 }
        )));
    }

    #[test]
    fn progressive_engine_publishes_audio_before_native_completion() {
        let writer = SharedWriter::default();
        let native = Arc::new(ProgressiveEngine::new());
        let engine: Arc<dyn TtsEngine> = native.clone();
        let runtime = Arc::new(
            HelperRuntime::new(
                engine,
                writer.clone(),
                "Test helper".to_owned(),
                "1".to_owned(),
            )
            .unwrap(),
        );

        runtime.handle(hello(1)).unwrap();
        runtime
            .handle(HelperRequest::new(2, HelperRequestBody::Describe))
            .unwrap();
        runtime.handle(synthesis(3)).unwrap();
        writer.wait_for(|body| matches!(body, HelperResponseBody::AudioChunk { .. }));
        assert!(native.first_window_sent.load(Ordering::Acquire));
        assert!(!writer.responses().iter().any(|response| matches!(
            response.body,
            HelperResponseBody::SynthesisCompleted { .. }
        )));

        native.release();
        writer.wait_for(|body| matches!(body, HelperResponseBody::SynthesisCompleted { .. }));
        let responses = writer.responses();
        let chunks = responses
            .iter()
            .filter_map(|response| match &response.body {
                HelperResponseBody::AudioChunk { chunk } => Some(chunk.decode_samples().unwrap()),
                _ => None,
            })
            .collect::<Vec<_>>();
        assert_eq!(chunks, vec![vec![8192, -8192], vec![16384, -16384]]);
        assert!(responses.iter().any(|response| matches!(
            response.body,
            HelperResponseBody::SynthesisCompleted { frame_count: 2 }
        )));
    }

    #[test]
    fn empty_synthesis_omits_empty_stream_frames() {
        let writer = SharedWriter::default();
        let engine: Arc<dyn TtsEngine> = Arc::new(EmptyEngine);
        let runtime = Arc::new(
            HelperRuntime::new(
                engine,
                writer.clone(),
                "Test helper".to_owned(),
                "1".to_owned(),
            )
            .unwrap(),
        );

        runtime.handle(hello(1)).unwrap();
        runtime.handle(synthesis(2)).unwrap();
        writer.wait_for(|body| matches!(body, HelperResponseBody::SynthesisCompleted { .. }));

        let responses = writer.responses();
        assert!(!responses.iter().any(|response| matches!(
            response.body,
            HelperResponseBody::AudioChunk { .. } | HelperResponseBody::Markers { .. }
        )));
        assert!(responses.iter().any(|response| matches!(
            response.body,
            HelperResponseBody::SynthesisCompleted { frame_count: 0 }
        )));
    }

    #[test]
    fn prepared_frames_cannot_follow_an_accepted_cancel() {
        let writer = SharedWriter::default();
        let runtime = HelperRuntime::new(
            Arc::new(ProgressiveEngine::new()),
            writer.clone(),
            "Test helper".into(),
            "1".into(),
        )
        .unwrap();
        let active = ActiveSynthesis {
            request_id: 2,
            cancelled: SynthesisCancellationToken::new(),
        };
        runtime.state.lock().unwrap().active = Some(active.clone());
        let mut sink =
            ProgressiveWireSink::new(&runtime, HELPER_PROTOCOL_V5, &active, "voice".into());
        // The worker has checked the token and prepared a frame. The command
        // thread wins the writer lock before that frame reaches stdout.
        sink.ensure_active().unwrap();
        let chunk = HelperPcmChunk::from_bytes(0, &[0, 0, 0, 0]).unwrap();
        runtime.handle_cancel(3, 2, HELPER_PROTOCOL_V5).unwrap();
        sink.ensure_started("voice".into()).unwrap();
        runtime
            .send_progress(
                &active,
                HELPER_PROTOCOL_V5,
                HelperResponseBody::AudioChunk { chunk },
            )
            .unwrap();
        runtime
            .finish_synthesis(
                HELPER_PROTOCOL_V5,
                &active,
                HelperResponseBody::SynthesisCompleted { frame_count: 1 },
            )
            .unwrap();
        let responses = writer.responses();
        assert_eq!(responses.len(), 2);
        assert!(matches!(
            responses[0].body,
            HelperResponseBody::CancelAccepted { .. }
        ));
        assert!(matches!(
            responses[1].body,
            HelperResponseBody::SynthesisCancelled
        ));
    }

    #[test]
    fn cancel_is_acknowledged_while_native_synthesis_is_blocked() {
        let writer = SharedWriter::default();
        let native = Arc::new(BlockingEngine::new());
        let engine: Arc<dyn TtsEngine> = native.clone();
        let runtime = Arc::new(
            HelperRuntime::new(
                engine,
                writer.clone(),
                "Test helper".to_owned(),
                "1".to_owned(),
            )
            .unwrap(),
        );

        runtime.handle(hello(1)).unwrap();
        runtime.handle(synthesis(2)).unwrap();
        native.wait_for_start();
        runtime
            .handle(HelperRequest::new(
                3,
                HelperRequestBody::Cancel {
                    target_request_id: 2,
                },
            ))
            .unwrap();
        writer.wait_for(|body| matches!(body, HelperResponseBody::CancelAccepted { .. }));
        assert_eq!(native.stops.load(Ordering::Acquire), 1);

        native.release();
        writer.wait_for(|body| matches!(body, HelperResponseBody::SynthesisCancelled));
        assert!(native.observed_cancellation.load(Ordering::Acquire));
        let responses = writer.responses();
        assert!(!responses
            .iter()
            .any(|response| matches!(response.body, HelperResponseBody::AudioChunk { .. })));
        assert!(responses
            .iter()
            .any(|response| matches!(response.body, HelperResponseBody::SynthesisCancelled)));
        let accepted = responses
            .iter()
            .position(|response| matches!(response.body, HelperResponseBody::CancelAccepted { .. }))
            .unwrap();
        let cancelled = responses
            .iter()
            .position(|response| matches!(response.body, HelperResponseBody::SynthesisCancelled))
            .unwrap();
        assert!(accepted < cancelled);
    }

    #[test]
    fn shutdown_does_not_wait_for_a_blocked_native_call() {
        let writer = SharedWriter::default();
        let native = Arc::new(BlockingEngine::new());
        let engine: Arc<dyn TtsEngine> = native.clone();
        let runtime = Arc::new(
            HelperRuntime::new(
                engine,
                writer.clone(),
                "Test helper".to_owned(),
                "1".to_owned(),
            )
            .unwrap(),
        );

        runtime.handle(hello(1)).unwrap();
        runtime.handle(synthesis(2)).unwrap();
        native.wait_for_start();
        let started_at = Instant::now();
        assert_eq!(
            runtime
                .handle(HelperRequest::new(3, HelperRequestBody::Shutdown))
                .unwrap(),
            HandleOutcome::Shutdown
        );
        assert!(started_at.elapsed() < Duration::from_millis(100));
        writer.wait_for(|body| matches!(body, HelperResponseBody::ShuttingDown));
        assert_eq!(native.stops.load(Ordering::Acquire), 1);

        native.release();
        writer.wait_for(|body| matches!(body, HelperResponseBody::SynthesisCancelled));
    }

    #[test]
    fn malformed_input_receives_an_unowned_protocol_error() {
        let writer = SharedWriter::default();
        let engine: Arc<dyn TtsEngine> = Arc::new(ImmediateEngine);
        let result = run_helper(
            BufReader::new(Cursor::new(b"{not-json}\n")),
            writer.clone(),
            engine,
            "Test helper",
            "1",
        );

        assert!(matches!(result, Err(HelperServerError::Protocol(_))));
        let responses = writer.responses();
        assert_eq!(responses.len(), 1);
        assert_eq!(responses[0].request_id, None);
        assert!(matches!(
            responses[0].body,
            HelperResponseBody::Error {
                code: HelperErrorCode::InvalidRequest,
                ..
            }
        ));
    }

    #[test]
    fn unknown_native_fields_never_reach_the_engine() {
        struct CountedEngine(std::sync::atomic::AtomicUsize);
        impl TtsEngine for CountedEngine {
            fn descriptor(&self) -> EngineDescriptor {
                descriptor()
            }
            fn synthesize(&self, request: &SynthesisRequest) -> Result<SynthesisResult, TtsError> {
                self.0.fetch_add(1, Ordering::SeqCst);
                ImmediateEngine.synthesize(request)
            }
            fn stop(&self) {}
            fn is_speaking(&self) -> bool {
                false
            }
            fn available_voices(&self) -> Vec<VoiceInfo> {
                Vec::new()
            }
            fn voice_info(&self, _: &str) -> Option<VoiceInfo> {
                None
            }
        }
        for version in 1..=5 {
            let writer = SharedWriter::default();
            let engine = Arc::new(CountedEngine(std::sync::atomic::AtomicUsize::new(0)));
            let input = format!(
                "{{\"protocol_version\":{version},\"request_id\":1,\"type\":\"hello\",\"supported_protocol_versions\":[{version}]}}\n\
                 {{\"protocol_version\":{version},\"request_id\":2,\"type\":\"synthesize\",\"text\":\"hello\",\"settings\":{{\"voice_id\":null,\"rate\":0.5,\"pitch\":1,\"volume\":1}},\"voice_parameters\":null{}}}\n",
                if version >= 2 { ",\"anchors\":[]" } else { "" }
            );
            let result = run_helper(
                BufReader::new(Cursor::new(input)),
                writer.clone(),
                engine.clone(),
                "Test helper",
                "1",
            );
            assert!(matches!(result, Err(HelperServerError::Protocol(_))));
            assert_eq!(engine.0.load(Ordering::SeqCst), 0);
            let responses = writer.responses();
            assert_eq!(responses.len(), 2);
            assert!(matches!(
                responses[1].body,
                HelperResponseBody::Error {
                    code: HelperErrorCode::InvalidRequest,
                    ..
                }
            ));
        }
    }

    #[test]
    fn unavailable_engine_negotiates_and_reports_runtime_diagnostics() {
        let writer = SharedWriter::default();
        let engine: Arc<dyn TtsEngine> = Arc::new(UnavailableEngine);
        let runtime = Arc::new(
            HelperRuntime::new(
                engine,
                writer.clone(),
                "Test helper".to_owned(),
                "1".to_owned(),
            )
            .unwrap(),
        );

        runtime.handle(hello(1)).unwrap();
        runtime
            .handle(HelperRequest::new(2, HelperRequestBody::Describe))
            .unwrap();
        runtime.handle(synthesis(3)).unwrap();
        runtime
            .handle(HelperRequest::new(4, HelperRequestBody::Ping))
            .unwrap();
        assert_eq!(
            runtime
                .handle(HelperRequest::new(5, HelperRequestBody::Shutdown))
                .unwrap(),
            HandleOutcome::Shutdown
        );

        let responses = writer.responses();
        let unavailable = responses
            .iter()
            .filter(|response| {
                matches!(
                    &response.body,
                    HelperResponseBody::Error {
                        code: HelperErrorCode::NotAvailable,
                        message,
                        retryable: true,
                    } if message == "test runtime is missing"
                )
            })
            .count();
        assert_eq!(unavailable, 2);
        assert!(responses
            .iter()
            .any(|response| matches!(response.body, HelperResponseBody::Pong)));
        assert!(responses
            .iter()
            .any(|response| matches!(response.body, HelperResponseBody::ShuttingDown)));
    }
    #[test]
    fn native_strict_failure_precedes_start_and_preserves_followup_queries() {
        use omnivox_tts::native_parameters::{CatalogueIdentity, NativePatch};
        let writer = SharedWriter::default();
        let mut host = HelperRuntime::new(
            Arc::new(ImmediateEngine),
            writer.clone(),
            "test".into(),
            "1".into(),
        )
        .unwrap();
        host.native_enabled = true;
        let runtime = Arc::new(host);
        runtime
            .handle(HelperRequest::with_version(
                6,
                1,
                HelperRequestBody::Hello {
                    supported_protocol_versions: vec![6, 5],
                },
            ))
            .unwrap();
        let HelperRequestBody::Synthesize {
            text,
            settings,
            anchors,
        } = synthesis(2).body
        else {
            unreachable!()
        };
        runtime
            .handle_parameters(native::Request {
                protocol_version: 6,
                request_id: 2,
                body: native::RequestBody::Synthesize {
                    text,
                    settings,
                    anchors: anchors.unwrap(),
                    voice_parameters: Some(native::VoiceParameters {
                        native: NativePatch {
                            engine_id: "mock".into(),
                            schema_id: "test.v1".into(),
                            parameters: Default::default(),
                        },
                        expected_identity: CatalogueIdentity {
                            schema_id: "test.v1".into(),
                            profile_id: "test.v1".into(),
                            catalogue_revision: "a".repeat(64),
                            runtime_generation: 1,
                        },
                        context_dimensions: vec![],
                        unavailable_policy: native::UnavailablePolicy::Require,
                    }),
                },
            })
            .unwrap();
        writer.wait_for(|body| matches!(body, HelperResponseBody::Error { .. }));
        let responses = writer.responses();
        assert!(!responses.iter().any(|r| matches!(
            r.body,
            HelperResponseBody::SynthesisStarted { .. } | HelperResponseBody::AudioChunk { .. }
        )));
        runtime
            .handle(HelperRequest::with_version(6, 3, HelperRequestBody::Ping))
            .unwrap();
        assert!(writer
            .responses()
            .iter()
            .any(|r| r.request_id == Some(3) && matches!(r.body, HelperResponseBody::Pong)));
    }
}
