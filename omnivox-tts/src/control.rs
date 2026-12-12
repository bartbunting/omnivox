//! Versioned Base64-JSON control protocol.
//!
//! Presentation transactions remain in the legacy line protocol. This channel
//! carries discovery, configuration, and diagnostic messages without making
//! native identifiers part of Tcl command syntax.

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use thiserror::Error;

use crate::contracts::{
    AcssDimension, EngineDescriptor, FallbackPolicy, LogicalVoiceDefinition, NormalizedAcss,
    PhysicalVoiceId, PostSynthesisDimension, PostSynthesisStyle, VoiceSelector,
};
use crate::logical_voices::{
    LogicalVoiceBinding, LogicalVoiceRegistration, LogicalVoiceRegistry, LogicalVoiceRegistryError,
};
use crate::routing_policy::{
    RoutingPolicy, RoutingPolicyError, RoutingPolicyRegistration, RoutingPolicyRegistry,
};
use crate::voice_choices::{ChoiceTuningError, RegisteredVoiceDefinition};
use crate::voice_preview_v2::{VoicePreviewRequestV2, VoicePreviewResponseV2};

/// Current control protocol version.
pub const CONTROL_PROTOCOL_VERSION: u32 = 1;
pub const AUDIO_CHANNEL_FEATURE: &str = "audio_channel_selection_v1";

/// Maximum decoded JSON payload accepted from a client.
pub const MAX_CONTROL_PAYLOAD_BYTES: usize = 256 * 1024;

/// Conservative maximum Base64 size for the decoded payload bound.
pub const MAX_CONTROL_ENCODED_BYTES: usize = (MAX_CONTROL_PAYLOAD_BYTES / 3) * 4 + 8;

/// Maximum UTF-8 text accepted by one transactional preview request.
pub const MAX_PREVIEW_TEXT_BYTES: usize = 16 * 1024;

/// Legacy commands reported as parsed but unsupported by current policy.
///
/// The CLI has a cross-layer test against the parser crate's corresponding
/// list so capability negotiation cannot drift from command admission.
pub const DEPRECATED_PROTOCOL_COMMANDS: &[&str] = &[
    "set_lang",
    "set_next_lang",
    "set_previous_lang",
    "set_preferred_lang",
    "tts_set_notification_channel",
];

/// Prefix used for machine-readable server events on stdout.
pub const CONTROL_EVENT_PREFIX: &str = "__OMNIVOX_CONTROL__";

/// One versioned client request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlRequestEnvelope {
    pub protocol_version: u32,
    pub request_id: u64,
    #[serde(flatten)]
    pub request: ControlRequest,
}

/// Requests implemented by the control channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlRequest {
    Capabilities,
    Inventory,
    VoiceLibraryStatusV1,
    EngineConfigurationStatusV1,
    HostPreferencesStatusV1,
    AudioDevicesV1,
    AudioDeviceStatusV1,
    AudioChannelsV1,
    SetAudioChannelsV1 {
        channel: omnivox_core::state::ChannelMode,
    },
    ApplyAudioDeviceV1(crate::audio_devices::ApplyDevice),
    CancelAudioDeviceV1(crate::audio_devices::CancelDevice),
    ReloadPunctuationV1(crate::host_preferences::ReloadPunctuation),
    ReloadHostPreferencesV1(crate::host_preferences::ReloadPunctuation),
    GetPunctuationProfilesV1,
    SetPunctuationProfileV1 {
        profile: String,
    },
    GetEngineParametersV1(crate::engine_parameters::CatalogueQuery),
    ExplainVoiceParametersV1(crate::voice_explanation::ExplanationRequest),
    RegisterLogicalVoices {
        registry_generation: u64,
        definitions: Vec<LogicalVoiceDefinition>,
        #[serde(default)]
        fallback_policy: FallbackPolicy,
    },
    RegisterLogicalVoicesV2(VoiceRegistrationV2),
    RegisterLogicalVoicesV3(crate::engine_voice_choices::VoiceRegistrationV3),
    SetRoutingPolicy {
        routing_policy_generation: u64,
        #[serde(flatten)]
        policy: RoutingPolicy,
    },
    RequestEngineRecoveryProbe {
        engine_id: String,
    },
    PreviewVoice(VoicePreviewRequest),
    PreviewVoiceV2(VoicePreviewRequestV2),
    PreviewVoiceV3(crate::voice_preview_v3::VoicePreviewRequestV3),
    Preview {
        text: String,
        selector: VoiceSelector,
        #[serde(default)]
        language: Option<String>,
        #[serde(default)]
        acss: NormalizedAcss,
        /// Signed points relative to the server's current normalized speech
        /// rate. Mutually exclusive with `acss.rate`.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        rate_offset: Option<i16>,
        #[serde(default)]
        effects: PostSynthesisStyle,
    },
}

/// Complete mixed registry replacement. New forms reject omitted policy fields
/// and extensions without changing the older registration grammar.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoiceRegistrationV2 {
    pub registry_generation: u64,
    pub definitions: Vec<RegisteredVoiceDefinition>,
    pub fallback_policy: ChoiceFallbackPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChoiceFallbackPolicy {
    pub preferred_engines: Vec<String>,
    pub allow_same_language_on_requested_engine: bool,
    #[serde(deserialize_with = "crate::voice_choices::optional_choice_selector")]
    pub global_default: Option<VoiceSelector>,
    pub fallback_engines: Vec<String>,
}

impl From<ChoiceFallbackPolicy> for FallbackPolicy {
    fn from(policy: ChoiceFallbackPolicy) -> Self {
        Self {
            preferred_engines: policy.preferred_engines,
            allow_same_language_on_requested_engine: policy.allow_same_language_on_requested_engine,
            global_default: policy.global_default,
            fallback_engines: policy.fallback_engines,
        }
    }
}

/// One complete unsaved voice and its frozen workstation policy.
/// Kept separate from the exact-audition request to preserve older semantics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoicePreviewRequest {
    pub text: String,
    pub preferences: Vec<VoiceSelector>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub acss: NormalizedAcss,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate_offset: Option<i16>,
    #[serde(default)]
    pub effects: PostSynthesisStyle,
    pub fallback_policy: VoicePreviewPolicy,
    pub disabled_engine_ids: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_base_rate: Option<f32>,
}

/// Require every effective-policy field, including explicit empty arrays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VoicePreviewPolicy {
    pub preferred_engines: Vec<String>,
    pub allow_same_language_on_requested_engine: bool,
    // Option normally accepts absence; require an explicit null or selector.
    #[serde(deserialize_with = "deserialize_required_optional")]
    pub global_default: Option<VoiceSelector>,
    pub fallback_engines: Vec<String>,
}

fn deserialize_required_optional<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer)
}

impl From<VoicePreviewPolicy> for FallbackPolicy {
    fn from(policy: VoicePreviewPolicy) -> Self {
        Self {
            preferred_engines: policy.preferred_engines,
            allow_same_language_on_requested_engine: policy.allow_same_language_on_requested_engine,
            global_default: policy.global_default,
            fallback_engines: policy.fallback_engines,
        }
    }
}

/// One versioned server response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ControlResponseEnvelope {
    pub protocol_version: u32,
    pub request_id: Option<u64>,
    #[serde(flatten)]
    pub response: ControlResponse,
}

/// Immutable profile identity advertised by each worker.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PunctuationProfileDescriptor {
    pub id: String,
    pub fallback: omnivox_core::PunctuationLevel,
    pub sha256: String,
}

impl PunctuationProfileDescriptor {
    /// Catalogue the profiles in this worker's admitted punctuation tables.
    pub fn catalogue(tables: &omnivox_core::punctuation::PunctuationTables) -> Vec<Self> {
        use sha2::{Digest, Sha256};
        tables
            .profiles
            .iter()
            .map(|(id, profile)| Self {
                id: id.clone(),
                fallback: profile.fallback,
                sha256: Sha256::digest(
                    serde_json::to_vec(profile).expect("punctuation profile encoding"),
                )
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect(),
            })
            .collect()
    }
}

impl ControlResponse {
    /// Select a profile on this worker, retaining its selection on error.
    pub fn select_punctuation(state: &mut omnivox_core::TtsState, profile: String) -> Self {
        if state.punctuation_tables.profiles.contains_key(&profile) {
            state.punctuation_profile = Some(profile.clone());
            Self::PunctuationProfileSelectedV1 { profile }
        } else {
            Self::Error {
                code: ControlErrorCode::InvalidConfiguration,
                message: "unknown punctuation profile; current selection unchanged".into(),
            }
        }
    }
}

/// Response payloads emitted by the control channel.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ControlResponse {
    AudioChannelsV1 {
        speech: omnivox_core::state::ChannelMode,
        tone: omnivox_core::state::ChannelMode,
        sound: omnivox_core::state::ChannelMode,
    },
    PunctuationProfilesV1 {
        profiles: Vec<PunctuationProfileDescriptor>,
    },
    PunctuationProfileSelectedV1 {
        profile: String,
    },
    VoiceLibraryStatusV1(crate::voice_library::VoiceLibraryStatus),
    EngineConfigurationStatusV1(crate::engine_configuration::EngineConfigurationStatus),
    HostPreferencesStatusV1(crate::host_preferences::Status),
    AudioDevicesV1(omnivox_core::audio_device::DeviceCatalogue),
    AudioDeviceStatusV1(crate::audio_devices::DeviceStatus),
    AudioDeviceResultV1(crate::audio_devices::DeviceResult),
    ReloadPunctuationV1(crate::host_preferences::ReloadResult),
    ReloadHostPreferencesV1(crate::host_preferences::ReloadResult),
    VoiceParametersExplainedV1(crate::voice_explanation::ExplanationResponse),
    EngineParametersV1 {
        engine_id: String,
        result: crate::engine_parameters::CatalogueResult,
    },
    Capabilities {
        server_version: String,
        supported_protocol_versions: Vec<u32>,
        features: Vec<String>,
        /// Parsed commands that return an explicit unsupported response.
        #[serde(default)]
        deprecated_commands: Vec<String>,
    },
    Inventory {
        inventory_generation: u64,
        preferred_engine_id: String,
        routing_policy: RoutingPolicyRegistration,
        engine_runtime: Vec<EngineRuntimeStatus>,
        engines: Vec<EngineDescriptor>,
    },
    LogicalVoicesRegistered {
        inventory_generation: u64,
        registration: LogicalVoiceRegistration,
    },
    LogicalVoicesRegisteredV2 {
        registry_generation: u64,
        inventory_generation: u64,
        definition_count: usize,
        unresolved_logical_voice_ids: Vec<String>,
    },
    LogicalVoicesRegisteredV3 {
        registry_generation: u64,
        inventory_generation: u64,
        definition_count: usize,
        unresolved_logical_voice_ids: Vec<String>,
        native_status: Vec<crate::engine_voice_choices::NativeChoiceStatus>,
    },
    RoutingPolicyApplied {
        inventory_generation: u64,
        routing_policy: RoutingPolicyRegistration,
        logical_voices: LogicalVoiceRegistration,
    },
    EngineRecoveryProbeRequested {
        inventory_generation: u64,
        engine_id: String,
    },
    PreviewVoiceCompleted {
        status: PreviewStatus,
        realized: Option<PhysicalVoiceId>,
        realizations: Vec<PhysicalVoiceId>,
        realizations_truncated: bool,
        degraded_acss: Vec<AcssDimension>,
        degraded_effects: Vec<PostSynthesisDimension>,
        message: Option<String>,
        base_rate: f32,
        effective_disabled_engine_ids: Vec<String>,
    },
    PreviewVoiceCompletedV2(VoicePreviewResponseV2),
    PreviewVoiceCompletedV3(crate::voice_preview_v3::VoicePreviewResponseV3),
    PreviewCompleted {
        status: PreviewStatus,
        requested: VoiceSelector,
        realized: Option<PhysicalVoiceId>,
        degraded_acss: Vec<AcssDimension>,
        degraded_effects: Vec<PostSynthesisDimension>,
        message: Option<String>,
    },
    Error {
        code: ControlErrorCode,
        message: String,
    },
}

/// Terminal state of a one-shot voice preview.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PreviewStatus {
    Completed,
    Cancelled,
    Failed,
}

/// Runtime circuit state exposed separately from static engine capability.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EngineCircuitStatus {
    Closed,
    Cooldown,
    Ready,
    Probing,
}

/// Dynamic operational state for one inventory engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineRuntimeStatus {
    pub engine_id: String,
    pub circuit: EngineCircuitStatus,
    pub last_failure: Option<String>,
    pub cooldown_remaining_ms: Option<u64>,
    pub disabled_by_policy: bool,
}

/// Stable machine-readable control error codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ControlErrorCode {
    MalformedRequest,
    UnsupportedVersion,
    UnsupportedOperation,
    PayloadTooLarge,
    InvalidConfiguration,
    StaleGeneration,
    GenerationConflict,
}

/// Encoding or decoding failure before request dispatch.
#[derive(Debug, Error)]
pub enum ControlCodecError {
    #[error("control payload exceeds the {MAX_CONTROL_PAYLOAD_BYTES}-byte limit")]
    PayloadTooLarge,

    #[error("control payload is not valid Base64: {0}")]
    InvalidBase64(#[source] base64::DecodeError),

    #[error("control payload is not valid JSON: {0}")]
    InvalidJson(#[source] serde_json::Error),
}

impl ControlCodecError {
    pub fn code(&self) -> ControlErrorCode {
        match self {
            Self::PayloadTooLarge => ControlErrorCode::PayloadTooLarge,
            Self::InvalidBase64(_) | Self::InvalidJson(_) => ControlErrorCode::MalformedRequest,
        }
    }
}

/// Encode a request as one unwrapped Base64 field.
pub fn encode_request(request: &ControlRequestEnvelope) -> Result<String, ControlCodecError> {
    encode_json(request)
}

/// Decode and bound one request field.
pub fn decode_request(payload: &str) -> Result<ControlRequestEnvelope, ControlCodecError> {
    let bytes = decode_bytes(payload)?;
    let request: ControlRequestEnvelope =
        serde_json::from_slice(&bytes).map_err(ControlCodecError::InvalidJson)?;
    if matches!(
        request.request,
        ControlRequest::RegisterLogicalVoicesV2(_)
            | ControlRequest::RegisterLogicalVoicesV3(_)
            | ControlRequest::PreviewVoiceV2(_)
            | ControlRequest::PreviewVoiceV3(_)
            | ControlRequest::VoiceLibraryStatusV1
            | ControlRequest::EngineConfigurationStatusV1
            | ControlRequest::HostPreferencesStatusV1
            | ControlRequest::AudioDevicesV1
            | ControlRequest::AudioDeviceStatusV1
            | ControlRequest::AudioChannelsV1
            | ControlRequest::SetAudioChannelsV1 { .. }
            | ControlRequest::ApplyAudioDeviceV1(_)
            | ControlRequest::CancelAudioDeviceV1(_)
            | ControlRequest::ReloadPunctuationV1(_)
            | ControlRequest::ReloadHostPreferencesV1(_)
            | ControlRequest::GetPunctuationProfilesV1
            | ControlRequest::SetPunctuationProfileV1 { .. }
            | ControlRequest::GetEngineParametersV1(_)
            | ControlRequest::ExplainVoiceParametersV1(_)
    ) {
        // Legacy definitions inside a new envelope may accept extension keys,
        // but no key in the new message may occur twice.
        serde_json::from_slice::<DuplicateFreeJson>(&bytes)
            .map_err(ControlCodecError::InvalidJson)?;
    }
    if matches!(
        request.request,
        ControlRequest::EngineConfigurationStatusV1
            | ControlRequest::HostPreferencesStatusV1
            | ControlRequest::AudioDevicesV1
            | ControlRequest::AudioDeviceStatusV1
            | ControlRequest::AudioChannelsV1
            | ControlRequest::SetAudioChannelsV1 { .. }
            | ControlRequest::ApplyAudioDeviceV1(_)
            | ControlRequest::CancelAudioDeviceV1(_)
            | ControlRequest::ReloadPunctuationV1(_)
            | ControlRequest::ReloadHostPreferencesV1(_)
            | ControlRequest::GetPunctuationProfilesV1
            | ControlRequest::SetPunctuationProfileV1 { .. }
    ) {
        let value: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(ControlCodecError::InvalidJson)?;
        let count = match request.request {
            ControlRequest::ApplyAudioDeviceV1(_) | ControlRequest::CancelAudioDeviceV1(_) => 5,
            ControlRequest::SetPunctuationProfileV1 { .. }
            | ControlRequest::SetAudioChannelsV1 { .. } => 4,
            ControlRequest::ReloadPunctuationV1(_) | ControlRequest::ReloadHostPreferencesV1(_) => {
                6
            }
            _ => 3,
        };
        if value.as_object().is_none_or(|fields| fields.len() != count) {
            return Err(ControlCodecError::InvalidJson(serde::de::Error::custom(
                "unexpected fields in configuration request",
            )));
        }
    }
    if let ControlRequest::ApplyAudioDeviceV1(operation) = &request.request {
        operation
            .change
            .selection
            .validate()
            .map_err(|reason| ControlCodecError::InvalidJson(serde::de::Error::custom(reason)))?;
    }
    Ok(request)
}

/// Encode a response as one unwrapped Base64 field.
pub fn encode_response(response: &ControlResponseEnvelope) -> Result<String, ControlCodecError> {
    encode_json(response)
}

/// Decode a response, primarily for clients and protocol tests.
pub fn decode_response(payload: &str) -> Result<ControlResponseEnvelope, ControlCodecError> {
    let response: ControlResponseEnvelope = decode_json(payload)?;
    if let ControlResponse::PreviewVoiceCompletedV3(preview) = &response.response {
        let bytes = decode_bytes(payload)?;
        serde_json::from_slice::<DuplicateFreeJson>(&bytes)
            .map_err(ControlCodecError::InvalidJson)?;
        preview
            .validate()
            .map_err(|message| ControlCodecError::InvalidJson(serde::de::Error::custom(message)))?;
    }
    if let ControlResponse::VoiceParametersExplainedV1(explanation) = &response.response {
        serde_json::from_slice::<DuplicateFreeJson>(&decode_bytes(payload)?)
            .map_err(ControlCodecError::InvalidJson)?;
        explanation
            .result
            .validate()
            .map_err(|message| ControlCodecError::InvalidJson(serde::de::Error::custom(message)))?;
    }
    Ok(response)
}

/// Turn one encoded request into a response without mutating synthesis state.
// Keep the protocol projections explicit at this boundary; bundling them would hide
// which server snapshots are used to construct a response.
#[allow(clippy::too_many_arguments)]
pub fn process_control_request(
    payload: &str,
    server_version: &str,
    inventory_generation: u64,
    preferred_engine_id: &str,
    engines: &[EngineDescriptor],
    engine_runtime: &[EngineRuntimeStatus],
    logical_voices: &mut LogicalVoiceRegistry,
    routing_policy: &mut RoutingPolicyRegistry,
) -> ControlResponseEnvelope {
    process_control_request_with_library(
        payload,
        server_version,
        inventory_generation,
        preferred_engine_id,
        engines,
        engine_runtime,
        logical_voices,
        routing_policy,
        None,
    )
}

/// Development status plumbing. The capability remains unadvertised until
/// disposable native validation and confirmed cleanup are integrated.
#[allow(clippy::too_many_arguments)]
pub fn process_control_request_with_library(
    payload: &str,
    server_version: &str,
    inventory_generation: u64,
    preferred_engine_id: &str,
    engines: &[EngineDescriptor],
    engine_runtime: &[EngineRuntimeStatus],
    logical_voices: &mut LogicalVoiceRegistry,
    routing_policy: &mut RoutingPolicyRegistry,
    voice_library: Option<&crate::voice_library::VoiceLibraryStatus>,
) -> ControlResponseEnvelope {
    process_control_request_with_parameters(
        payload,
        server_version,
        inventory_generation,
        preferred_engine_id,
        engines,
        engine_runtime,
        logical_voices,
        routing_policy,
        voice_library,
        &[],
    )
}

/// Dispatch with connection-owned immutable native metadata. Registration never
/// fetches missing catalogues or performs engine I/O; missing metadata is deferred.
/// The complete native execution capability remains unadvertised.
#[allow(clippy::too_many_arguments)]
pub fn process_control_request_with_parameters(
    payload: &str,
    server_version: &str,
    inventory_generation: u64,
    preferred_engine_id: &str,
    engines: &[EngineDescriptor],
    engine_runtime: &[EngineRuntimeStatus],
    logical_voices: &mut LogicalVoiceRegistry,
    routing_policy: &mut RoutingPolicyRegistry,
    voice_library: Option<&crate::voice_library::VoiceLibraryStatus>,
    parameter_knowledge: &[crate::engine_voice_choices::ParameterKnowledge<'_>],
) -> ControlResponseEnvelope {
    process_control_request_with_configuration(
        payload,
        server_version,
        inventory_generation,
        preferred_engine_id,
        engines,
        engine_runtime,
        logical_voices,
        routing_policy,
        voice_library,
        parameter_knowledge,
        None,
    )
}

/// Read-only configuration acknowledgement from the actual worker startup.
/// This context contains public metadata only, never executable definitions.
#[allow(clippy::too_many_arguments)]
pub fn process_control_request_with_configuration(
    payload: &str,
    server_version: &str,
    inventory_generation: u64,
    preferred_engine_id: &str,
    engines: &[EngineDescriptor],
    engine_runtime: &[EngineRuntimeStatus],
    logical_voices: &mut LogicalVoiceRegistry,
    routing_policy: &mut RoutingPolicyRegistry,
    voice_library: Option<&crate::voice_library::VoiceLibraryStatus>,
    parameter_knowledge: &[crate::engine_voice_choices::ParameterKnowledge<'_>],
    configuration: Option<&crate::engine_configuration::EngineConfigurationStatus>,
) -> ControlResponseEnvelope {
    match decode_request(payload) {
        Ok(request) if request.protocol_version != CONTROL_PROTOCOL_VERSION => error_response(
            Some(request.request_id),
            ControlErrorCode::UnsupportedVersion,
            format!(
                "unsupported control protocol version {}; supported version is {}",
                request.protocol_version, CONTROL_PROTOCOL_VERSION
            ),
        ),
        Ok(request) => match request.request {
            ControlRequest::AudioChannelsV1 | ControlRequest::SetAudioChannelsV1 { .. } => {
                error_response(
                    Some(request.request_id),
                    ControlErrorCode::UnsupportedOperation,
                    "audio-channel selection requires a supporting local worker".into(),
                )
            }
            ControlRequest::AudioDevicesV1
            | ControlRequest::AudioDeviceStatusV1
            | ControlRequest::ApplyAudioDeviceV1(_)
            | ControlRequest::CancelAudioDeviceV1(_) => error_response(
                Some(request.request_id),
                ControlErrorCode::UnsupportedOperation,
                "audio-device selection requires a supporting local worker".into(),
            ),
            ControlRequest::GetPunctuationProfilesV1
            | ControlRequest::SetPunctuationProfileV1 { .. }
            | ControlRequest::HostPreferencesStatusV1
            | ControlRequest::ReloadPunctuationV1(_)
            | ControlRequest::ReloadHostPreferencesV1(_) => error_response(
                Some(request.request_id),
                ControlErrorCode::UnsupportedOperation,
                "punctuation profile operations require a live speech worker".into(),
            ),
            ControlRequest::EngineConfigurationStatusV1 => match configuration {
                Some(status) => ControlResponseEnvelope {
                    protocol_version: CONTROL_PROTOCOL_VERSION,
                    request_id: Some(request.request_id),
                    response: ControlResponse::EngineConfigurationStatusV1(status.clone()),
                },
                None => error_response(
                    Some(request.request_id),
                    ControlErrorCode::UnsupportedOperation,
                    "engine configuration status is unavailable in this context".into(),
                ),
            },
            ControlRequest::VoiceLibraryStatusV1 => match voice_library {
                Some(status) => ControlResponseEnvelope {
                    protocol_version: CONTROL_PROTOCOL_VERSION,
                    request_id: Some(request.request_id),
                    response: ControlResponse::VoiceLibraryStatusV1(status.clone()),
                },
                None => error_response(
                    Some(request.request_id),
                    ControlErrorCode::UnsupportedOperation,
                    "voice-library status is unavailable in this context".to_owned(),
                ),
            },
            ControlRequest::Capabilities => ControlResponseEnvelope {
                protocol_version: CONTROL_PROTOCOL_VERSION,
                request_id: Some(request.request_id),
                response: ControlResponse::Capabilities {
                    server_version: server_version.to_owned(),
                    supported_protocol_versions: vec![CONTROL_PROTOCOL_VERSION],
                    features: vec![
                        "control_v1".to_owned(),
                        "punctuation_profiles_v1".to_owned(),
                        "emacsvox_tx".to_owned(),
                        "engine_inventory".to_owned(),
                        "engine_parameter_catalogue_v1".to_owned(),
                        "engine_voice_parameters_v1".to_owned(),
                        "engine_recovery_probe".to_owned(),
                        "startup_engine_rescan".to_owned(),
                        "exact_voice_preview".to_owned(),
                        "espeak_variants_v1".to_owned(),
                        "voice_chain_preview_v1".to_owned(),
                        "legacy_commands".to_owned(),
                        "logical_voice_registration".to_owned(),
                        "logical_voice_language_routing".to_owned(),
                        "logical_voice_routing".to_owned(),
                        "playback_marker_events_v1".to_owned(),
                        "playback_marker_events_v2".to_owned(),
                        "playback_marker_events_v3".to_owned(),
                        "playback_marker_events_v4".to_owned(),
                        "presentation_timeline_v1".to_owned(),
                        "presentation_timeline_v2".to_owned(),
                        "presentation_timeline_v3".to_owned(),
                        "presentation_timeline_v4".to_owned(),
                        "presentation_timeline_v5".to_owned(),
                        "presentation_timeline_v6".to_owned(),
                        "presentation_tone_v2".to_owned(),
                        "rich_tones_v1".to_owned(),
                        "rich_tones_v2".to_owned(),
                        "presentation_tone_v3".to_owned(),
                        "presentation_timeline_v7".to_owned(),
                        "presentation_timeline_v8".to_owned(),
                        "palette_letter_v1".to_owned(),
                        "voice_choice_tuning_v1".to_owned(),
                        "presentation_tone_v1".to_owned(),
                        "post_synthesis_effects_v1".to_owned(),
                        "preferred_engine".to_owned(),
                        "process_audio_routing".to_owned(),
                        "relative_rate_v1".to_owned(),
                        "runtime_routing_policy".to_owned(),
                        "stable_voice_ids".to_owned(),
                        "text_repertoire_routing_v1".to_owned(),
                        "tracked_playback_completion".to_owned(),
                    ]
                    .into_iter()
                    .chain(voice_library.map(|_| "voice_library_v1".to_owned()))
                    .chain(configuration.map(|_| "engine_configuration_v1".to_owned()))
                    .collect(),
                    deprecated_commands: DEPRECATED_PROTOCOL_COMMANDS
                        .iter()
                        .map(|command| (*command).to_owned())
                        .collect(),
                },
            },
            ControlRequest::Inventory => {
                let projected = routing_policy.project_inventory(engines.to_vec());
                ControlResponseEnvelope {
                    protocol_version: CONTROL_PROTOCOL_VERSION,
                    request_id: Some(request.request_id),
                    response: ControlResponse::Inventory {
                        inventory_generation: routing_policy
                            .inventory_generation(inventory_generation),
                        preferred_engine_id: routing_policy
                            .policy()
                            .preferred_engine_ids
                            .first()
                            .cloned()
                            .unwrap_or_else(|| preferred_engine_id.to_owned()),
                        routing_policy: routing_policy.registration(),
                        engine_runtime: engine_runtime.to_vec(),
                        engines: projected,
                    },
                }
            }
            ControlRequest::RegisterLogicalVoices {
                registry_generation,
                definitions,
                fallback_policy,
            } => match logical_voices.register(
                registry_generation,
                definitions,
                fallback_policy,
                &routing_policy.project_inventory(engines.to_vec()),
            ) {
                Ok(_) => {
                    let projected = routing_policy.project_inventory(engines.to_vec());
                    let effective =
                        routing_policy.effective_fallback_policy(logical_voices.fallback_policy());
                    let registration =
                        logical_voices.resolve_and_store_with_policy(&projected, &effective);
                    ControlResponseEnvelope {
                        protocol_version: CONTROL_PROTOCOL_VERSION,
                        request_id: Some(request.request_id),
                        response: ControlResponse::LogicalVoicesRegistered {
                            inventory_generation: routing_policy
                                .inventory_generation(inventory_generation),
                            registration,
                        },
                    }
                }
                Err(error) => error_response(
                    Some(request.request_id),
                    registry_error_code(&error),
                    error.to_string(),
                ),
            },
            ControlRequest::RegisterLogicalVoicesV3(registration) => native::register(
                request.request_id,
                inventory_generation,
                registration,
                engines,
                parameter_knowledge,
                logical_voices,
                routing_policy,
            ),
            ControlRequest::RegisterLogicalVoicesV2(registration) => {
                let mut candidate = logical_voices.clone();
                let projected = routing_policy.project_inventory(engines.to_vec());
                match candidate.register_v2(
                    registration.registry_generation,
                    registration.definitions,
                    registration.fallback_policy.into(),
                    &projected,
                ) {
                    Ok(_) => {
                        let effective =
                            routing_policy.effective_fallback_policy(candidate.fallback_policy());
                        let resolved =
                            candidate.resolve_and_store_with_policy(&projected, &effective);
                        let response = ControlResponseEnvelope {
                            protocol_version: CONTROL_PROTOCOL_VERSION,
                            request_id: Some(request.request_id),
                            response: ControlResponse::LogicalVoicesRegisteredV2 {
                                registry_generation: candidate.generation(),
                                inventory_generation: routing_policy
                                    .inventory_generation(inventory_generation),
                                definition_count: candidate.registered_definitions().len(),
                                unresolved_logical_voice_ids: resolved
                                    .bindings
                                    .iter()
                                    .filter(|binding| {
                                        matches!(binding, LogicalVoiceBinding::Unresolved { .. })
                                    })
                                    .map(|binding| binding.logical_voice_id().to_owned())
                                    .collect(),
                            },
                        };
                        // Publish only after the complete acknowledgement is encodable.
                        match encode_response(&response) {
                            Ok(_) => {
                                *logical_voices = candidate;
                                response
                            }
                            Err(error) => error_response(
                                Some(request.request_id),
                                error.code(),
                                error.to_string(),
                            ),
                        }
                    }
                    Err(error) => {
                        let code = match &error {
                            ChoiceTuningError::Registry(error) => registry_error_code(error),
                            _ => ControlErrorCode::InvalidConfiguration,
                        };
                        error_response(
                            Some(request.request_id),
                            code,
                            bounded_message(error.to_string()),
                        )
                    }
                }
            }
            ControlRequest::SetRoutingPolicy {
                routing_policy_generation,
                policy,
            } => match routing_policy.register(routing_policy_generation, policy) {
                Ok(registration) => {
                    let projected = routing_policy.project_inventory(engines.to_vec());
                    let effective =
                        routing_policy.effective_fallback_policy(logical_voices.fallback_policy());
                    let logical_registration =
                        logical_voices.resolve_and_store_with_policy(&projected, &effective);
                    ControlResponseEnvelope {
                        protocol_version: CONTROL_PROTOCOL_VERSION,
                        request_id: Some(request.request_id),
                        response: ControlResponse::RoutingPolicyApplied {
                            inventory_generation: routing_policy
                                .inventory_generation(inventory_generation),
                            routing_policy: registration,
                            logical_voices: logical_registration,
                        },
                    }
                }
                Err(error) => error_response(
                    Some(request.request_id),
                    policy_error_code(&error),
                    error.to_string(),
                ),
            },
            ControlRequest::GetEngineParametersV1(_)
            | ControlRequest::ExplainVoiceParametersV1(_)
            | ControlRequest::Preview { .. }
            | ControlRequest::PreviewVoice(_)
            | ControlRequest::PreviewVoiceV2(_)
            | ControlRequest::PreviewVoiceV3(_)
            | ControlRequest::RequestEngineRecoveryProbe { .. } => error_response(
                Some(request.request_id),
                ControlErrorCode::InvalidConfiguration,
                "request requires a live playback server".to_owned(),
            ),
        },
        Err(error) => error_response(
            decode_json::<RequestIdentity>(payload)
                .ok()
                .and_then(|value| value.request_id),
            error.code(),
            bounded_message(error.to_string()),
        ),
    }
}

// Recover only an unambiguous ID. Parsing through Value would keep the last
// duplicate, incorrectly correlating a rejected request with that ID.
#[derive(Deserialize)]
struct RequestIdentity {
    request_id: Option<u64>,
}

fn bounded_message(mut message: String) -> String {
    let mut end = message.len().min(1024);
    while !message.is_char_boundary(end) {
        end -= 1;
    }
    message.truncate(end);
    message
}

fn policy_error_code(error: &RoutingPolicyError) -> ControlErrorCode {
    match error {
        RoutingPolicyError::StaleGeneration { .. } => ControlErrorCode::StaleGeneration,
        RoutingPolicyError::GenerationConflict { .. } => ControlErrorCode::GenerationConflict,
        _ => ControlErrorCode::InvalidConfiguration,
    }
}

fn registry_error_code(error: &LogicalVoiceRegistryError) -> ControlErrorCode {
    match error {
        LogicalVoiceRegistryError::StaleGeneration { .. } => ControlErrorCode::StaleGeneration,
        LogicalVoiceRegistryError::GenerationConflict { .. } => {
            ControlErrorCode::GenerationConflict
        }
        _ => ControlErrorCode::InvalidConfiguration,
    }
}

/// Format a response as one newline-free event record.
pub fn format_control_event(
    response: &ControlResponseEnvelope,
) -> Result<String, ControlCodecError> {
    Ok(format!(
        "{} {}",
        CONTROL_EVENT_PREFIX,
        encode_response(response)?
    ))
}

fn error_response(
    request_id: Option<u64>,
    code: ControlErrorCode,
    message: String,
) -> ControlResponseEnvelope {
    ControlResponseEnvelope {
        protocol_version: CONTROL_PROTOCOL_VERSION,
        request_id,
        response: ControlResponse::Error { code, message },
    }
}

fn encode_json<T: Serialize>(value: &T) -> Result<String, ControlCodecError> {
    let json = serde_json::to_vec(value).map_err(ControlCodecError::InvalidJson)?;
    if json.len() > MAX_CONTROL_PAYLOAD_BYTES {
        return Err(ControlCodecError::PayloadTooLarge);
    }
    Ok(STANDARD.encode(json))
}

fn decode_json<T: DeserializeOwned>(payload: &str) -> Result<T, ControlCodecError> {
    serde_json::from_slice(&decode_bytes(payload)?).map_err(ControlCodecError::InvalidJson)
}

fn decode_bytes(payload: &str) -> Result<Vec<u8>, ControlCodecError> {
    if payload.len() > MAX_CONTROL_ENCODED_BYTES {
        return Err(ControlCodecError::PayloadTooLarge);
    }
    let json = STANDARD
        .decode(payload)
        .map_err(ControlCodecError::InvalidBase64)?;
    if json.len() > MAX_CONTROL_PAYLOAD_BYTES {
        return Err(ControlCodecError::PayloadTooLarge);
    }
    Ok(json)
}

/// Validate duplicate keys recursively without retaining another payload tree.
pub(crate) struct DuplicateFreeJson;

impl<'de> Deserialize<'de> for DuplicateFreeJson {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = DuplicateFreeJson;
            fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
                formatter.write_str("JSON without duplicate object keys")
            }
            fn visit_unit<E: serde::de::Error>(self) -> Result<Self::Value, E> {
                Ok(DuplicateFreeJson)
            }
            fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<Self::Value, E> {
                Ok(DuplicateFreeJson)
            }
            fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<Self::Value, E> {
                Ok(DuplicateFreeJson)
            }
            fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<Self::Value, E> {
                Ok(DuplicateFreeJson)
            }
            fn visit_f64<E: serde::de::Error>(self, _: f64) -> Result<Self::Value, E> {
                Ok(DuplicateFreeJson)
            }
            fn visit_str<E: serde::de::Error>(self, _: &str) -> Result<Self::Value, E> {
                Ok(DuplicateFreeJson)
            }
            fn visit_seq<A: serde::de::SeqAccess<'de>>(
                self,
                mut sequence: A,
            ) -> Result<Self::Value, A::Error> {
                while sequence.next_element::<DuplicateFreeJson>()?.is_some() {}
                Ok(DuplicateFreeJson)
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<Self::Value, A::Error> {
                let mut keys = std::collections::HashSet::new();
                while let Some(key) = map.next_key::<String>()? {
                    if !keys.insert(key) {
                        return Err(serde::de::Error::custom("duplicate object key"));
                    }
                    map.next_value::<DuplicateFreeJson>()?;
                }
                Ok(DuplicateFreeJson)
            }
        }
        deserializer.deserialize_any(Visitor)
    }
}

#[path = "control_native.rs"]
mod native;

#[cfg(test)]
#[path = "control_choice_tests.rs"]
mod choice_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contracts::{
        AcssCapabilities, AudioOutputMode, Availability, CancellationSupport, ConcurrencyModel,
        EngineCapabilities, EngineHealth, LogicalVoiceDefinition, MarkerCapabilities,
        NormalizedAcss, PhysicalVoiceId, VoiceDescriptor, VoiceSelector,
    };
    use crate::logical_voices::LogicalVoiceBinding;
    use crate::VoiceQuality;

    #[test]
    fn audio_channel_requests_are_strict_and_do_not_reinterpret_legacy_routing() {
        let set = r#"{"protocol_version":1,"request_id":1,"type":"set_audio_channels_v1","channel":"left"}"#;
        assert!(decode_request(&STANDARD.encode(set)).is_ok());
        for invalid in [
            set.replace("\"left\"", "\"headphones\""),
            set.replace(
                "\"channel\":\"left\"",
                "\"channel\":\"left\",\"channel\":\"right\"",
            ),
            set.replace(
                "\"channel\":\"left\"",
                "\"channel\":\"left\",\"device\":\"default\"",
            ),
            set.replace(",\"channel\":\"left\"", ""),
        ] {
            assert!(decode_request(&STANDARD.encode(invalid)).is_err());
        }
        let get = r#"{"protocol_version":1,"request_id":2,"type":"audio_channels_v1"}"#;
        assert!(decode_request(&STANDARD.encode(get)).is_ok());
        assert!(decode_request(
            &STANDARD
                .encode(get.replace("\"request_id\":2", "\"request_id\":2,\"channel\":\"left\""))
        )
        .is_err());
    }

    fn voice_preview_fixture() -> serde_json::Value {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../test-fixtures/voice-preview.json")).unwrap();
        fixture["cases"][0]["request"].clone()
    }

    #[test]
    fn complete_preview_wire_examples_round_trip_without_changing_old_preview() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../test-fixtures/voice-preview.json")).unwrap();
        let wire: Vec<_> = include_str!("../../test-fixtures/voice-preview-wire.txt")
            .lines()
            .collect();
        for (index, case) in fixture["cases"].as_array().unwrap().iter().enumerate() {
            let request: ControlRequestEnvelope =
                serde_json::from_value(case["request"].clone()).unwrap();
            assert_eq!(
                decode_request(&encode_request(&request).unwrap()).unwrap(),
                request
            );
            assert_eq!(decode_request(wire[index * 2]).unwrap(), request);
            assert_eq!(
                decode_response(wire[index * 2 + 1]).unwrap(),
                serde_json::from_value::<ControlResponseEnvelope>(
                    case["expected_response"].clone()
                )
                .unwrap()
            );
            let ControlRequest::PreviewVoice(voice) = request.request else {
                panic!("wrong request")
            };
            assert_eq!(
                voice.preferences.len(),
                if case["name"] == "unavailable-primary" {
                    2
                } else {
                    0
                }
            );
            let response: ControlResponseEnvelope =
                serde_json::from_value(case["expected_response"].clone()).unwrap();
            assert_eq!(
                decode_response(&encode_response(&response).unwrap()).unwrap(),
                response
            );
        }
    }

    #[test]
    fn complete_preview_requires_explicit_arrays_and_complete_policy() {
        for key in ["preferences", "disabled_engine_ids", "fallback_policy"] {
            let mut request = voice_preview_fixture();
            request.as_object_mut().unwrap().remove(key);
            assert!(
                serde_json::from_value::<ControlRequestEnvelope>(request).is_err(),
                "{key}"
            );
        }
        for key in [
            "preferred_engines",
            "allow_same_language_on_requested_engine",
            "global_default",
            "fallback_engines",
        ] {
            let mut request = voice_preview_fixture();
            request["fallback_policy"]
                .as_object_mut()
                .unwrap()
                .remove(key);
            assert!(
                serde_json::from_value::<ControlRequestEnvelope>(request).is_err(),
                "{key}"
            );
        }
        for key in ["selector", "unknown"] {
            let mut request = voice_preview_fixture();
            request[key] = serde_json::json!({"kind":"engine_default","engine_id":"dectalk"});
            assert!(
                serde_json::from_value::<ControlRequestEnvelope>(request).is_err(),
                "{key}"
            );
        }
    }

    #[test]
    fn malformed_complete_preview_keeps_request_correlation() {
        let mut request = voice_preview_fixture();
        request.as_object_mut().unwrap().remove("preferences");
        let response = process_without_registry(&encode_json(&request).unwrap(), "test", 0, &[]);
        assert_eq!(response.request_id, Some(41));
        assert!(matches!(
            response.response,
            ControlResponse::Error {
                code: ControlErrorCode::MalformedRequest,
                ..
            }
        ));
    }

    #[test]
    fn parameter_catalogue_wire_is_strict_and_preserves_required_nulls() {
        let fixture: serde_json::Value = serde_json::from_str(include_str!(
            "../../docs/protocol-fixtures/engine-voice-parameters.json"
        ))
        .unwrap();
        let value = &fixture["messages"]["catalogue_request"];
        let request = decode_request(&encode_json(value).unwrap()).unwrap();
        assert_eq!(serde_json::to_value(request).unwrap(), *value);
        for field in ["voice_id", "cursor", "expected_catalogue_revision"] {
            let mut invalid = value.clone();
            invalid.as_object_mut().unwrap().remove(field);
            assert!(
                decode_request(&encode_json(&invalid).unwrap()).is_err(),
                "{field}"
            );
            let reply = process_without_registry(&encode_json(&invalid).unwrap(), "test", 0, &[]);
            assert_eq!(reply.request_id, Some(803));
            assert!(matches!(
                reply.response,
                ControlResponse::Error {
                    code: ControlErrorCode::MalformedRequest,
                    ..
                }
            ));
        }
        let mut invalid = value.clone();
        invalid["native"] = serde_json::Value::Null;
        assert!(decode_request(&encode_json(&invalid).unwrap()).is_err());
        let raw =
            serde_json::to_string(value)
                .unwrap()
                .replacen("{", "{\"engine_id\":\"eloquence\",", 1);
        assert!(decode_request(&STANDARD.encode(raw)).is_err());
        let result: ControlResponseEnvelope =
            serde_json::from_value(fixture["messages"]["catalogue_response"].clone()).unwrap();
        assert_eq!(
            decode_response(&encode_response(&result).unwrap()).unwrap(),
            result
        );
        let caps = process_without_registry(
            &encode_request(&capabilities_request(1, 1)).unwrap(),
            "test",
            0,
            &[],
        );
        let ControlResponse::Capabilities { features, .. } = caps.response else {
            panic!()
        };
        assert!(features
            .iter()
            .any(|f| f == "engine_parameter_catalogue_v1"));
        for feature in [
            "engine_voice_parameters_v1",
            "presentation_timeline_v5",
            "presentation_timeline_v6",
            "presentation_tone_v2",
            "rich_tones_v1",
            "playback_marker_events_v4",
        ] {
            assert!(features.iter().any(|f| f == feature));
        }
    }

    fn capabilities_request(version: u32, request_id: u64) -> ControlRequestEnvelope {
        ControlRequestEnvelope {
            protocol_version: version,
            request_id,
            request: ControlRequest::Capabilities,
        }
    }

    fn process_without_registry(
        payload: &str,
        server_version: &str,
        inventory_generation: u64,
        engines: &[EngineDescriptor],
    ) -> ControlResponseEnvelope {
        process_control_request(
            payload,
            server_version,
            inventory_generation,
            engines.first().map_or("", |engine| engine.id.as_str()),
            engines,
            &[],
            &mut LogicalVoiceRegistry::default(),
            &mut RoutingPolicyRegistry::new(
                engines.first().map_or("", |engine| engine.id.as_str()),
            ),
        )
    }

    fn inventory() -> Vec<EngineDescriptor> {
        vec![EngineDescriptor {
            id: "winrt".to_owned(),
            display_name: "Windows WinRT Speech Synthesis".to_owned(),
            version: None,
            availability: Availability::Available,
            health: EngineHealth::Healthy,
            capabilities: EngineCapabilities {
                acss: AcssCapabilities::default(),
                audio_output: AudioOutputMode::BufferedPcm,
                cancellation: CancellationSupport::PlaybackOnly,
                concurrency: ConcurrencyModel::Serialized,
                markers: MarkerCapabilities::default(),
                language_switching: true,
                text_repertoire: crate::contracts::TextRepertoire::Unicode,
                post_synthesis_dimensions: Vec::new(),
                native_extensions: Vec::new(),
            },
            voices: vec![VoiceDescriptor {
                id: PhysicalVoiceId::new("winrt", "winrt:David"),
                display_name: "David".to_owned(),
                language: Some("en-US".to_owned()),
                gender: None,
                quality: VoiceQuality::Enhanced,
                availability: Availability::Available,
            }],
            espeak_variants: Vec::new(),
            default_voice_id: Some("winrt:David".to_owned()),
        }]
    }

    fn logical_voice(id: &str) -> LogicalVoiceDefinition {
        LogicalVoiceDefinition {
            id: id.to_owned(),
            language: Some("en-US".to_owned()),
            preferences: vec![VoiceSelector::Exact(PhysicalVoiceId::new(
                "winrt",
                "winrt:David",
            ))],
            acss: NormalizedAcss::default(),
            effects: Default::default(),
        }
    }

    fn registration_request(
        request_id: u64,
        registry_generation: u64,
        definitions: Vec<LogicalVoiceDefinition>,
    ) -> ControlRequestEnvelope {
        ControlRequestEnvelope {
            protocol_version: CONTROL_PROTOCOL_VERSION,
            request_id,
            request: ControlRequest::RegisterLogicalVoices {
                registry_generation,
                definitions,
                fallback_policy: FallbackPolicy::default(),
            },
        }
    }

    #[test]
    fn request_round_trip_is_base64_json() {
        let request = capabilities_request(CONTROL_PROTOCOL_VERSION, 42);
        let encoded = encode_request(&request).unwrap();

        assert!(!encoded.contains('\n'));
        assert_eq!(decode_request(&encoded).unwrap(), request);
    }

    #[test]
    fn capabilities_response_preserves_request_id() {
        let encoded = encode_request(&capabilities_request(1, 73)).unwrap();
        let response = process_without_registry(&encoded, "1.3.0", 1, &[]);

        assert_eq!(response.request_id, Some(73));
        assert!(matches!(
            response.response,
            ControlResponse::Capabilities {
                ref server_version,
                ref features,
                ref deprecated_commands,
                ..
            } if server_version == "1.3.0"
                && !features
                    .iter()
                    .any(|feature| feature == "capitalization_presentation_v1")
                && ["voice_choice_tuning_v1", "presentation_timeline_v4", "playback_marker_events_v3"]
                    .iter().all(|required| features.iter().any(|feature| feature == required))
                && features.iter().any(|feature| feature == "emacsvox_tx")
                && features
                    .iter()
                    .any(|feature| feature == "exact_voice_preview")
                && features.iter().any(|feature| feature == "logical_voice_routing")
                && features
                    .iter()
                    .any(|feature| feature == "logical_voice_language_routing")
                && features
                    .iter()
                    .any(|feature| feature == "presentation_timeline_v2")
                && features
                    .iter()
                    .any(|feature| feature == "presentation_timeline_v3")
                && features
                    .iter()
                    .any(|feature| feature == "presentation_tone_v1")
                && features.iter().any(|feature| feature == "relative_rate_v1")
                && features.iter().any(|feature| feature == "runtime_routing_policy")
                && features.iter().any(|feature| feature == "process_audio_routing")
                && features.iter().any(|feature| feature == "engine_recovery_probe")
                && features.iter().any(|feature| feature == "startup_engine_rescan")
                && features
                    .iter()
                    .any(|feature| feature == "playback_marker_events_v1")
                && features
                    .iter()
                    .any(|feature| feature == "tracked_playback_completion")
                && features
                    .iter()
                    .any(|feature| feature == "text_repertoire_routing_v1")
                && deprecated_commands
                    == &DEPRECATED_PROTOCOL_COMMANDS
                        .iter()
                        .map(|command| (*command).to_owned())
                        .collect::<Vec<_>>()
        ));
    }

    #[test]
    fn unsupported_version_returns_structured_error() {
        let encoded = encode_request(&capabilities_request(99, 5)).unwrap();
        let response = process_without_registry(&encoded, "1.3.0", 1, &[]);

        assert_eq!(response.request_id, Some(5));
        assert!(matches!(
            response.response,
            ControlResponse::Error {
                code: ControlErrorCode::UnsupportedVersion,
                ..
            }
        ));
    }

    #[test]
    fn malformed_payload_returns_unowned_error() {
        let response = process_without_registry("not-base64!", "1.3.0", 1, &[]);

        assert_eq!(response.request_id, None);
        assert!(matches!(
            response.response,
            ControlResponse::Error {
                code: ControlErrorCode::MalformedRequest,
                ..
            }
        ));
    }

    #[test]
    fn encoded_payload_is_bounded_before_decoding() {
        let payload = "A".repeat(MAX_CONTROL_ENCODED_BYTES + 1);

        assert!(matches!(
            decode_request(&payload),
            Err(ControlCodecError::PayloadTooLarge)
        ));
    }

    #[test]
    fn logical_voice_json_keeps_engine_and_voice_ids_separate() {
        let definition = LogicalVoiceDefinition {
            id: "source-code".to_owned(),
            language: Some("en-US".to_owned()),
            preferences: vec![VoiceSelector::Exact(PhysicalVoiceId::new(
                "winrt",
                r"winrt:HKEY_LOCAL_MACHINE\Voices\David",
            ))],
            acss: NormalizedAcss::default(),
            effects: Default::default(),
        };

        let json = serde_json::to_value(&definition).unwrap();
        assert_eq!(json["preferences"][0]["kind"], "exact");
        assert_eq!(json["preferences"][0]["engine_id"], "winrt");
        assert_eq!(
            json["preferences"][0]["voice_id"],
            r"winrt:HKEY_LOCAL_MACHINE\Voices\David"
        );
        assert_eq!(
            serde_json::from_value::<LogicalVoiceDefinition>(json).unwrap(),
            definition
        );
    }

    #[test]
    fn preview_request_round_trip_preserves_exact_route_and_unsaved_acss() {
        let request = ControlRequestEnvelope {
            protocol_version: CONTROL_PROTOCOL_VERSION,
            request_id: 88,
            request: ControlRequest::Preview {
                text: "Compare this voice.".to_owned(),
                selector: VoiceSelector::Exact(PhysicalVoiceId::new("winrt", "winrt:David")),
                language: Some("en-US".to_owned()),
                acss: NormalizedAcss {
                    richness: Some(0.4),
                    ..NormalizedAcss::default()
                },
                rate_offset: Some(-4),
                effects: PostSynthesisStyle {
                    reverb: Some(0.4),
                    ..PostSynthesisStyle::default()
                },
            },
        };

        let encoded = encode_request(&request).unwrap();

        assert_eq!(decode_request(&encoded).unwrap(), request);
    }

    #[test]
    fn inventory_response_carries_generation_and_descriptors() {
        let engine = inventory().remove(0);
        let request = ControlRequestEnvelope {
            protocol_version: 1,
            request_id: 91,
            request: ControlRequest::Inventory,
        };
        let encoded = encode_request(&request).unwrap();

        let response =
            process_without_registry(&encoded, "1.3.0", 7, std::slice::from_ref(&engine));

        assert!(matches!(
            response.response,
            ControlResponse::Inventory {
                inventory_generation: 7,
                preferred_engine_id: ref preferred,
                ref engines,
                ..
            } if preferred == "winrt" && engines == &[engine]
        ));
    }

    #[test]
    fn logical_voice_registration_commits_and_reports_resolution() {
        let encoded = encode_request(&registration_request(
            101,
            3,
            vec![logical_voice("source-code")],
        ))
        .unwrap();
        let mut registry = LogicalVoiceRegistry::default();

        let response = process_control_request(
            &encoded,
            "1.3.0",
            7,
            "winrt",
            &inventory(),
            &[],
            &mut registry,
            &mut RoutingPolicyRegistry::new("winrt"),
        );

        assert_eq!(response.request_id, Some(101));
        assert_eq!(registry.generation(), 3);
        assert!(matches!(
            response.response,
            ControlResponse::LogicalVoicesRegistered {
                inventory_generation: 7,
                registration: LogicalVoiceRegistration {
                    registry_generation: 3,
                    ref bindings,
                },
            } if matches!(bindings.as_slice(), [LogicalVoiceBinding::Resolved { .. }])
        ));
    }

    #[test]
    fn routing_policy_applies_atomically_and_re_resolves_logical_voices() {
        let request = ControlRequestEnvelope {
            protocol_version: CONTROL_PROTOCOL_VERSION,
            request_id: 92,
            request: ControlRequest::SetRoutingPolicy {
                routing_policy_generation: 4,
                policy: RoutingPolicy {
                    preferred_engine_ids: vec!["eloquence".to_owned(), "winrt".to_owned()],
                    fallback_engine_ids: vec!["espeak".to_owned()],
                    disabled_engine_ids: vec!["winrt".to_owned()],
                },
            },
        };
        let encoded = encode_request(&request).unwrap();
        let mut logical = LogicalVoiceRegistry::default();
        let mut policy = RoutingPolicyRegistry::new("winrt");

        let response = process_control_request(
            &encoded,
            "1.3.0",
            7,
            "winrt",
            &inventory(),
            &[],
            &mut logical,
            &mut policy,
        );

        assert_eq!(policy.generation(), 4);
        assert_eq!(policy.policy().disabled_engine_ids, ["winrt"]);
        assert!(matches!(
            response.response,
            ControlResponse::RoutingPolicyApplied {
                inventory_generation: 11,
                routing_policy: RoutingPolicyRegistration {
                    routing_policy_generation: 4,
                    ..
                },
                logical_voices: LogicalVoiceRegistration {
                    registry_generation: 0,
                    ..
                },
            }
        ));
    }

    #[test]
    fn inventory_projects_policy_disablement_without_losing_order() {
        let encoded = encode_request(&ControlRequestEnvelope {
            protocol_version: CONTROL_PROTOCOL_VERSION,
            request_id: 93,
            request: ControlRequest::Inventory,
        })
        .unwrap();
        let mut policy = RoutingPolicyRegistry::new("winrt");
        policy
            .register(
                2,
                RoutingPolicy {
                    preferred_engine_ids: vec!["winrt".to_owned()],
                    fallback_engine_ids: vec!["espeak".to_owned()],
                    disabled_engine_ids: vec!["winrt".to_owned()],
                },
            )
            .unwrap();
        let response = process_control_request(
            &encoded,
            "1.3.0",
            7,
            "winrt",
            &inventory(),
            &[],
            &mut LogicalVoiceRegistry::default(),
            &mut policy,
        );

        assert!(matches!(
            response.response,
            ControlResponse::Inventory {
                inventory_generation: 9,
                routing_policy: RoutingPolicyRegistration {
                    policy: RoutingPolicy { ref preferred_engine_ids, ref disabled_engine_ids, .. },
                    ..
                },
                ref engines,
                ..
            } if preferred_engine_ids == &["winrt"]
                && disabled_engine_ids == &["winrt"]
                && matches!(engines[0].availability, Availability::Unavailable { .. })
        ));
    }

    #[test]
    fn stale_registration_returns_a_request_owned_error() {
        let mut registry = LogicalVoiceRegistry::default();
        registry
            .register(
                4,
                vec![logical_voice("source-code")],
                FallbackPolicy::default(),
                &inventory(),
            )
            .unwrap();
        let encoded = encode_request(&registration_request(
            102,
            3,
            vec![logical_voice("annotation")],
        ))
        .unwrap();

        let response = process_control_request(
            &encoded,
            "1.3.0",
            7,
            "winrt",
            &inventory(),
            &[],
            &mut registry,
            &mut RoutingPolicyRegistry::new("winrt"),
        );

        assert_eq!(response.request_id, Some(102));
        assert!(matches!(
            response.response,
            ControlResponse::Error {
                code: ControlErrorCode::StaleGeneration,
                ..
            }
        ));
        assert_eq!(registry.generation(), 4);
    }

    #[test]
    fn invalid_registration_returns_a_configuration_error() {
        let encoded = encode_request(&registration_request(
            103,
            1,
            vec![logical_voice("invalid voice")],
        ))
        .unwrap();
        let mut registry = LogicalVoiceRegistry::default();

        let response = process_control_request(
            &encoded,
            "1.3.0",
            7,
            "winrt",
            &inventory(),
            &[],
            &mut registry,
            &mut RoutingPolicyRegistry::new("winrt"),
        );

        assert!(matches!(
            response.response,
            ControlResponse::Error {
                code: ControlErrorCode::InvalidConfiguration,
                ..
            }
        ));
        assert_eq!(registry.generation(), 0);
        assert!(registry.definitions().is_empty());
    }
}

#[cfg(test)]
mod voice_library_contract_tests {
    use super::*;

    #[test]
    fn accepted_status_examples_match_the_wire_types_and_required_fields() {
        let examples: serde_json::Value = serde_json::from_str(include_str!(
            "../../docs/protocol-fixtures/voice-library-v1.json"
        ))
        .unwrap();
        let request: ControlRequestEnvelope =
            serde_json::from_value(examples["status_request"].clone()).unwrap();
        assert_eq!(request.request, ControlRequest::VoiceLibraryStatusV1);
        assert_eq!(
            decode_request(&encode_request(&request).unwrap()).unwrap(),
            request
        );
        let response: ControlResponseEnvelope =
            serde_json::from_value(examples["status_response"].clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&response).unwrap(),
            examples["status_response"]
        );
        let mut missing = examples["status_response"].clone();
        missing.as_object_mut().unwrap().remove("configuration");
        assert!(serde_json::from_value::<ControlResponseEnvelope>(missing).is_err());
        let duplicate = br#"{"protocol_version":1,"request_id":73,"request_id":74,"type":"voice_library_status_v1"}"#;
        assert!(decode_request(&STANDARD.encode(duplicate)).is_err());
    }
}
