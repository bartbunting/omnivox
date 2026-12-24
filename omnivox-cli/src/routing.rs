//! Batch-local logical voice rerouting after runtime synthesis failures.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use omnivox_tts::contracts::{
    AcssApplication, Availability, EngineDescriptor, EngineHealth, FallbackPolicy,
    LogicalVoiceDefinition, NormalizedAcss, PhysicalVoiceId, PostSynthesisApplication,
    PostSynthesisDimension, PostSynthesisStyle, VoiceSelector,
};
use omnivox_tts::engine_configuration::EngineSelectionPermissions;
use omnivox_tts::engine_registry::EngineRegistry;
use omnivox_tts::logical_voices::LogicalVoiceRegistry;
use omnivox_tts::resolver::language::{LanguageRequest, LanguageStage, MissingLanguage};
use omnivox_tts::resolver::{
    exclude_failed_route, resolve_voice_with_permissions, VoiceResolution,
    MAX_RUNTIME_SYNTHESIS_ATTEMPTS,
};
use omnivox_tts::routing_policy::RoutingPolicyRegistry;
use omnivox_tts::voice_choices::{LayeredVoiceDefinition, RegisteredVoiceDefinition};
use omnivox_tts::{
    AudioBuffer, RequestedAnchor, ResolvedAnchor, SynthesisCancellationToken, SynthesisMarker,
    SynthesisRequest, SynthesisResult, SynthesisStreamCompletion, SynthesisStreamSink,
    SynthesisStreamStart, TtsEngine, TtsError, TtsSettings,
};
use tracing::{debug, info, warn};

use omnivox_tts::health::{EngineAccess, EnginePermit, RuntimeEngineHealth};

#[path = "routing_choice.rs"]
pub(crate) mod choice;
#[path = "routing_native.rs"]
mod native;
#[path = "routing_script.rs"]
pub(crate) mod script;
use omnivox_tts::engine_voice_choices::EngineLayeredVoiceDefinition;

/// Maximum synthesis attempts for one routed chunk, including the first try.
const IMPLICIT_LEGACY_VOICE_ID: &str = "__omnivox_internal_legacy__";

/// Immutable registration state plus a batch-local mutable inventory.
#[derive(Clone)]
pub struct LogicalVoiceRoutingSnapshot {
    definitions: Vec<LogicalVoiceDefinition>,
    registry_generation: u64,
    layered_definitions: Vec<LayeredVoiceDefinition>,
    engine_definitions: Vec<EngineLayeredVoiceDefinition>,
    pub(crate) parameter_catalogues: Vec<Arc<omnivox_tts::native_parameters::ParameterCatalogue>>,
    // A private one-selector resolution view, mapped back into the full draft.
    preview_choice_index: Option<usize>,
    fallback_policy: FallbackPolicy,
    inventory: Vec<EngineDescriptor>,
    disabled_engine_ids: Vec<String>,
    engine_permissions: EngineSelectionPermissions,
    language: Option<DispatchLanguage>,
}

#[derive(Clone)]
struct DispatchLanguage {
    request: LanguageRequest,
    dispatch_id: u64,
    reported_usual: std::cell::Cell<bool>,
    reported_pause: std::cell::Cell<bool>,
}

impl DispatchLanguage {
    fn notice(&self, mode: MissingLanguage) {
        let (name, reported) = match mode {
            MissingLanguage::Usual => ("usual", &self.reported_usual),
            MissingLanguage::Pause => ("pause", &self.reported_pause),
        };
        if !reported.replace(true) {
            crate::server::write_stdout_record(
                &format!(
                    "__EMACSVOX_LANGUAGE__ {} {} {}",
                    self.dispatch_id, self.request.requested, name
                ),
                "language fallback",
            );
        }
    }
}

impl LogicalVoiceRoutingSnapshot {
    pub(crate) fn set_language(&mut self, request: LanguageRequest, dispatch_id: u64) {
        self.language = Some(DispatchLanguage {
            request,
            dispatch_id,
            reported_usual: false.into(),
            reported_pause: false.into(),
        });
    }

    pub(crate) fn has_language(&self) -> bool {
        self.language.is_some()
    }

    pub(crate) fn with_parameter_catalogues(
        mut self,
        catalogues: Vec<Arc<omnivox_tts::native_parameters::ParameterCatalogue>>,
    ) -> Self {
        self.parameter_catalogues = catalogues;
        self
    }
    pub(crate) fn has_native_definition(&self, id: &str) -> bool {
        self.engine_definitions.iter().any(|voice| voice.id == id)
    }
    pub(crate) fn registry_generation(&self) -> u64 {
        self.registry_generation
    }

    pub(crate) fn has_layered_definition(&self, id: &str) -> bool {
        self.layered_definitions.iter().any(|voice| voice.id == id)
            || self.engine_definitions.iter().any(|native| native.id == id)
    }

    #[cfg(test)]
    pub fn capture(
        logical_voices: &LogicalVoiceRegistry,
        engine_registry: &EngineRegistry,
    ) -> Self {
        Self {
            language: None,
            engine_permissions: engine_registry.selection_permissions().clone(),
            definitions: logical_voices.definitions().to_vec(),
            registry_generation: logical_voices.generation(),
            layered_definitions: layered_definitions(logical_voices),
            engine_definitions: engine_definitions(logical_voices),
            parameter_catalogues: Vec::new(),
            preview_choice_index: None,
            fallback_policy: logical_voices.fallback_policy().clone(),
            inventory: engine_registry.inventory(),
            disabled_engine_ids: Vec::new(),
        }
    }

    pub fn capture_with_policy(
        logical_voices: &LogicalVoiceRegistry,
        engine_registry: &EngineRegistry,
        routing_policy: &RoutingPolicyRegistry,
    ) -> Self {
        Self {
            language: None,
            engine_permissions: engine_registry.selection_permissions().clone(),
            definitions: logical_voices.definitions().to_vec(),
            registry_generation: logical_voices.generation(),
            layered_definitions: layered_definitions(logical_voices),
            engine_definitions: engine_definitions(logical_voices),
            parameter_catalogues: Vec::new(),
            preview_choice_index: None,
            fallback_policy: routing_policy
                .effective_fallback_policy(logical_voices.fallback_policy()),
            inventory: routing_policy.project_inventory(engine_registry.inventory()),
            disabled_engine_ids: routing_policy.policy().disabled_engine_ids.clone(),
        }
    }

    /// Preview retains its private empty fallback policy but honors explicit
    /// administrative engine disablement.
    pub fn capture_preview(
        logical_voices: &LogicalVoiceRegistry,
        engine_registry: &EngineRegistry,
        routing_policy: &RoutingPolicyRegistry,
    ) -> Self {
        Self {
            language: None,
            engine_permissions: engine_registry.selection_permissions().clone(),
            definitions: logical_voices.definitions().to_vec(),
            registry_generation: logical_voices.generation(),
            layered_definitions: layered_definitions(logical_voices),
            engine_definitions: engine_definitions(logical_voices),
            parameter_catalogues: Vec::new(),
            preview_choice_index: None,
            fallback_policy: logical_voices.fallback_policy().clone(),
            inventory: routing_policy.project_inventory(engine_registry.inventory()),
            disabled_engine_ids: routing_policy.policy().disabled_engine_ids.clone(),
        }
    }

    /// Capture a complete draft's private policy without replacing live routing.
    pub fn capture_voice_preview(
        logical_voices: &LogicalVoiceRegistry,
        engine_registry: &EngineRegistry,
        disabled_engine_ids: Vec<String>,
    ) -> Self {
        let mut snapshot = Self {
            language: None,
            engine_permissions: engine_registry.selection_permissions().clone(),
            definitions: logical_voices.definitions().to_vec(),
            registry_generation: logical_voices.generation(),
            layered_definitions: layered_definitions(logical_voices),
            engine_definitions: engine_definitions(logical_voices),
            parameter_catalogues: Vec::new(),
            preview_choice_index: None,
            fallback_policy: logical_voices.fallback_policy().clone(),
            inventory: Vec::new(),
            disabled_engine_ids,
        };
        snapshot.replace_inventory(engine_registry.inventory());
        snapshot
    }

    /// Restrict a validated private draft without renumbering its authoritative
    /// choices. Only the resolver projection changes; no policy substitute remains.
    pub(crate) fn restrict_preview_to_choice(&mut self, index: usize) -> Result<(), String> {
        if self.definitions.len() != 1 {
            return Err("individual preview requires one private layered draft".to_owned());
        }
        let selector = match (
            self.layered_definitions.as_slice(),
            self.engine_definitions.as_slice(),
        ) {
            ([definition], []) => definition.choices.get(index).map(|c| c.selector.clone()),
            ([], [definition]) => definition.choices.get(index).map(|c| c.selector.clone()),
            _ => return Err("individual preview requires one private layered draft".to_owned()),
        }
        .ok_or("preview choice index is absent from the draft")?;
        self.definitions[0].preferences = vec![selector];
        self.preview_choice_index = Some(index);
        self.fallback_policy = FallbackPolicy::default();
        Ok(())
    }

    /// Replace the dispatch-time inventory with the worker's current runtime
    /// view before resolving any logical voice in this batch.
    pub fn replace_inventory(&mut self, inventory: Vec<EngineDescriptor>) {
        self.inventory = inventory
            .into_iter()
            .map(|mut descriptor| {
                if self.disabled_engine_ids.contains(&descriptor.id) {
                    descriptor.availability = Availability::Unavailable {
                        reason: "disabled by runtime routing policy".to_owned(),
                    };
                }
                descriptor
            })
            .collect();
    }

    /// Estimate the owned heap payload retained while this routing snapshot is
    /// waiting in the synthesis queue. The work queue also applies an item
    /// limit, so fixed-size request fields do not need separate accounting.
    pub fn queued_payload_bytes(&self) -> usize {
        let definitions = self
            .definitions
            .iter()
            .map(logical_voice_definition_payload_bytes)
            .fold(
                self.definitions
                    .len()
                    .saturating_mul(std::mem::size_of::<LogicalVoiceDefinition>()),
                usize::saturating_add,
            );
        let inventory = self
            .inventory
            .iter()
            .map(engine_descriptor_payload_bytes)
            .fold(
                self.inventory
                    .len()
                    .saturating_mul(std::mem::size_of::<EngineDescriptor>()),
                usize::saturating_add,
            );
        definitions
            .saturating_add(
                self.parameter_catalogues
                    .iter()
                    .map(|c| {
                        serde_json::to_vec(c.as_ref())
                            .map_or(usize::MAX, |v| v.len())
                            .saturating_add(
                                c.parameters
                                    .len()
                                    .saturating_mul(std::mem::size_of::<
                                        omnivox_tts::native_parameters::ParameterDescriptor,
                                    >()),
                            )
                    })
                    .fold(0usize, usize::saturating_add),
            )
            .saturating_add(
                self.layered_definitions
                    .iter()
                    .map(layered_definition_payload_bytes)
                    .fold(0usize, usize::saturating_add),
            )
            .saturating_add(
                self.engine_definitions
                    .iter()
                    .map(native::definition_payload_bytes)
                    .fold(0usize, usize::saturating_add),
            )
            .saturating_add(fallback_policy_payload_bytes(&self.fallback_policy))
            .saturating_add(inventory)
            .saturating_add(string_vec_payload_bytes(&self.disabled_engine_ids))
            .saturating_add(self.engine_permissions.retained_bytes())
    }

    /// Return the first currently usable engine in global preferred/fallback
    /// order, or DEFAULT when none of those engines is usable.
    pub fn preferred_legacy_engine(
        &self,
        engine_registry: &EngineRegistry,
        default: &Arc<dyn TtsEngine>,
    ) -> Arc<dyn TtsEngine> {
        preferred_legacy_target(&self.fallback_policy, &self.inventory, engine_registry)
            .map(|(_, engine)| engine)
            .unwrap_or_else(|| Arc::clone(default))
    }

    /// Retain the complete shared effect request until the actual engine is known.
    pub fn requested_effects(&self, logical_voice_id: &str) -> Option<PostSynthesisStyle> {
        self.definitions
            .iter()
            .find(|definition| definition.id == logical_voice_id)
            .map(|definition| definition.effects.clone())
    }

    pub fn initial_route(
        &self,
        logical_voice_id: &str,
        engine_registry: &EngineRegistry,
    ) -> Result<LogicalRoute, String> {
        if self
            .engine_definitions
            .iter()
            .any(|d| d.id == logical_voice_id)
        {
            return Err("engine-layered voices require native routing support".into());
        }
        self.resolve_current(logical_voice_id, engine_registry)
    }

    /// Resolve an admitted engine-layered timeline or private-preview choice.
    pub(crate) fn initial_native_route(
        &self,
        logical_voice_id: &str,
        engine_registry: &EngineRegistry,
    ) -> Result<LogicalRoute, String> {
        if !self
            .engine_definitions
            .iter()
            .any(|d| d.id == logical_voice_id)
        {
            return Err("native request has no admitted engine-layered definition".into());
        }
        self.resolve_current(logical_voice_id, engine_registry)
    }

    /// Route engine-local legacy state through the normal runtime fallback path.
    pub fn initial_legacy_route(
        &mut self,
        requested_voice: PhysicalVoiceId,
        engine_registry: &EngineRegistry,
    ) -> Result<LogicalRoute, String> {
        self.definitions
            .retain(|definition| definition.id != IMPLICIT_LEGACY_VOICE_ID);
        self.definitions.push(LogicalVoiceDefinition {
            id: IMPLICIT_LEGACY_VOICE_ID.to_owned(),
            language: None,
            preferences: vec![VoiceSelector::Exact(requested_voice)],
            acss: NormalizedAcss::default(),
            effects: PostSynthesisStyle::default(),
        });
        let mut route = self.resolve_current(IMPLICIT_LEGACY_VOICE_ID, engine_registry)?;
        route.reported_logical_voice_id = None;
        Ok(route)
    }

    /// Exclude the failed runtime target locally and resolve the same logical
    /// voice again. Invalid settings are not route failures and are not retried.
    pub fn reroute_after_failure(
        &mut self,
        route: &LogicalRoute,
        error: &TtsError,
        engine_registry: &EngineRegistry,
        text: Option<&str>,
    ) -> RuntimeReroute {
        if !exclude_failed_route(&mut self.inventory, &route.realized, error) {
            return RuntimeReroute::NotRetryable;
        }
        match self.resolve_current_with_text(&route.logical_voice_id, text, engine_registry) {
            Ok(mut retry) if retry.realized != route.realized => {
                retry.reported_logical_voice_id = route.reported_logical_voice_id.clone();
                RuntimeReroute::Retry(Box::new(retry))
            }
            Ok(_) => RuntimeReroute::Exhausted(format!(
                "logical voice {} resolved back to its failed runtime target",
                route.logical_voice_id
            )),
            Err(error) => RuntimeReroute::Exhausted(error),
        }
    }

    /// Resolve a route whose documented input repertoire can preserve TEXT.
    ///
    /// This is deliberately batch-local and does not mark an otherwise healthy
    /// engine failed.  A later compatible chunk can therefore return to the
    /// preferred route.
    fn route_for_text(
        &self,
        route: &LogicalRoute,
        text: &str,
        engine_registry: &EngineRegistry,
    ) -> Result<LogicalRoute, String> {
        let current_incompatibility = self.text_incompatibility(route, text);

        let mut resolved = self
            .resolve_current_with_text(&route.logical_voice_id, Some(text), engine_registry)
            .map_err(|error| match current_incompatibility {
                Some((utf8_offset, character)) => format!(
                    "{error}; current engine {} cannot encode U+{:04X} at UTF-8 byte offset {}",
                    route.realized.engine_id,
                    u32::from(character),
                    utf8_offset
                ),
                None => error,
            })?;
        resolved.reported_logical_voice_id = route.reported_logical_voice_id.clone();
        Ok(resolved)
    }

    fn text_incompatibility(&self, route: &LogicalRoute, text: &str) -> Option<(usize, char)> {
        self.inventory
            .iter()
            .find(|descriptor| descriptor.id == route.realized.engine_id)
            .and_then(|descriptor| {
                descriptor
                    .capabilities
                    .text_repertoire
                    .first_unsupported(text)
            })
    }

    fn resolve_current(
        &self,
        logical_voice_id: &str,
        engine_registry: &EngineRegistry,
    ) -> Result<LogicalRoute, String> {
        self.resolve_current_with_text(logical_voice_id, None, engine_registry)
    }

    fn resolve_current_with_text(
        &self,
        logical_voice_id: &str,
        text: Option<&str>,
        engine_registry: &EngineRegistry,
    ) -> Result<LogicalRoute, String> {
        let definition = self
            .definitions
            .iter()
            .find(|definition| definition.id == logical_voice_id)
            .ok_or_else(|| {
                format!("logical voice {logical_voice_id} no longer has a definition")
            })?;
        let resolution = if let Some(language) = &self.language {
            let (resolution, stage) = language
                .request
                .resolve(
                    &self.inventory,
                    definition,
                    &self.fallback_policy,
                    text,
                    &self.engine_permissions,
                    matches!(logical_voice_id, "default" | IMPLICIT_LEGACY_VOICE_ID),
                )
                .map_err(|error| {
                    language.notice(MissingLanguage::Pause);
                    error.to_string()
                })?;
            if text.is_some() {
                if stage == LanguageStage::Usual {
                    language.notice(MissingLanguage::Usual);
                }
                debug!(requested = %language.request.requested, ?stage,
                    matched = ?self.inventory.iter().find(|e| e.id == resolution.realized.engine_id)
                        .and_then(|e| e.voice(&resolution.realized.voice_id)).and_then(|v| v.language),
                    "Resolved reading language");
            }
            resolution
        } else {
            let mut resolution = resolve_voice_with_permissions(
                &self.inventory,
                definition,
                &self.fallback_policy,
                text,
                &self.engine_permissions,
            )
            .map_err(|error| error.to_string())?;
            if let Some(text) = text {
                self.prefer_script_voice(&mut resolution, text);
            }
            resolution
        };
        let resolution = omnivox_tts::voice_preview_v2::qualify_preview_resolution(
            resolution,
            self.preview_choice_index,
        )?;
        route_from_resolution(resolution, definition, &self.inventory, engine_registry)
    }
}

fn engine_definitions(registry: &LogicalVoiceRegistry) -> Vec<EngineLayeredVoiceDefinition> {
    registry
        .registered_definitions()
        .iter()
        .filter_map(|definition| match definition {
            RegisteredVoiceDefinition::EngineLayered(v) => Some(v.clone()),
            _ => None,
        })
        .collect()
}

fn layered_definitions(registry: &LogicalVoiceRegistry) -> Vec<LayeredVoiceDefinition> {
    registry
        .registered_definitions()
        .iter()
        .filter_map(|definition| match definition {
            RegisteredVoiceDefinition::Layered(definition) => Some(definition.clone()),
            RegisteredVoiceDefinition::Legacy(_) | RegisteredVoiceDefinition::EngineLayered(_) => {
                None
            }
        })
        .collect()
}

fn layered_definition_payload_bytes(definition: &LayeredVoiceDefinition) -> usize {
    let choices = definition
        .choices
        .iter()
        .map(|choice| {
            std::mem::size_of::<omnivox_tts::voice_choices::VoiceChoice>()
                .saturating_add(choice.id.len())
                .saturating_add(voice_selector_payload_bytes(&choice.selector))
        })
        .fold(0usize, usize::saturating_add);
    std::mem::size_of::<LayeredVoiceDefinition>()
        .saturating_add(definition.id.len())
        .saturating_add(definition.language.as_ref().map_or(0, String::len))
        .saturating_add(choices)
}

fn logical_voice_definition_payload_bytes(definition: &LogicalVoiceDefinition) -> usize {
    definition
        .id
        .len()
        .saturating_add(definition.language.as_ref().map_or(0, String::len))
        .saturating_add(
            definition
                .preferences
                .len()
                .saturating_mul(std::mem::size_of::<VoiceSelector>()),
        )
        .saturating_add(
            definition
                .preferences
                .iter()
                .map(voice_selector_payload_bytes)
                .fold(0usize, usize::saturating_add),
        )
}

fn fallback_policy_payload_bytes(policy: &FallbackPolicy) -> usize {
    string_vec_payload_bytes(&policy.preferred_engines)
        .saturating_add(string_vec_payload_bytes(&policy.fallback_engines))
        .saturating_add(
            policy
                .global_default
                .as_ref()
                .map_or(0, voice_selector_payload_bytes),
        )
}

fn voice_selector_payload_bytes(selector: &VoiceSelector) -> usize {
    match selector {
        VoiceSelector::Exact(id) => id.engine_id.len().saturating_add(id.voice_id.len()),
        VoiceSelector::EngineDefault { engine_id } => engine_id.len(),
        VoiceSelector::Properties {
            engine_id,
            language,
            ..
        } => engine_id
            .as_ref()
            .map_or(0, String::len)
            .saturating_add(language.as_ref().map_or(0, String::len)),
    }
}

fn engine_descriptor_payload_bytes(descriptor: &EngineDescriptor) -> usize {
    let voices = descriptor
        .voices
        .iter()
        .map(|voice| {
            voice
                .id
                .engine_id
                .len()
                .saturating_add(voice.id.voice_id.len())
                .saturating_add(voice.display_name.len())
                .saturating_add(voice.language.as_ref().map_or(0, String::len))
                .saturating_add(availability_payload_bytes(&voice.availability))
        })
        .fold(
            std::mem::size_of_val(descriptor.voices.as_slice()),
            usize::saturating_add,
        );
    descriptor
        .id
        .len()
        .saturating_add(descriptor.display_name.len())
        .saturating_add(descriptor.version.as_ref().map_or(0, String::len))
        .saturating_add(availability_payload_bytes(&descriptor.availability))
        .saturating_add(engine_health_payload_bytes(&descriptor.health))
        .saturating_add(std::mem::size_of_val(descriptor.espeak_variants.as_slice()))
        .saturating_add(
            descriptor
                .espeak_variants
                .iter()
                .map(|v| v.id.len().saturating_add(v.display_name.len()))
                .fold(0usize, usize::saturating_add),
        )
        .saturating_add(
            descriptor
                .capabilities
                .post_synthesis_dimensions
                .len()
                .saturating_mul(std::mem::size_of::<PostSynthesisDimension>()),
        )
        .saturating_add(
            descriptor
                .capabilities
                .native_extensions
                .iter()
                .map(|extension| {
                    extension
                        .id
                        .len()
                        .saturating_add(extension.description.len())
                })
                .fold(
                    std::mem::size_of_val(descriptor.capabilities.native_extensions.as_slice()),
                    usize::saturating_add,
                ),
        )
        .saturating_add(voices)
        .saturating_add(descriptor.default_voice_id.as_ref().map_or(0, String::len))
}

fn availability_payload_bytes(availability: &Availability) -> usize {
    match availability {
        Availability::Available => 0,
        Availability::Unavailable { reason } => reason.len(),
    }
}

fn engine_health_payload_bytes(health: &EngineHealth) -> usize {
    match health {
        EngineHealth::Healthy => 0,
        EngineHealth::Degraded { reason } | EngineHealth::Failed { reason } => reason.len(),
    }
}

fn string_vec_payload_bytes(values: &[String]) -> usize {
    values.iter().map(String::len).fold(
        values.len().saturating_mul(std::mem::size_of::<String>()),
        usize::saturating_add,
    )
}

fn preferred_legacy_target<'a>(
    policy: &FallbackPolicy,
    inventory: &'a [EngineDescriptor],
    registry: &EngineRegistry,
) -> Option<(&'a EngineDescriptor, Arc<dyn TtsEngine>)> {
    policy
        .preferred_engines
        .iter()
        .chain(&policy.fallback_engines)
        .find_map(|id| {
            let descriptor = inventory
                .iter()
                .find(|d| d.id == *id && d.can_synthesize())?;
            Some((descriptor, registry.engine(id)?))
        })
}

/// Check an explicit macOS selection against the cached inventory before
/// replacing the legacy state. Other engines retain their existing selectors.
pub(crate) fn accepts_legacy_voice(
    requested: &str,
    retained: &str,
    startup_engine_id: &str,
    registry: &EngineRegistry,
    health: &RuntimeEngineHealth,
    routing: &RoutingPolicyRegistry,
    fallback: &FallbackPolicy,
) -> bool {
    if registry.engine("macos").is_none() {
        return true;
    }
    let inventory = routing.project_inventory(health.registry_snapshot(registry).engines);
    let policy = routing.effective_fallback_policy(fallback);
    let active = preferred_legacy_target(&policy, &inventory, registry)
        .map(|(descriptor, _)| descriptor)
        .or_else(|| inventory.iter().find(|d| d.id == startup_engine_id));
    active.is_none_or(|d| d.id != "macos" || checked_macos_voice(d, requested, retained).is_some())
}

fn matching_legacy_voice(descriptor: &EngineDescriptor, requested: &str) -> Option<String> {
    if let Some(voice) = descriptor
        .voice(requested)
        .filter(|v| v.availability.is_available())
    {
        return Some(voice.id.voice_id);
    }
    let engine_prefix = format!("{}:", descriptor.id);
    let requested_without_prefix = requested.strip_prefix(&engine_prefix);
    let exact = descriptor
        .voices
        .iter()
        .filter(|voice| matches!(&voice.availability, Availability::Available))
        .find(|voice| {
            voice.id.voice_id == requested
                || voice
                    .id
                    .voice_id
                    .strip_prefix(&engine_prefix)
                    .is_some_and(|voice_id| voice_id == requested)
                || requested_without_prefix.is_some_and(|requested| requested == voice.id.voice_id)
        });
    // Native macOS also accepts the legacy language:name spelling.
    let macos_name = requested
        .split_once(':')
        .filter(|_| descriptor.id == "macos");
    exact
        .or_else(|| {
            descriptor
                .voices
                .iter()
                .filter(|voice| matches!(&voice.availability, Availability::Available))
                .find(|voice| {
                    voice.display_name == requested
                        || macos_name.is_some_and(|(language, name)| {
                            voice.display_name == name
                                && voice.language.as_deref() == Some(language)
                        })
                        || voice
                            .language
                            .as_deref()
                            .is_some_and(|language| language.eq_ignore_ascii_case(requested))
                })
        })
        .map(|voice| voice.id.voice_id.clone())
}

/// Legacy state can outlive a change of engine. Fall back to the selected
/// engine's default when a selector inherited from another engine is unusable.
pub(crate) fn legacy_voice_for_engine(engine: &dyn TtsEngine, requested: &str) -> String {
    legacy_voice_or_default(engine.descriptor(), requested)
}

fn checked_macos_voice(
    descriptor: &EngineDescriptor,
    requested: &str,
    retained: &str,
) -> Option<String> {
    let found = matching_legacy_voice(descriptor, requested);
    if found.is_none() {
        warn!(
            requested_voice = ?requested, engine_id = %descriptor.id, retained_selector = ?retained,
            "Legacy voice unavailable on the active engine. Keeping current voice."
        );
    }
    found
}

pub(crate) fn inline_legacy_voice(
    engine: &dyn TtsEngine,
    requested: &str,
    retained: &str,
) -> Option<String> {
    let descriptor = engine.descriptor();
    if descriptor.id == "macos" {
        checked_macos_voice(&descriptor, requested, retained)
    } else {
        Some(legacy_voice_or_default(descriptor, requested))
    }
}

fn legacy_voice_or_default(descriptor: EngineDescriptor, requested: &str) -> String {
    let selected = matching_legacy_voice(&descriptor, requested)
        .or_else(|| {
            descriptor
                .default_voice_id
                .filter(|voice| !voice.is_empty())
        })
        .unwrap_or_else(|| requested.to_owned());
    if selected != requested {
        debug!(
            "Legacy voice selector {:?} resolved to engine {} voice {:?}",
            requested, descriptor.id, selected
        );
    }
    selected
}

/// Physical route selected for one logical voice within a dispatched batch.
pub struct LogicalRoute {
    pub resolution: VoiceResolution,
    pub logical_voice_id: String,
    pub reported_logical_voice_id: Option<String>,
    pub engine: Arc<dyn TtsEngine>,
    pub realized: PhysicalVoiceId,
    pub acss: AcssApplication,
    pub effects: PostSynthesisApplication,
}

pub enum RuntimeReroute {
    Retry(Box<LogicalRoute>),
    NotRetryable,
    Exhausted(String),
}

pub enum RuntimeSynthesisOutcome {
    Ready(Box<SynthesisResult>),
    Cancelled,
    Failed,
    Exhausted,
}

pub enum RuntimeProgressiveSynthesisOutcome {
    Streamed(SynthesisStreamCompletion),
    Buffered(Box<SynthesisResult>),
    Cancelled,
    Failed,
    Exhausted,
}

struct RoutedAttemptStreamSink<'a> {
    inner: &'a mut dyn choice::RoutedPlaybackSink,
    prepared: choice::PreparedVoiceAttempt,
    validate_identity: bool,
    native_receipt: Option<&'a native::ReceiptState<'a>>,
    native_accepted_frames: u64,
    pending_start: Option<SynthesisStreamStart>,
    pending_markers: Vec<(Vec<SynthesisMarker>, Vec<ResolvedAnchor>)>,
    output_committed: bool,
    audio_accepted: bool,
    output_failed: bool,
}

impl RoutedAttemptStreamSink<'_> {
    fn check_native_receipt(&mut self) -> Result<(), TtsError> {
        if let Some(receipt) = self.native_receipt {
            receipt.check_and_attach(&mut self.prepared.native_application)?;
        }
        Ok(())
    }

    fn commit_preamble(&mut self) -> Result<(), TtsError> {
        self.check_native_receipt()?;
        if self.output_committed {
            return Ok(());
        }
        let start = self.pending_start.take().ok_or_else(|| {
            TtsError::SynthesisFailed(
                "progressive engine emitted output without stream metadata".to_owned(),
            )
        })?;
        self.output_committed = true;
        self.inner
            .start_attempt(&self.prepared, start)
            .inspect_err(|_| self.output_failed = true)?;
        for (markers, anchors) in self.pending_markers.drain(..) {
            self.inner
                .markers(markers, anchors)
                .inspect_err(|_| self.output_failed = true)?;
        }
        Ok(())
    }
}

impl SynthesisStreamSink for RoutedAttemptStreamSink<'_> {
    fn start(&mut self, mut start: SynthesisStreamStart) -> Result<(), TtsError> {
        self.check_native_receipt()?;
        if self.pending_start.is_some() || self.output_committed {
            return Err(TtsError::SynthesisFailed(
                "progressive engine emitted stream metadata more than once".to_owned(),
            ));
        }
        if self.validate_identity
            && (start.engine_id != self.prepared.resolution.realized.engine_id
                || start.actual_voice.as_ref() != Some(&self.prepared.resolution.realized))
        {
            return Err(TtsError::SynthesisFailed(
                "stream metadata does not match the exact prepared voice".to_owned(),
            ));
        }
        start.degraded_acss = self.prepared.acss.omitted.clone();
        self.pending_start = Some(start);
        Ok(())
    }

    fn audio(&mut self, audio: AudioBuffer) -> Result<(), TtsError> {
        self.check_native_receipt()?;
        if self.native_receipt.is_some() && audio.is_empty() {
            if self.pending_start.is_none() && !self.output_committed {
                return Err(TtsError::SynthesisFailed(
                    "native audio preceded stream metadata".into(),
                ));
            }
            return Ok(());
        }
        let frames = audio.frame_count() as u64;
        self.commit_preamble()?;
        self.inner
            .audio(audio)
            .inspect_err(|_| self.output_failed = true)?;
        self.audio_accepted = true;
        if self.native_receipt.is_some() {
            self.native_accepted_frames = self
                .native_accepted_frames
                .checked_add(frames)
                .ok_or_else(|| TtsError::SynthesisFailed("native frame count overflow".into()))?;
        }
        Ok(())
    }

    fn markers(
        &mut self,
        markers: Vec<SynthesisMarker>,
        anchors: Vec<ResolvedAnchor>,
    ) -> Result<(), TtsError> {
        self.check_native_receipt()?;
        if self.output_committed {
            self.inner
                .markers(markers, anchors)
                .inspect_err(|_| self.output_failed = true)
        } else if self.pending_start.is_none() {
            Err(TtsError::SynthesisFailed(
                "progressive engine emitted markers before stream metadata".to_owned(),
            ))
        } else {
            self.pending_markers.push((markers, anchors));
            Ok(())
        }
    }
}

/// Synthesize one chunk, re-resolving the logical voice after retryable
/// failures. Every attempt speaks the identical text and checks cancellation
/// both before and after the synchronous engine call.
#[allow(clippy::too_many_arguments)]
#[cfg(test)]
pub fn synthesize_with_runtime_fallback(
    chunk: &str,
    settings: &TtsSettings,
    route: &mut LogicalRoute,
    routing: &mut LogicalVoiceRoutingSnapshot,
    engine_registry: &EngineRegistry,
    runtime_health: &RuntimeEngineHealth,
    generation: u64,
    generation_counter: &AtomicU64,
    cancellation: Option<&SynthesisCancellationToken>,
) -> RuntimeSynthesisOutcome {
    synthesize_with_runtime_fallback_anchored(
        chunk,
        &[],
        settings,
        route,
        routing,
        engine_registry,
        runtime_health,
        generation,
        generation_counter,
        cancellation,
    )
}

/// Routed synthesis retaining identical requested anchors across every retry.
#[allow(clippy::too_many_arguments)]
pub fn synthesize_with_runtime_fallback_anchored(
    chunk: &str,
    anchors: &[RequestedAnchor],
    settings: &TtsSettings,
    route: &mut LogicalRoute,
    routing: &mut LogicalVoiceRoutingSnapshot,
    engine_registry: &EngineRegistry,
    runtime_health: &RuntimeEngineHealth,
    generation: u64,
    generation_counter: &AtomicU64,
    cancellation: Option<&SynthesisCancellationToken>,
) -> RuntimeSynthesisOutcome {
    synthesize_with_runtime_fallback_anchored_inner(
        chunk,
        anchors,
        settings,
        None,
        route,
        routing,
        engine_registry,
        runtime_health,
        generation,
        generation_counter,
        cancellation,
    )
}

/// Routed synthesis with a complete per-span ACSS style reapplied after every
/// engine fallback.
#[allow(clippy::too_many_arguments)]
pub fn synthesize_with_runtime_fallback_anchored_styled(
    chunk: &str,
    anchors: &[RequestedAnchor],
    settings: &TtsSettings,
    requested_acss: &NormalizedAcss,
    route: &mut LogicalRoute,
    routing: &mut LogicalVoiceRoutingSnapshot,
    engine_registry: &EngineRegistry,
    runtime_health: &RuntimeEngineHealth,
    generation: u64,
    generation_counter: &AtomicU64,
    cancellation: Option<&SynthesisCancellationToken>,
) -> RuntimeSynthesisOutcome {
    synthesize_with_runtime_fallback_anchored_inner(
        chunk,
        anchors,
        settings,
        Some(requested_acss),
        route,
        routing,
        engine_registry,
        runtime_health,
        generation,
        generation_counter,
        cancellation,
    )
}

/// Route one chunk through true progressive engines while preserving buffered
/// fallback and refusing to splice a retry after accepted PCM.
#[allow(clippy::too_many_arguments)]
pub fn synthesize_progressively_with_runtime_fallback_anchored(
    chunk: &str,
    anchors: &[RequestedAnchor],
    settings: &TtsSettings,
    requested_acss: Option<&NormalizedAcss>,
    capital_pitch: Option<&omnivox_core::settings::CapitalPitchSettings>,
    route: &mut LogicalRoute,
    routing: &mut LogicalVoiceRoutingSnapshot,
    engine_registry: &EngineRegistry,
    runtime_health: &RuntimeEngineHealth,
    generation: u64,
    generation_counter: &AtomicU64,
    cancellation: Option<&SynthesisCancellationToken>,
    sink: &mut dyn SynthesisStreamSink,
) -> RuntimeProgressiveSynthesisOutcome {
    synthesize_prepared_with_runtime_fallback_anchored(
        chunk,
        anchors,
        &choice::AttemptStyle::Legacy {
            settings,
            acss: requested_acss,
            effects: None,
            capital_pitch,
        },
        route,
        routing,
        engine_registry,
        runtime_health,
        generation,
        generation_counter,
        cancellation,
        &mut choice::LegacyPlaybackSink(sink),
    )
    .into_legacy()
}

/// Internal attempt handoff shared by legacy, layered and native requests.
#[allow(clippy::too_many_arguments)]
pub(crate) fn synthesize_prepared_with_runtime_fallback_anchored(
    chunk: &str,
    anchors: &[RequestedAnchor],
    style: &choice::AttemptStyle<'_>,
    route: &mut LogicalRoute,
    routing: &mut LogicalVoiceRoutingSnapshot,
    engine_registry: &EngineRegistry,
    runtime_health: &RuntimeEngineHealth,
    generation: u64,
    generation_counter: &AtomicU64,
    cancellation: Option<&SynthesisCancellationToken>,
    sink: &mut dyn choice::RoutedPlaybackSink,
) -> choice::PreparedSynthesisOutcome {
    if stale(generation, generation_counter, cancellation) {
        return choice::PreparedSynthesisOutcome::Cancelled;
    }
    if style
        .validate_definition(routing, &route.logical_voice_id)
        .is_err()
        || (style.is_native() && !sink.supports_native())
    {
        warn!("Native routing requires an engine-layered request and an evidence-aware sink");
        return choice::PreparedSynthesisOutcome::Failed;
    }
    let previous_incompatibility = routing.text_incompatibility(route, chunk);
    let compatible_route = match routing.route_for_text(route, chunk, engine_registry) {
        Ok(compatible_route) => compatible_route,
        Err(error) => {
            warn!(
                "Logical voice {} has no route capable of preserving this chunk: {}",
                route.logical_voice_id, error
            );
            return choice::PreparedSynthesisOutcome::Exhausted;
        }
    };
    if compatible_route.realized != route.realized {
        if let Some((utf8_offset, character)) = previous_incompatibility {
            info!(
                logical_voice = route.logical_voice_id,
                previous_engine_id = route.realized.engine_id,
                previous_voice_id = route.realized.voice_id,
                engine_id = compatible_route.realized.engine_id,
                voice_id = compatible_route.realized.voice_id,
                unsupported_codepoint = format_args!("U+{:04X}", u32::from(character)),
                utf8_offset,
                "Rerouted progressive chunk to preserve source text"
            );
        }
    }
    *route = compatible_route;

    for attempt in 1..=MAX_RUNTIME_SYNTHESIS_ATTEMPTS {
        if stale(generation, generation_counter, cancellation) {
            return choice::PreparedSynthesisOutcome::Cancelled;
        }
        let permit = match runtime_health.acquire(&route.realized.engine_id) {
            EngineAccess::Permit(permit) => permit,
            EngineAccess::Denied { reason } => {
                warn!(
                    "Logical voice {} routed around engine {}: {}",
                    route.logical_voice_id, route.realized.engine_id, reason
                );
                let error = TtsError::NotAvailable;
                match select_retry(route, routing, engine_registry, &error, attempt, chunk) {
                    Ok(retry) => {
                        *route = retry;
                        continue;
                    }
                    Err(outcome) => return choice::PreparedSynthesisOutcome::from_retry(outcome),
                }
            }
        };
        if stale(generation, generation_counter, cancellation) {
            release_probe_if_held(runtime_health, &route.realized.engine_id, permit);
            return choice::PreparedSynthesisOutcome::Cancelled;
        }
        if permit == EnginePermit::RecoveryProbe {
            if let Err(preparation_error) = route.engine.prepare_recovery_probe() {
                if stale(generation, generation_counter, cancellation) {
                    release_probe_if_held(runtime_health, &route.realized.engine_id, permit);
                    return choice::PreparedSynthesisOutcome::Cancelled;
                }
                let error = TtsError::SynthesisFailed(format!(
                    "recovery preparation failed: {preparation_error}"
                ));
                let cooldown =
                    runtime_health.record_failure(&route.realized.engine_id, error.to_string());
                warn!(
                    "Engine {} recovery preparation failed; circuit opened for {} seconds: {}",
                    route.realized.engine_id,
                    cooldown.as_secs(),
                    preparation_error
                );
                match select_retry(route, routing, engine_registry, &error, attempt, chunk) {
                    Ok(retry) => {
                        *route = retry;
                        continue;
                    }
                    Err(outcome) => return choice::PreparedSynthesisOutcome::from_retry(outcome),
                }
            }
        }

        let descriptor = route.engine.descriptor();
        let mut prepared = match style.prepare(routing, route, &descriptor) {
            Ok(prepared) => prepared,
            Err(error) => {
                release_probe_if_held(runtime_health, &route.realized.engine_id, permit);
                warn!("Cannot prepare routed voice attempt: {error}");
                sink.rejected_preparation(&error);
                return choice::PreparedSynthesisOutcome::Failed;
            }
        };
        if let Err(error) = sink.preflight_attempt(&prepared) {
            release_probe_if_held(runtime_health, &route.realized.engine_id, permit);
            warn!("Prepared playback preflight failed: {error}");
            return choice::PreparedSynthesisOutcome::Failed;
        }
        if stale(generation, generation_counter, cancellation) {
            release_probe_if_held(runtime_health, &route.realized.engine_id, permit);
            return choice::PreparedSynthesisOutcome::Cancelled;
        }
        let mut request = SynthesisRequest::new(chunk, prepared.settings.clone())
            .with_normalized_acss(prepared.acss.style.clone());
        request.cancellation = cancellation.cloned();
        request.requested_voice = Some(route.realized.clone());
        request.logical_voice_id = route.reported_logical_voice_id.clone();
        request.anchors = anchors.to_vec();
        let started_at = Instant::now();
        info!(
            lifecycle_stage = "synthesis_started",
            logical_voice = route.logical_voice_id,
            engine_id = route.realized.engine_id,
            voice_id = route.realized.voice_id,
            attempt,
            progressive = descriptor.capabilities.audio_output
                == omnivox_tts::contracts::AudioOutputMode::StreamingPcm,
            text_bytes = chunk.len(),
            recovery_probe = permit == EnginePermit::RecoveryProbe,
            "Starting routed synthesis"
        );
        if crate::diagnostics::synthesis_text_logging_enabled() {
            info!(
                logical_voice = route.logical_voice_id,
                engine_id = route.realized.engine_id,
                voice_id = route.realized.voice_id,
                attempt,
                generation,
                synthesis_text = ?chunk,
                "Captured synthesis text"
            );
        }

        if descriptor.capabilities.audio_output
            != omnivox_tts::contracts::AudioOutputMode::StreamingPcm
            || (!anchors.is_empty()
                && descriptor.capabilities.markers.requested_anchors
                    == omnivox_tts::contracts::AnchorSupport::None)
        {
            let synthesis =
                native::synthesize_buffered(route.engine.as_ref(), &request, &mut prepared)
                    .and_then(|mut result| {
                        result.resolve_anchors(
                            &request,
                            descriptor.capabilities.markers.requested_anchors,
                        );
                        result.validate(&request)?;
                        result.degraded_acss = prepared.acss.omitted.clone();
                        Ok(result)
                    });
            match synthesis {
                Ok(result) => {
                    runtime_health.record_success(&route.realized.engine_id, permit);
                    info!(
                        lifecycle_stage = "synthesis_completed",
                        logical_voice = route.logical_voice_id,
                        engine_id = route.realized.engine_id,
                        voice_id = route.realized.voice_id,
                        attempt,
                        frames = result.audio.frame_count(),
                        synthesis_elapsed_us =
                            u64::try_from(started_at.elapsed().as_micros()).unwrap_or(u64::MAX),
                        recovered = permit == EnginePermit::RecoveryProbe,
                        "Routed buffered fallback synthesis completed"
                    );
                    return if stale(generation, generation_counter, cancellation) {
                        choice::PreparedSynthesisOutcome::Cancelled
                    } else {
                        choice::PreparedSynthesisOutcome::Buffered {
                            result: Box::new(result),
                            attempt: Box::new(prepared),
                        }
                    };
                }
                Err(error) => {
                    if stale(generation, generation_counter, cancellation) {
                        release_probe_if_held(runtime_health, &route.realized.engine_id, permit);
                        return choice::PreparedSynthesisOutcome::Cancelled;
                    }
                    record_synthesis_failure(runtime_health, route, &error, permit);
                    warn_synthesis_failure(route, attempt, started_at, &error, false);
                    match select_retry(route, routing, engine_registry, &error, attempt, chunk) {
                        Ok(retry) => {
                            *route = retry;
                            continue;
                        }
                        Err(outcome) => {
                            return choice::PreparedSynthesisOutcome::from_retry(outcome)
                        }
                    }
                }
            }
        }

        let native_plan = prepared.native.clone();
        let receipt = native::ReceiptState::new(
            &native_plan,
            &route.realized.engine_id,
            generation,
            generation_counter,
            cancellation,
        );
        let mut attempt_sink = RoutedAttemptStreamSink {
            inner: sink,
            prepared,
            validate_identity: !matches!(style, choice::AttemptStyle::Legacy { .. }),
            native_receipt: style.is_native().then_some(&receipt),
            native_accepted_frames: 0,
            pending_start: None,
            pending_markers: Vec::new(),
            output_committed: false,
            audio_accepted: false,
            output_failed: false,
        };
        let mut empty_result = None;
        let synthesis = match &native_plan {
            omnivox_tts::engine_voice_choices::NativeChoiceExecution::Parameters(parameters) => {
                route.engine.synthesize_stream_with_parameters(
                    &request,
                    parameters,
                    &mut attempt_sink,
                    &mut |application| receipt.record(application),
                )
            }
            _ => route.engine.synthesize_stream(&request, &mut attempt_sink),
        }
        .and_then(|completion| {
            if style.is_native() {
                attempt_sink.check_native_receipt()?;
                if attempt_sink.pending_start.is_none() && !attempt_sink.output_committed {
                    return Err(TtsError::SynthesisFailed(
                        "native stream completed without metadata".into(),
                    ));
                }
                if completion.frame_count != attempt_sink.native_accepted_frames {
                    return Err(TtsError::SynthesisFailed(
                        "native completion frame count mismatch".into(),
                    ));
                }
            }
            if !style.is_native() || completion.frame_count > 0 {
                attempt_sink.commit_preamble()?;
            } else {
                // No PCM committed this attempt to the playback sink. Complete
                // it through the buffered path so the caller can finalize its
                // effects and timeline without inventing playback evidence.
                let start = attempt_sink.pending_start.take().ok_or_else(|| {
                    TtsError::SynthesisFailed("empty native stream omitted metadata".into())
                })?;
                let mut result = SynthesisResult::audio(
                    start.engine_id,
                    start.actual_voice,
                    AudioBuffer::empty(),
                );
                result.degraded_acss = start.degraded_acss;
                for (markers, anchors) in attempt_sink.pending_markers.drain(..) {
                    result.markers.extend(markers);
                    result.anchors.extend(anchors);
                }
                result.validate(&request)?;
                empty_result = Some(result);
            }
            Ok(completion)
        });
        match synthesis {
            Ok(completion) => {
                runtime_health.record_success(&route.realized.engine_id, permit);
                info!(
                    lifecycle_stage = "synthesis_completed",
                    logical_voice = route.logical_voice_id,
                    engine_id = route.realized.engine_id,
                    voice_id = route.realized.voice_id,
                    attempt,
                    frames = completion.frame_count,
                    synthesis_elapsed_us =
                        u64::try_from(started_at.elapsed().as_micros()).unwrap_or(u64::MAX),
                    recovered = permit == EnginePermit::RecoveryProbe,
                    "Routed progressive synthesis completed"
                );
                return if stale(generation, generation_counter, cancellation) {
                    choice::PreparedSynthesisOutcome::Cancelled
                } else if let Some(result) = empty_result {
                    choice::PreparedSynthesisOutcome::Buffered {
                        result: Box::new(result),
                        attempt: Box::new(attempt_sink.prepared),
                    }
                } else {
                    choice::PreparedSynthesisOutcome::Streamed(completion)
                };
            }
            Err(error) => {
                if stale(generation, generation_counter, cancellation) {
                    release_probe_if_held(runtime_health, &route.realized.engine_id, permit);
                    return choice::PreparedSynthesisOutcome::Cancelled;
                }
                if attempt_sink.output_failed {
                    // The consumer shares one output device across voices.
                    // Its failure must neither quarantine a healthy engine nor
                    // retry the same broken playback path through another one.
                    release_probe_if_held(runtime_health, &route.realized.engine_id, permit);
                    warn!(
                        lifecycle_stage = "playback_failed",
                        engine_id = route.realized.engine_id,
                        error = %error,
                        "Progressive output failed; retaining speech engine health"
                    );
                    return choice::PreparedSynthesisOutcome::Failed;
                }
                let output_committed = attempt_sink.output_committed;
                let audio_accepted = attempt_sink.audio_accepted;
                record_synthesis_failure(runtime_health, route, &error, permit);
                warn_synthesis_failure(route, attempt, started_at, &error, audio_accepted);
                if output_committed {
                    warn!(
                        engine_id = route.realized.engine_id,
                        attempt,
                        "Progressive synthesis failed after committing output; refusing cross-engine splice"
                    );
                    return choice::PreparedSynthesisOutcome::Failed;
                }
                match select_retry(route, routing, engine_registry, &error, attempt, chunk) {
                    Ok(retry) => *route = retry,
                    Err(outcome) => return choice::PreparedSynthesisOutcome::from_retry(outcome),
                }
            }
        }
    }

    unreachable!("the bounded routed synthesis loop always returns")
}

fn record_synthesis_failure(
    runtime_health: &RuntimeEngineHealth,
    route: &LogicalRoute,
    error: &TtsError,
    permit: EnginePermit,
) {
    match (error, permit) {
        (TtsError::SynthesisFailed(_), _)
        | (TtsError::NotAvailable, EnginePermit::RecoveryProbe) => {
            let cooldown =
                runtime_health.record_failure(&route.realized.engine_id, error.to_string());
            warn!(
                "Engine {} runtime circuit opened for {} seconds",
                route.realized.engine_id,
                cooldown.as_secs()
            );
        }
        (TtsError::NotAvailable, EnginePermit::Normal)
        | (TtsError::VoiceNotFound(_), _)
        | (TtsError::InvalidParameter(_), _) => {
            release_probe_if_held(runtime_health, &route.realized.engine_id, permit);
        }
    }
}

fn warn_synthesis_failure(
    route: &LogicalRoute,
    attempt: usize,
    started_at: Instant,
    error: &TtsError,
    partial_audio: bool,
) {
    warn!(
        lifecycle_stage = "synthesis_failed",
        logical_voice = route.logical_voice_id,
        engine_id = route.realized.engine_id,
        voice_id = route.realized.voice_id,
        attempt,
        max_attempts = MAX_RUNTIME_SYNTHESIS_ATTEMPTS,
        synthesis_elapsed_us =
            u64::try_from(started_at.elapsed().as_micros()).unwrap_or(u64::MAX),
        partial_audio,
        error = %error,
        "Routed synthesis failed"
    );
}

#[allow(clippy::too_many_arguments)]
fn synthesize_with_runtime_fallback_anchored_inner(
    chunk: &str,
    anchors: &[RequestedAnchor],
    settings: &TtsSettings,
    requested_acss: Option<&NormalizedAcss>,
    route: &mut LogicalRoute,
    routing: &mut LogicalVoiceRoutingSnapshot,
    engine_registry: &EngineRegistry,
    runtime_health: &RuntimeEngineHealth,
    generation: u64,
    generation_counter: &AtomicU64,
    cancellation: Option<&SynthesisCancellationToken>,
) -> RuntimeSynthesisOutcome {
    if stale(generation, generation_counter, cancellation) {
        return RuntimeSynthesisOutcome::Cancelled;
    }
    if routing
        .engine_definitions
        .iter()
        .any(|d| d.id == route.logical_voice_id)
    {
        return RuntimeSynthesisOutcome::Failed;
    }
    let previous_incompatibility = routing.text_incompatibility(route, chunk);
    let compatible_route = match routing.route_for_text(route, chunk, engine_registry) {
        Ok(compatible_route) => compatible_route,
        Err(error) => {
            warn!(
                "Logical voice {} has no route capable of preserving this chunk: {}",
                route.logical_voice_id, error
            );
            return RuntimeSynthesisOutcome::Exhausted;
        }
    };
    if compatible_route.realized != route.realized {
        if let Some((utf8_offset, character)) = previous_incompatibility {
            info!(
                logical_voice = route.logical_voice_id,
                previous_engine_id = route.realized.engine_id,
                previous_voice_id = route.realized.voice_id,
                engine_id = compatible_route.realized.engine_id,
                voice_id = compatible_route.realized.voice_id,
                unsupported_codepoint = format_args!("U+{:04X}", u32::from(character)),
                utf8_offset,
                "Rerouted chunk to preserve source text"
            );
        } else {
            debug!(
                logical_voice = route.logical_voice_id,
                previous_engine_id = route.realized.engine_id,
                previous_voice_id = route.realized.voice_id,
                engine_id = compatible_route.realized.engine_id,
                voice_id = compatible_route.realized.voice_id,
                "Restored preferred route for compatible text"
            );
        }
    }
    *route = compatible_route;

    for attempt in 1..=MAX_RUNTIME_SYNTHESIS_ATTEMPTS {
        if stale(generation, generation_counter, cancellation) {
            return RuntimeSynthesisOutcome::Cancelled;
        }
        let permit = match runtime_health.acquire(&route.realized.engine_id) {
            EngineAccess::Permit(permit) => permit,
            EngineAccess::Denied { reason } => {
                warn!(
                    "Logical voice {} routed around engine {}: {}",
                    route.logical_voice_id, route.realized.engine_id, reason
                );
                let error = TtsError::NotAvailable;
                match select_retry(route, routing, engine_registry, &error, attempt, chunk) {
                    Ok(retry) => {
                        *route = retry;
                        continue;
                    }
                    Err(outcome) => return outcome,
                }
            }
        };
        if stale(generation, generation_counter, cancellation) {
            release_probe_if_held(runtime_health, &route.realized.engine_id, permit);
            return RuntimeSynthesisOutcome::Cancelled;
        }
        if permit == EnginePermit::RecoveryProbe {
            if let Err(preparation_error) = route.engine.prepare_recovery_probe() {
                if stale(generation, generation_counter, cancellation) {
                    release_probe_if_held(runtime_health, &route.realized.engine_id, permit);
                    return RuntimeSynthesisOutcome::Cancelled;
                }
                let error = TtsError::SynthesisFailed(format!(
                    "recovery preparation failed: {preparation_error}"
                ));
                let cooldown =
                    runtime_health.record_failure(&route.realized.engine_id, error.to_string());
                warn!(
                    "Engine {} recovery preparation failed; circuit opened for {} seconds: {}",
                    route.realized.engine_id,
                    cooldown.as_secs(),
                    preparation_error
                );
                match select_retry(route, routing, engine_registry, &error, attempt, chunk) {
                    Ok(retry) => {
                        *route = retry;
                        continue;
                    }
                    Err(outcome) => return outcome,
                }
            }
        }
        let mut routed_settings = settings.clone();
        routed_settings.voice = route.realized.voice_id.clone();
        let acss = requested_acss.map_or_else(
            || route.acss.clone(),
            |style| {
                style
                    .clone()
                    .degrade_for(&route.engine.descriptor().capabilities.acss)
            },
        );
        routed_settings.apply_normalized_acss(&acss.style);
        let mut request =
            SynthesisRequest::new(chunk, routed_settings).with_normalized_acss(acss.style.clone());
        request.cancellation = cancellation.cloned();
        request.requested_voice = Some(route.realized.clone());
        request.logical_voice_id = route.reported_logical_voice_id.clone();
        request.anchors = anchors.to_vec();
        let started_at = Instant::now();
        info!(
            lifecycle_stage = "synthesis_started",
            logical_voice = route.logical_voice_id,
            engine_id = route.realized.engine_id,
            voice_id = route.realized.voice_id,
            attempt,
            text_bytes = chunk.len(),
            recovery_probe = permit == EnginePermit::RecoveryProbe,
            "Starting routed synthesis"
        );
        if crate::diagnostics::synthesis_text_logging_enabled() {
            info!(
                logical_voice = route.logical_voice_id,
                engine_id = route.realized.engine_id,
                voice_id = route.realized.voice_id,
                attempt,
                generation,
                synthesis_text = ?chunk,
                "Captured synthesis text"
            );
        }
        let synthesis = route.engine.synthesize(&request).and_then(|mut result| {
            result.resolve_anchors(
                &request,
                route
                    .engine
                    .descriptor()
                    .capabilities
                    .markers
                    .requested_anchors,
            );
            result.validate(&request)?;
            result.degraded_acss = acss.omitted.clone();
            Ok(result)
        });
        match synthesis {
            Ok(result) => {
                runtime_health.record_success(&route.realized.engine_id, permit);
                info!(
                    lifecycle_stage = "synthesis_completed",
                    logical_voice = route.logical_voice_id,
                    engine_id = route.realized.engine_id,
                    voice_id = route.realized.voice_id,
                    attempt,
                    frames = result.audio.frame_count(),
                    synthesis_elapsed_us =
                        u64::try_from(started_at.elapsed().as_micros()).unwrap_or(u64::MAX),
                    elapsed_ms = started_at.elapsed().as_millis(),
                    recovered = permit == EnginePermit::RecoveryProbe,
                    "Routed synthesis completed"
                );
                return if stale(generation, generation_counter, cancellation) {
                    RuntimeSynthesisOutcome::Cancelled
                } else {
                    RuntimeSynthesisOutcome::Ready(Box::new(result))
                };
            }
            Err(error) => {
                if stale(generation, generation_counter, cancellation) {
                    release_probe_if_held(runtime_health, &route.realized.engine_id, permit);
                    return RuntimeSynthesisOutcome::Cancelled;
                }
                match (&error, permit) {
                    (TtsError::SynthesisFailed(_), _)
                    | (TtsError::NotAvailable, EnginePermit::RecoveryProbe) => {
                        let cooldown = runtime_health
                            .record_failure(&route.realized.engine_id, error.to_string());
                        warn!(
                            "Engine {} runtime circuit opened for {} seconds",
                            route.realized.engine_id,
                            cooldown.as_secs()
                        );
                    }
                    (TtsError::NotAvailable, EnginePermit::Normal)
                    | (TtsError::VoiceNotFound(_), _)
                    | (TtsError::InvalidParameter(_), _) => {
                        release_probe_if_held(runtime_health, &route.realized.engine_id, permit);
                    }
                }
                warn!(
                    lifecycle_stage = "synthesis_failed",
                    logical_voice = route.logical_voice_id,
                    engine_id = route.realized.engine_id,
                    voice_id = route.realized.voice_id,
                    attempt,
                    max_attempts = MAX_RUNTIME_SYNTHESIS_ATTEMPTS,
                    synthesis_elapsed_us = u64::try_from(started_at.elapsed().as_micros())
                        .unwrap_or(u64::MAX),
                    error = %error,
                    "Routed synthesis failed"
                );
                match select_retry(route, routing, engine_registry, &error, attempt, chunk) {
                    Ok(retry) => *route = retry,
                    Err(outcome) => return outcome,
                }
            }
        }
    }

    unreachable!("the bounded routed synthesis loop always returns")
}

fn select_retry(
    route: &LogicalRoute,
    routing: &mut LogicalVoiceRoutingSnapshot,
    engine_registry: &EngineRegistry,
    error: &TtsError,
    attempt: usize,
    chunk: &str,
) -> Result<LogicalRoute, RuntimeSynthesisOutcome> {
    if attempt == MAX_RUNTIME_SYNTHESIS_ATTEMPTS {
        exclude_failed_route(&mut routing.inventory, &route.realized, error);
        if let Some(language) = &routing.language {
            language.notice(MissingLanguage::Pause);
        }
        warn!(
            "Logical voice {} exhausted the runtime synthesis attempt limit",
            route.logical_voice_id
        );
        return Err(RuntimeSynthesisOutcome::Exhausted);
    }
    let text = (routing.has_language() || script::contains_letters(chunk)).then_some(chunk);
    let reroute = routing.reroute_after_failure(route, error, engine_registry, text);
    match reroute {
        RuntimeReroute::Retry(retry) => {
            info!(
                "Logical voice {} retrying on engine {} voice {}",
                retry.logical_voice_id, retry.realized.engine_id, retry.realized.voice_id
            );
            Ok(*retry)
        }
        RuntimeReroute::NotRetryable => Err(RuntimeSynthesisOutcome::Failed),
        RuntimeReroute::Exhausted(reason) => {
            warn!(
                "Logical voice {} runtime fallback exhausted: {}",
                route.logical_voice_id, reason
            );
            Err(RuntimeSynthesisOutcome::Exhausted)
        }
    }
}

fn release_probe_if_held(
    runtime_health: &RuntimeEngineHealth,
    engine_id: &str,
    permit: EnginePermit,
) {
    if permit == EnginePermit::RecoveryProbe {
        runtime_health.release_probe(engine_id);
    }
}

fn stale(
    generation: u64,
    generation_counter: &AtomicU64,
    cancellation: Option<&SynthesisCancellationToken>,
) -> bool {
    generation_counter.load(Ordering::Acquire) != generation
        || cancellation.is_some_and(SynthesisCancellationToken::is_cancelled)
}

fn route_from_resolution(
    resolution: VoiceResolution,
    definition: &LogicalVoiceDefinition,
    inventory: &[EngineDescriptor],
    engine_registry: &EngineRegistry,
) -> Result<LogicalRoute, String> {
    let engine = engine_registry
        .engine(&resolution.realized.engine_id)
        .ok_or_else(|| {
            format!(
                "logical voice {} resolved to missing engine {}",
                resolution.logical_voice_id, resolution.realized.engine_id
            )
        })?;
    let descriptor = inventory
        .iter()
        .find(|descriptor| descriptor.id == resolution.realized.engine_id)
        .ok_or_else(|| {
            format!(
                "logical voice {} resolved to an engine missing from inventory",
                resolution.logical_voice_id
            )
        })?;
    let acss = definition
        .acss
        .clone()
        .degrade_for(&descriptor.capabilities.acss);
    if !acss.omitted.is_empty() {
        debug!(
            "Logical voice {} omitted unsupported {:?} on engine {}",
            resolution.logical_voice_id, acss.omitted, resolution.realized.engine_id
        );
    }
    let effects = definition
        .effects
        .clone()
        .degrade_for(&descriptor.capabilities.post_synthesis_dimensions);
    if !effects.omitted.is_empty() {
        debug!(
            "Logical voice {} omitted unsupported post-synthesis {:?} on engine {}",
            resolution.logical_voice_id, effects.omitted, resolution.realized.engine_id
        );
    }

    Ok(LogicalRoute {
        resolution: resolution.clone(),
        reported_logical_voice_id: Some(resolution.logical_voice_id.clone()),
        logical_voice_id: resolution.logical_voice_id,
        engine,
        realized: resolution.realized,
        acss,
        effects,
    })
}

#[cfg(test)]
mod tests {
    mod capital_pitch_tests {
        include!("capital_pitch_tests.rs");
    }
    mod choice_tests {
        include!("routing_choice_tests.rs");
        mod native_tests {
            include!("routing_native_tests.rs");
        }
    }
    use std::sync::atomic::AtomicUsize;
    use std::sync::Mutex;

    use super::*;
    use omnivox_tts::contracts::{
        AcssCapabilities, AudioOutputMode, CancellationSupport, ConcurrencyModel,
        EngineCapabilities, MarkerCapabilities, NormalizedAcss, PostSynthesisDimension,
        PostSynthesisStyle, TextRepertoire, VoiceDescriptor, VoiceSelector,
    };
    use omnivox_tts::routing_policy::RoutingPolicy;
    use omnivox_tts::{
        AudioBuffer, SynthesisRequest, SynthesisResult, TtsSettings, VoiceInfo, VoiceQuality,
    };

    enum MockFailure {
        NotAvailableOnce(AtomicUsize),
        Synthesis,
        SynthesisOnce(AtomicUsize),
        SynthesisAndCancel(SynthesisCancellationToken),
        StreamBeforeAudio,
        StreamAfterMarkers,
        StreamAfterAudio,
        StreamWithMarkers,
        StreamWrongVoice,
        StreamMissingVoice,
    }

    struct MockEngine {
        descriptor: EngineDescriptor,
        failure: Option<MockFailure>,
        recovery_preparations: AtomicUsize,
        calls: Mutex<Vec<(String, String)>>,
        anchors: Mutex<Vec<Vec<RequestedAnchor>>>,
        settings: Mutex<Vec<TtsSettings>>,
        normalized_acss: Mutex<Vec<NormalizedAcss>>,
        logical_voice_ids: Mutex<Vec<Option<String>>>,
    }

    impl TtsEngine for MockEngine {
        fn descriptor(&self) -> EngineDescriptor {
            self.descriptor.clone()
        }

        fn prepare_recovery_probe(&self) -> Result<(), TtsError> {
            self.recovery_preparations.fetch_add(1, Ordering::AcqRel);
            Ok(())
        }

        fn synthesize(&self, request: &SynthesisRequest) -> Result<SynthesisResult, TtsError> {
            self.calls
                .lock()
                .unwrap()
                .push((request.text.clone(), request.settings.voice.clone()));
            self.anchors.lock().unwrap().push(request.anchors.clone());
            self.settings.lock().unwrap().push(request.settings.clone());
            self.normalized_acss
                .lock()
                .unwrap()
                .push(request.normalized_acss.clone());
            self.logical_voice_ids
                .lock()
                .unwrap()
                .push(request.logical_voice_id.clone());
            let success = || {
                Ok(SynthesisResult::audio(
                    self.descriptor.id.clone(),
                    request.requested_voice.clone(),
                    AudioBuffer::empty(),
                ))
            };
            match self.failure.as_ref() {
                Some(MockFailure::NotAvailableOnce(remaining))
                    if remaining.swap(0, Ordering::AcqRel) > 0 =>
                {
                    Err(TtsError::NotAvailable)
                }
                Some(MockFailure::Synthesis) => {
                    Err(TtsError::SynthesisFailed("mock failure".to_owned()))
                }
                Some(MockFailure::SynthesisOnce(remaining))
                    if remaining.swap(0, Ordering::AcqRel) > 0 =>
                {
                    Err(TtsError::SynthesisFailed("one mock failure".to_owned()))
                }
                Some(MockFailure::SynthesisAndCancel(cancellation)) => {
                    cancellation.cancel();
                    Err(TtsError::SynthesisFailed("cancelled mock".to_owned()))
                }
                Some(
                    MockFailure::StreamBeforeAudio
                    | MockFailure::StreamAfterMarkers
                    | MockFailure::StreamAfterAudio
                    | MockFailure::StreamWithMarkers
                    | MockFailure::StreamWrongVoice
                    | MockFailure::StreamMissingVoice,
                ) => success(),
                Some(MockFailure::NotAvailableOnce(_) | MockFailure::SynthesisOnce(_)) => success(),
                None => success(),
            }
        }

        fn synthesize_stream(
            &self,
            request: &SynthesisRequest,
            sink: &mut dyn SynthesisStreamSink,
        ) -> Result<SynthesisStreamCompletion, TtsError> {
            self.calls
                .lock()
                .unwrap()
                .push((request.text.clone(), request.settings.voice.clone()));
            self.settings.lock().unwrap().push(request.settings.clone());
            self.normalized_acss
                .lock()
                .unwrap()
                .push(request.normalized_acss.clone());
            let actual_voice = match self.failure {
                Some(MockFailure::StreamWrongVoice) => {
                    Some(PhysicalVoiceId::new(&self.descriptor.id, "wrong"))
                }
                Some(MockFailure::StreamMissingVoice) => None,
                _ => request.requested_voice.clone(),
            };
            sink.start(SynthesisStreamStart {
                engine_id: self.descriptor.id.clone(),
                actual_voice,
                degraded_acss: Vec::new(),
            })?;
            if matches!(self.failure.as_ref(), Some(MockFailure::StreamBeforeAudio)) {
                return Err(TtsError::SynthesisFailed(
                    "stream failed before audio".to_owned(),
                ));
            }
            if matches!(self.failure.as_ref(), Some(MockFailure::StreamAfterMarkers)) {
                sink.markers(
                    Vec::new(),
                    request
                        .anchors
                        .iter()
                        .map(|anchor| ResolvedAnchor {
                            id: anchor.id.clone(),
                            frame_offset: Some(0),
                            resolution: omnivox_tts::AnchorResolution::Exact,
                        })
                        .collect(),
                )?;
                return Err(TtsError::SynthesisFailed(
                    "stream failed after markers".to_owned(),
                ));
            }
            sink.audio(AudioBuffer::new(vec![0.25, -0.25]))?;
            if matches!(self.failure.as_ref(), Some(MockFailure::StreamWithMarkers)) {
                sink.markers(Vec::new(), Vec::new())?;
            }
            if matches!(self.failure.as_ref(), Some(MockFailure::StreamAfterAudio)) {
                return Err(TtsError::SynthesisFailed(
                    "stream failed after audio".to_owned(),
                ));
            }
            Ok(SynthesisStreamCompletion { frame_count: 1 })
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

    fn descriptor(engine_id: &str, voice_ids: &[&str]) -> EngineDescriptor {
        EngineDescriptor {
            id: engine_id.to_owned(),
            display_name: engine_id.to_owned(),
            version: None,
            availability: Availability::Available,
            health: EngineHealth::Healthy,
            capabilities: EngineCapabilities {
                acss: AcssCapabilities::default(),
                audio_output: AudioOutputMode::BufferedPcm,
                cancellation: CancellationSupport::PlaybackOnly,
                concurrency: ConcurrencyModel::Serialized,
                markers: MarkerCapabilities::default(),
                language_switching: false,
                text_repertoire: omnivox_tts::contracts::TextRepertoire::Unicode,
                post_synthesis_dimensions:
                    omnivox_tts::contracts::buffered_post_synthesis_dimensions(),
                native_extensions: Vec::new(),
            },
            voices: voice_ids
                .iter()
                .map(|voice_id| VoiceDescriptor {
                    id: PhysicalVoiceId::new(engine_id, *voice_id),
                    display_name: (*voice_id).to_owned(),
                    language: Some("en-US".to_owned()),
                    gender: None,
                    quality: VoiceQuality::Compact,
                    availability: Availability::Available,
                })
                .collect(),
            espeak_variants: Vec::new(),
            default_voice_id: voice_ids.first().map(|voice_id| (*voice_id).to_owned()),
        }
    }

    fn register_engine(registry: &mut EngineRegistry, engine_id: &str, voice_ids: &[&str]) {
        registry
            .register(Arc::new(MockEngine {
                descriptor: descriptor(engine_id, voice_ids),
                failure: None,
                recovery_preparations: AtomicUsize::new(0),
                calls: Mutex::new(Vec::new()),
                anchors: Mutex::new(Vec::new()),
                settings: Mutex::new(Vec::new()),
                normalized_acss: Mutex::new(Vec::new()),
                logical_voice_ids: Mutex::new(Vec::new()),
            }))
            .unwrap();
    }

    fn synthesis_engine(
        engine_id: &str,
        voice_id: &str,
        failure: Option<MockFailure>,
    ) -> Arc<MockEngine> {
        Arc::new(MockEngine {
            descriptor: descriptor(engine_id, &[voice_id]),
            failure,
            recovery_preparations: AtomicUsize::new(0),
            calls: Mutex::new(Vec::new()),
            anchors: Mutex::new(Vec::new()),
            settings: Mutex::new(Vec::new()),
            normalized_acss: Mutex::new(Vec::new()),
            logical_voice_ids: Mutex::new(Vec::new()),
        })
    }

    fn streaming_synthesis_engine(
        engine_id: &str,
        voice_id: &str,
        failure: Option<MockFailure>,
    ) -> Arc<MockEngine> {
        let mut engine = synthesis_engine(engine_id, voice_id, failure);
        Arc::get_mut(&mut engine)
            .unwrap()
            .descriptor
            .capabilities
            .audio_output = AudioOutputMode::StreamingPcm;
        engine
    }

    #[derive(Default)]
    struct RecordingStreamSink {
        starts: Vec<SynthesisStreamStart>,
        audio: Vec<AudioBuffer>,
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
            _markers: Vec<SynthesisMarker>,
            anchors: Vec<ResolvedAnchor>,
        ) -> Result<(), TtsError> {
            self.anchors.extend(anchors);
            Ok(())
        }
    }

    fn synthesis_engine_with_acss(
        engine_id: &str,
        voice_id: &str,
        acss: AcssCapabilities,
    ) -> Arc<MockEngine> {
        let mut engine_descriptor = descriptor(engine_id, &[voice_id]);
        engine_descriptor.capabilities.acss = acss;
        Arc::new(MockEngine {
            descriptor: engine_descriptor,
            failure: None,
            recovery_preparations: AtomicUsize::new(0),
            calls: Mutex::new(Vec::new()),
            anchors: Mutex::new(Vec::new()),
            settings: Mutex::new(Vec::new()),
            normalized_acss: Mutex::new(Vec::new()),
            logical_voice_ids: Mutex::new(Vec::new()),
        })
    }

    fn synthesis_engine_with_repertoire(
        engine_id: &str,
        voice_id: &str,
        text_repertoire: TextRepertoire,
    ) -> Arc<MockEngine> {
        let mut engine_descriptor = descriptor(engine_id, &[voice_id]);
        engine_descriptor.capabilities.text_repertoire = text_repertoire;
        Arc::new(MockEngine {
            descriptor: engine_descriptor,
            failure: None,
            recovery_preparations: AtomicUsize::new(0),
            calls: Mutex::new(Vec::new()),
            anchors: Mutex::new(Vec::new()),
            settings: Mutex::new(Vec::new()),
            normalized_acss: Mutex::new(Vec::new()),
            logical_voice_ids: Mutex::new(Vec::new()),
        })
    }

    fn definition(preferences: Vec<VoiceSelector>) -> LogicalVoiceDefinition {
        LogicalVoiceDefinition {
            id: "source-code".to_owned(),
            language: Some("en-US".to_owned()),
            preferences,
            acss: NormalizedAcss::default(),
            effects: Default::default(),
        }
    }

    fn exact(engine_id: &str, voice_id: &str) -> VoiceSelector {
        VoiceSelector::Exact(PhysicalVoiceId::new(engine_id, voice_id))
    }

    fn snapshot(
        engines: &EngineRegistry,
        definition: LogicalVoiceDefinition,
        fallback_policy: FallbackPolicy,
    ) -> LogicalVoiceRoutingSnapshot {
        let mut logical_voices = LogicalVoiceRegistry::default();
        logical_voices
            .register(1, vec![definition], fallback_policy, &engines.inventory())
            .unwrap();
        LogicalVoiceRoutingSnapshot::capture(&logical_voices, engines)
    }

    #[test]
    fn external_selection_permission_survives_dispatch_inventory_refresh() {
        use omnivox_tts::engine_configuration::LocalRoutingPolicy;
        use std::collections::BTreeSet;
        let mut engines = EngineRegistry::new();
        engines
            .configure_local_selection(
                LocalRoutingPolicy::default(),
                EngineSelectionPermissions::new(
                    BTreeSet::new(),
                    BTreeSet::from(["aaa.external".into()]),
                    &BTreeSet::new(),
                ),
            )
            .unwrap();
        register_engine(&mut engines, "aaa.external", &["external"]);
        register_engine(&mut engines, "espeak", &["en"]);
        let property = VoiceSelector::Properties {
            engine_id: None,
            language: Some("en-US".into()),
            gender: None,
        };
        let mut automatic = snapshot(
            &engines,
            definition(vec![property]),
            FallbackPolicy::default(),
        );
        automatic.replace_inventory(engines.inventory());
        let route = automatic.resolve_current("source-code", &engines).unwrap();
        assert_eq!(route.resolution.realized.engine_id, "espeak");
        let explicit = snapshot(
            &engines,
            definition(vec![exact("aaa.external", "external")]),
            FallbackPolicy::default(),
        );
        assert_eq!(
            explicit
                .resolve_current("source-code", &engines)
                .unwrap()
                .resolution
                .realized
                .engine_id,
            "aaa.external"
        );
    }

    #[test]
    fn global_policy_selects_legacy_engine_and_skips_disabled_positions() {
        let winrt = synthesis_engine("winrt", "david", None);
        let eloquence = synthesis_engine("eloquence", "reed", None);
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&winrt) as Arc<dyn TtsEngine>)
            .unwrap();
        engines
            .register(Arc::clone(&eloquence) as Arc<dyn TtsEngine>)
            .unwrap();
        let logical = LogicalVoiceRegistry::default();
        let mut policy = RoutingPolicyRegistry::new("winrt");
        policy
            .register(
                1,
                RoutingPolicy {
                    preferred_engine_ids: vec!["eloquence".to_owned(), "winrt".to_owned()],
                    fallback_engine_ids: Vec::new(),
                    disabled_engine_ids: Vec::new(),
                },
            )
            .unwrap();
        let preferred =
            LogicalVoiceRoutingSnapshot::capture_with_policy(&logical, &engines, &policy);

        assert_eq!(
            preferred
                .preferred_legacy_engine(&engines, &(winrt.clone() as Arc<dyn TtsEngine>))
                .descriptor()
                .id,
            "eloquence"
        );

        policy
            .register(
                2,
                RoutingPolicy {
                    preferred_engine_ids: vec!["eloquence".to_owned(), "winrt".to_owned()],
                    fallback_engine_ids: Vec::new(),
                    disabled_engine_ids: vec!["eloquence".to_owned()],
                },
            )
            .unwrap();
        let disabled =
            LogicalVoiceRoutingSnapshot::capture_with_policy(&logical, &engines, &policy);
        assert_eq!(
            disabled
                .preferred_legacy_engine(&engines, &(winrt.clone() as Arc<dyn TtsEngine>))
                .descriptor()
                .id,
            "winrt"
        );
    }

    #[test]
    fn legacy_voice_state_degrades_to_each_selected_engines_native_default() {
        let dectalk = synthesis_engine("dectalk", "paul", None);
        let eloquence = synthesis_engine("eloquence", "v1", None);

        assert_eq!(legacy_voice_for_engine(&*dectalk, "en-US"), "paul");
        assert_eq!(legacy_voice_for_engine(&*eloquence, "en-US"), "v1");
        assert_eq!(legacy_voice_for_engine(&*dectalk, "paul"), "paul");
        assert_eq!(legacy_voice_for_engine(&*eloquence, "paul"), "v1");
    }

    #[test]
    fn routed_synthesis_applies_only_supported_logical_acss() {
        let engine = synthesis_engine_with_acss(
            "reference",
            "voice",
            AcssCapabilities {
                rate: true,
                average_pitch: true,
                pitch_range: true,
                stress: true,
                richness: true,
                ..AcssCapabilities::default()
            },
        );
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&engine) as Arc<dyn TtsEngine>)
            .unwrap();
        let mut logical_definition = definition(vec![exact("reference", "voice")]);
        logical_definition.acss = NormalizedAcss {
            rate: Some(0.8),
            average_pitch: Some(5.0 / 9.0),
            pitch_range: Some(0.3),
            stress: Some(0.4),
            richness: Some(0.7),
            volume: Some(0.2),
        };
        let mut routes = snapshot(&engines, logical_definition, FallbackPolicy::default());
        let mut route = routes.initial_route("source-code", &engines).unwrap();
        let health = RuntimeEngineHealth::new();
        let counter = AtomicU64::new(1);
        let base = TtsSettings {
            voice: "legacy".to_owned(),
            rate: 0.3,
            pitch: 1.7,
            volume: 0.9,
        };

        let outcome = synthesize_with_runtime_fallback(
            "styled",
            &base,
            &mut route,
            &mut routes,
            &engines,
            &health,
            1,
            &counter,
            None,
        );

        assert!(matches!(outcome, RuntimeSynthesisOutcome::Ready(_)));
        assert_eq!(
            route.acss.omitted,
            [omnivox_tts::contracts::AcssDimension::Volume]
        );
        let settings = engine.settings.lock().unwrap();
        assert_eq!(settings.len(), 1);
        assert_eq!(settings[0].voice, "voice");
        assert!((settings[0].rate - 0.8).abs() < f32::EPSILON);
        assert!((settings[0].pitch - 1.0).abs() < f32::EPSILON);
        assert!((settings[0].volume - 0.9).abs() < f32::EPSILON);
        assert_eq!(
            engine.normalized_acss.lock().unwrap()[0],
            NormalizedAcss {
                rate: Some(0.8),
                average_pitch: Some(5.0 / 9.0),
                pitch_range: Some(0.3),
                stress: Some(0.4),
                richness: Some(0.7),
                volume: None,
            }
        );
    }

    #[test]
    fn average_pitch_mapping_matches_emacsvox_acss_levels() {
        let expected = [0.5_f32, 0.6, 0.7, 0.8, 0.9, 1.0, 1.2, 1.4, 1.7, 2.0];
        for (index, pitch) in expected.into_iter().enumerate() {
            let normalized = index as f32 / 9.0;
            let mut settings = TtsSettings::default();
            settings.apply_normalized_acss(&NormalizedAcss {
                average_pitch: Some(normalized),
                ..Default::default()
            });
            assert!((settings.pitch - pitch).abs() < 0.000_001);
        }
    }

    #[test]
    fn fallback_recomputes_acss_for_the_new_engine() {
        let primary = synthesis_engine_with_acss(
            "rate-only",
            "primary",
            AcssCapabilities {
                rate: true,
                ..AcssCapabilities::default()
            },
        );
        let fallback = synthesis_engine_with_acss(
            "pitch-only",
            "fallback",
            AcssCapabilities {
                average_pitch: true,
                ..AcssCapabilities::default()
            },
        );
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&primary) as Arc<dyn TtsEngine>)
            .unwrap();
        engines
            .register(Arc::clone(&fallback) as Arc<dyn TtsEngine>)
            .unwrap();
        let mut logical_definition = definition(vec![
            exact("rate-only", "primary"),
            exact("pitch-only", "fallback"),
        ]);
        logical_definition.acss = NormalizedAcss {
            rate: Some(0.7),
            average_pitch: Some(0.4),
            ..NormalizedAcss::default()
        };
        let mut routes = snapshot(&engines, logical_definition, FallbackPolicy::default());
        let initial = routes.initial_route("source-code", &engines).unwrap();
        assert_eq!(initial.acss.style.rate, Some(0.7));
        assert_eq!(initial.acss.style.average_pitch, None);

        let RuntimeReroute::Retry(retry) = routes.reroute_after_failure(
            &initial,
            &TtsError::VoiceNotFound("primary disappeared".to_owned()),
            &engines,
            None,
        ) else {
            panic!("voice failure did not select the alternate engine");
        };
        assert_eq!(retry.realized.engine_id, "pitch-only");
        assert_eq!(retry.acss.style.rate, None);
        assert_eq!(retry.acss.style.average_pitch, Some(0.4));
    }

    #[test]
    fn fallback_recomputes_post_synthesis_effects_for_the_new_engine() {
        let mut primary = synthesis_engine("gain-only", "primary", None);
        Arc::get_mut(&mut primary)
            .unwrap()
            .descriptor
            .capabilities
            .post_synthesis_dimensions = vec![PostSynthesisDimension::Gain];
        let mut fallback = synthesis_engine("pan-only", "fallback", None);
        Arc::get_mut(&mut fallback)
            .unwrap()
            .descriptor
            .capabilities
            .post_synthesis_dimensions = vec![PostSynthesisDimension::Pan];
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&primary) as Arc<dyn TtsEngine>)
            .unwrap();
        engines
            .register(Arc::clone(&fallback) as Arc<dyn TtsEngine>)
            .unwrap();
        let mut logical_definition = definition(vec![
            exact("gain-only", "primary"),
            exact("pan-only", "fallback"),
        ]);
        logical_definition.effects = PostSynthesisStyle {
            gain: Some(0.7),
            pan: Some(0.2),
            ..PostSynthesisStyle::default()
        };
        let mut routes = snapshot(&engines, logical_definition, FallbackPolicy::default());
        let initial = routes.initial_route("source-code", &engines).unwrap();
        assert_eq!(initial.effects.style.gain, Some(0.7));
        assert_eq!(initial.effects.style.pan, None);
        assert_eq!(initial.effects.omitted, vec![PostSynthesisDimension::Pan]);

        let RuntimeReroute::Retry(retry) = routes.reroute_after_failure(
            &initial,
            &TtsError::VoiceNotFound("primary disappeared".to_owned()),
            &engines,
            None,
        ) else {
            panic!("voice failure did not select the alternate engine");
        };
        assert_eq!(retry.realized.engine_id, "pan-only");
        assert_eq!(retry.effects.style.gain, None);
        assert_eq!(retry.effects.style.pan, Some(0.2));
        assert_eq!(retry.effects.omitted, vec![PostSynthesisDimension::Gain]);
    }

    #[test]
    fn voice_failure_uses_an_explicit_alternative_on_the_same_engine() {
        let mut engines = EngineRegistry::new();
        register_engine(&mut engines, "dectalk", &["paul", "betty"]);
        let mut routes = snapshot(
            &engines,
            definition(vec![exact("dectalk", "paul"), exact("dectalk", "betty")]),
            FallbackPolicy::default(),
        );
        let initial = routes.initial_route("source-code", &engines).unwrap();

        let rerouted = routes.reroute_after_failure(
            &initial,
            &TtsError::VoiceNotFound("Paul was removed".to_owned()),
            &engines,
            None,
        );

        let RuntimeReroute::Retry(retry) = rerouted else {
            panic!("voice failure did not select the explicit alternative");
        };
        assert_eq!(MAX_RUNTIME_SYNTHESIS_ATTEMPTS, 4);
        assert_eq!(retry.engine.descriptor().id, "dectalk");
        assert_eq!(retry.realized, PhysicalVoiceId::new("dectalk", "betty"));
    }

    #[test]
    fn engine_failure_uses_the_configured_fallback_engine() {
        let mut engines = EngineRegistry::new();
        register_engine(&mut engines, "dectalk", &["paul"]);
        register_engine(&mut engines, "espeak", &["en-us"]);
        let mut routes = snapshot(
            &engines,
            definition(vec![exact("dectalk", "paul")]),
            FallbackPolicy {
                fallback_engines: vec!["espeak".to_owned()],
                ..FallbackPolicy::default()
            },
        );
        let initial = routes.initial_route("source-code", &engines).unwrap();

        let rerouted = routes.reroute_after_failure(
            &initial,
            &TtsError::SynthesisFailed("helper exited".to_owned()),
            &engines,
            None,
        );

        let RuntimeReroute::Retry(retry) = rerouted else {
            panic!("engine failure did not select the fallback engine");
        };
        assert_eq!(retry.realized, PhysicalVoiceId::new("espeak", "en-us"));
        assert_eq!(
            routes
                .initial_route("source-code", &engines)
                .unwrap()
                .realized,
            PhysicalVoiceId::new("espeak", "en-us")
        );
        assert!(matches!(
            engines.descriptor("dectalk").unwrap().health,
            EngineHealth::Healthy
        ));
    }

    #[test]
    fn progressive_failure_before_audio_uses_buffered_fallback() {
        let primary = streaming_synthesis_engine(
            "tgspeechbox",
            "en-us:adam",
            Some(MockFailure::StreamBeforeAudio),
        );
        let fallback = synthesis_engine("espeak", "en-us", None);
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&primary) as Arc<dyn TtsEngine>)
            .unwrap();
        engines
            .register(Arc::clone(&fallback) as Arc<dyn TtsEngine>)
            .unwrap();
        let mut routes = snapshot(
            &engines,
            definition(vec![
                exact("tgspeechbox", "en-us:adam"),
                exact("espeak", "en-us"),
            ]),
            FallbackPolicy::default(),
        );
        let mut route = routes.initial_route("source-code", &engines).unwrap();
        let health = RuntimeEngineHealth::new();
        let generation = AtomicU64::new(1);
        let mut sink = RecordingStreamSink::default();

        let outcome = synthesize_progressively_with_runtime_fallback_anchored(
            "hello",
            &[],
            &TtsSettings::default(),
            None,
            None,
            &mut route,
            &mut routes,
            &engines,
            &health,
            1,
            &generation,
            None,
            &mut sink,
        );

        assert!(matches!(
            outcome,
            RuntimeProgressiveSynthesisOutcome::Buffered(_)
        ));
        assert_eq!(route.realized, PhysicalVoiceId::new("espeak", "en-us"));
        assert!(sink.starts.is_empty());
        assert!(sink.audio.is_empty());
        assert_eq!(primary.calls.lock().unwrap().len(), 1);
        assert_eq!(fallback.calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn progressive_failure_after_anchors_discards_the_attempt_before_fallback() {
        let mut primary =
            streaming_synthesis_engine("eloquence", "reed", Some(MockFailure::StreamAfterMarkers));
        Arc::get_mut(&mut primary)
            .unwrap()
            .descriptor
            .capabilities
            .markers
            .requested_anchors = omnivox_tts::contracts::AnchorSupport::Exact;
        let fallback = synthesis_engine("espeak", "en-us", None);
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&primary) as Arc<dyn TtsEngine>)
            .unwrap();
        engines
            .register(Arc::clone(&fallback) as Arc<dyn TtsEngine>)
            .unwrap();
        let mut routes = snapshot(
            &engines,
            definition(vec![exact("eloquence", "reed"), exact("espeak", "en-us")]),
            FallbackPolicy::default(),
        );
        let mut route = routes.initial_route("source-code", &engines).unwrap();
        let health = RuntimeEngineHealth::new();
        let generation = AtomicU64::new(1);
        let mut sink = RecordingStreamSink::default();
        let anchors = [RequestedAnchor::new(
            "cue",
            0,
            omnivox_tts::AnchorAffinity::Before,
        )];

        let outcome = synthesize_progressively_with_runtime_fallback_anchored(
            "hello",
            &anchors,
            &TtsSettings::default(),
            None,
            None,
            &mut route,
            &mut routes,
            &engines,
            &health,
            1,
            &generation,
            None,
            &mut sink,
        );

        assert!(matches!(
            outcome,
            RuntimeProgressiveSynthesisOutcome::Buffered(_)
        ));
        assert!(sink.starts.is_empty());
        assert!(sink.anchors.is_empty());
        assert_eq!(route.realized, PhysicalVoiceId::new("espeak", "en-us"));
    }

    #[test]
    fn progressive_route_buffers_when_requested_anchors_are_not_supported() {
        let engine = streaming_synthesis_engine("streaming", "voice", None);
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&engine) as Arc<dyn TtsEngine>)
            .unwrap();
        let mut routes = snapshot(
            &engines,
            definition(vec![exact("streaming", "voice")]),
            FallbackPolicy::default(),
        );
        let mut route = routes.initial_route("source-code", &engines).unwrap();
        let health = RuntimeEngineHealth::new();
        let generation = AtomicU64::new(1);
        let mut sink = RecordingStreamSink::default();
        let anchors = [RequestedAnchor::new(
            "cue",
            0,
            omnivox_tts::AnchorAffinity::Before,
        )];

        let outcome = synthesize_progressively_with_runtime_fallback_anchored(
            "hello",
            &anchors,
            &TtsSettings::default(),
            None,
            None,
            &mut route,
            &mut routes,
            &engines,
            &health,
            1,
            &generation,
            None,
            &mut sink,
        );

        let RuntimeProgressiveSynthesisOutcome::Buffered(result) = outcome else {
            panic!("anchorless progressive route did not use buffered synthesis");
        };
        assert!(sink.starts.is_empty());
        assert!(sink.audio.is_empty());
        assert_eq!(result.anchors.len(), 1);
        assert_eq!(
            result.anchors[0].resolution,
            omnivox_tts::AnchorResolution::Omitted
        );
        assert_eq!(engine.calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn progressive_consumer_failure_preserves_engine_health_and_next_request() {
        struct FailingSink(&'static str);
        impl SynthesisStreamSink for FailingSink {
            fn start(&mut self, _: SynthesisStreamStart) -> Result<(), TtsError> {
                self.result("start")
            }
            fn audio(&mut self, _: AudioBuffer) -> Result<(), TtsError> {
                self.result("audio")
            }
            fn markers(
                &mut self,
                _: Vec<SynthesisMarker>,
                _: Vec<ResolvedAnchor>,
            ) -> Result<(), TtsError> {
                self.result("markers")
            }
        }
        impl FailingSink {
            fn result(&self, phase: &str) -> Result<(), TtsError> {
                if self.0 == phase {
                    Err(TtsError::SynthesisFailed(
                        "injected playback failure".into(),
                    ))
                } else {
                    Ok(())
                }
            }
        }
        for phase in ["start", "audio", "markers"] {
            let primary =
                streaming_synthesis_engine("dectalk", "paul", Some(MockFailure::StreamWithMarkers));
            let fallback = synthesis_engine("espeak", "en-us", None);
            let mut engines = EngineRegistry::new();
            engines
                .register(primary.clone() as Arc<dyn TtsEngine>)
                .unwrap();
            engines
                .register(fallback.clone() as Arc<dyn TtsEngine>)
                .unwrap();
            let mut routes = snapshot(
                &engines,
                definition(vec![exact("dectalk", "paul"), exact("espeak", "en-us")]),
                FallbackPolicy::default(),
            );
            let mut route = routes.initial_route("source-code", &engines).unwrap();
            let health = RuntimeEngineHealth::new();
            let generation = AtomicU64::new(1);
            let outcome = synthesize_progressively_with_runtime_fallback_anchored(
                "hello",
                &[],
                &TtsSettings::default(),
                None,
                None,
                &mut route,
                &mut routes,
                &engines,
                &health,
                1,
                &generation,
                None,
                &mut FailingSink(phase),
            );
            assert!(
                matches!(outcome, RuntimeProgressiveSynthesisOutcome::Failed),
                "{phase}"
            );
            assert!(fallback.calls.lock().unwrap().is_empty());
            assert!(
                health
                    .snapshot(engines.generation(), engines.inventory())
                    .engines
                    .iter()
                    .all(|engine| matches!(engine.health, EngineHealth::Healthy)),
                "{phase}"
            );
            let mut sink = RecordingStreamSink::default();
            let outcome = synthesize_progressively_with_runtime_fallback_anchored(
                "fresh speech",
                &[],
                &TtsSettings::default(),
                None,
                None,
                &mut route,
                &mut routes,
                &engines,
                &health,
                1,
                &generation,
                None,
                &mut sink,
            );
            assert!(
                matches!(outcome, RuntimeProgressiveSynthesisOutcome::Streamed(_)),
                "{phase}"
            );
            assert_eq!(route.realized.engine_id, "dectalk");
            assert_eq!(sink.audio.len(), 1);
            assert!(fallback.calls.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn progressive_failure_after_audio_does_not_splice_a_fallback() {
        let primary = streaming_synthesis_engine(
            "tgspeechbox",
            "en-us:adam",
            Some(MockFailure::StreamAfterAudio),
        );
        let fallback = synthesis_engine("espeak", "en-us", None);
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&primary) as Arc<dyn TtsEngine>)
            .unwrap();
        engines
            .register(Arc::clone(&fallback) as Arc<dyn TtsEngine>)
            .unwrap();
        let mut routes = snapshot(
            &engines,
            definition(vec![
                exact("tgspeechbox", "en-us:adam"),
                exact("espeak", "en-us"),
            ]),
            FallbackPolicy::default(),
        );
        let mut route = routes.initial_route("source-code", &engines).unwrap();
        let health = RuntimeEngineHealth::new();
        let generation = AtomicU64::new(1);
        let mut sink = RecordingStreamSink::default();

        let outcome = synthesize_progressively_with_runtime_fallback_anchored(
            "hello",
            &[],
            &TtsSettings::default(),
            None,
            None,
            &mut route,
            &mut routes,
            &engines,
            &health,
            1,
            &generation,
            None,
            &mut sink,
        );

        assert!(matches!(
            outcome,
            RuntimeProgressiveSynthesisOutcome::Failed
        ));
        assert_eq!(route.realized.engine_id, "tgspeechbox");
        assert_eq!(sink.audio.len(), 1);
        assert_eq!(primary.calls.lock().unwrap().len(), 1);
        assert!(fallback.calls.lock().unwrap().is_empty());
    }

    #[test]
    fn invalid_parameters_are_not_retried_or_marked_failed() {
        let mut engines = EngineRegistry::new();
        register_engine(&mut engines, "dectalk", &["paul"]);
        let mut routes = snapshot(
            &engines,
            definition(vec![exact("dectalk", "paul")]),
            FallbackPolicy::default(),
        );
        let initial = routes.initial_route("source-code", &engines).unwrap();

        assert!(matches!(
            routes.reroute_after_failure(
                &initial,
                &TtsError::InvalidParameter("rate".to_owned()),
                &engines,
                None,
            ),
            RuntimeReroute::NotRetryable
        ));
        assert_eq!(
            routes
                .initial_route("source-code", &engines)
                .unwrap()
                .realized,
            initial.realized
        );
    }

    #[test]
    fn fallback_exhaustion_is_explicit() {
        let mut engines = EngineRegistry::new();
        register_engine(&mut engines, "dectalk", &["paul"]);
        let mut routes = snapshot(
            &engines,
            definition(vec![exact("dectalk", "paul")]),
            FallbackPolicy::default(),
        );
        let initial = routes.initial_route("source-code", &engines).unwrap();

        let RuntimeReroute::Exhausted(error) =
            routes.reroute_after_failure(&initial, &TtsError::NotAvailable, &engines, None)
        else {
            panic!("missing fallback was not reported as exhausted");
        };
        assert!(error.contains("no usable physical voice"));
    }

    #[test]
    fn repertoire_routing_preserves_unicode_text_and_anchors_on_fallback() {
        let helper =
            synthesis_engine_with_repertoire("eloquence", "v1", TextRepertoire::Windows1252);
        let unicode = synthesis_engine_with_repertoire("espeak", "en-us", TextRepertoire::Unicode);
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&helper) as Arc<dyn TtsEngine>)
            .unwrap();
        engines
            .register(Arc::clone(&unicode) as Arc<dyn TtsEngine>)
            .unwrap();
        let mut routes = snapshot(
            &engines,
            definition(vec![exact("eloquence", "v1")]),
            FallbackPolicy {
                fallback_engines: vec!["espeak".to_owned()],
                ..FallbackPolicy::default()
            },
        );
        let mut route = routes.initial_route("source-code", &engines).unwrap();
        let health = RuntimeEngineHealth::new();
        let counter = AtomicU64::new(11);
        let text = "Élan 日本 👋 e\u{301}";
        let anchors = vec![
            RequestedAnchor::new("start", 0, omnivox_tts::AnchorAffinity::Before),
            RequestedAnchor::new("cjk", 6, omnivox_tts::AnchorAffinity::Before),
            RequestedAnchor::new("end", text.len() as u32, omnivox_tts::AnchorAffinity::After),
        ];

        let outcome = synthesize_with_runtime_fallback_anchored(
            text,
            &anchors,
            &TtsSettings::default(),
            &mut route,
            &mut routes,
            &engines,
            &health,
            11,
            &counter,
            None,
        );

        let RuntimeSynthesisOutcome::Ready(result) = outcome else {
            panic!("Unicode-capable fallback did not synthesize the chunk");
        };
        assert_eq!(
            result.actual_voice,
            Some(PhysicalVoiceId::new("espeak", "en-us"))
        );
        assert_eq!(route.realized, PhysicalVoiceId::new("espeak", "en-us"));
        assert!(helper.calls.lock().unwrap().is_empty());
        assert_eq!(
            *unicode.calls.lock().unwrap(),
            [(text.to_owned(), "en-us".to_owned())]
        );
        assert_eq!(*unicode.anchors.lock().unwrap(), [anchors]);
        assert!(matches!(
            routes
                .inventory
                .iter()
                .find(|engine| engine.id == "eloquence")
                .unwrap()
                .health,
            EngineHealth::Healthy
        ));
    }

    #[test]
    fn repertoire_fallback_uses_the_script_on_the_selected_engine_only() {
        use omnivox_tts::resolver::language::{LanguageMatch, LanguageTier};
        let helper =
            synthesis_engine_with_repertoire("eloquence", "v1", TextRepertoire::Windows1252);
        let mut unicode =
            synthesis_engine_with_repertoire("espeak", "english", TextRepertoire::Unicode);
        let engine = &mut Arc::get_mut(&mut unicode).unwrap().descriptor;
        for (id, tag) in [
            ("pinyin", "cmn-Latn-pinyin"),
            ("mandarin", "cmn"),
            ("japanese", "ja-JP"),
            ("korean", "ko"),
        ] {
            let mut voice = engine.voices[0].clone();
            voice.id.voice_id = id.into();
            voice.language = Some(tag.into());
            engine.voices.push(voice);
        }
        let mut engines = EngineRegistry::new();
        engines.register(helper.clone()).unwrap();
        engines.register(unicode.clone()).unwrap();
        let policy = FallbackPolicy {
            fallback_engines: vec!["espeak".into()],
            ..Default::default()
        };
        let mut reading = definition(vec![exact("eloquence", "v1")]);
        reading.id = "default".into();
        let mut routes = snapshot(&engines, reading.clone(), policy.clone());
        let mut route = routes.initial_route("default", &engines).unwrap();
        for (text, expected) in [
            ("中", "mandarin"),
            ("中文", "mandarin"),
            ("中文。", "mandarin"),
            ("「日本語です」", "japanese"),
            ("한글", "korean"),
            ("resume", "v1"),
            ("🙂", "english"),
        ] {
            let outcome = synthesize_with_runtime_fallback(
                text,
                &TtsSettings::default(),
                &mut route,
                &mut routes,
                &engines,
                &RuntimeEngineHealth::new(),
                0,
                &AtomicU64::new(0),
                None,
            );
            assert!(matches!(outcome, RuntimeSynthesisOutcome::Ready(_)));
            assert_eq!(route.realized.voice_id, expected, "{text}");
        }
        assert_eq!(
            unicode.calls.lock().unwrap()[0],
            ("中".into(), "mandarin".into())
        );
        assert_eq!(
            *helper.calls.lock().unwrap(),
            [("resume".into(), "v1".into())]
        );

        let mandarin = routes.route_for_text(&route, "中", &engines).unwrap();
        let Ok(retry) = select_retry(
            &mandarin,
            &mut routes.clone(),
            &engines,
            &TtsError::VoiceNotFound("missing".into()),
            1,
            "中",
        ) else {
            panic!("missing ordinary fallback")
        };
        assert_eq!(retry.realized.voice_id, "english");

        routes.set_language(
            LanguageRequest {
                requested: "ja".into(),
                on_missing: MissingLanguage::Pause,
                tiers: vec![LanguageTier {
                    tag: "ja".into(),
                    matching: LanguageMatch::Range,
                    voices: vec![],
                }],
            },
            33,
        );
        let selected = routes.route_for_text(&route, "日本", &engines).unwrap();
        assert_eq!(selected.realized.voice_id, "japanese");

        reading.preferences.push(exact("espeak", "english"));
        let pinned = snapshot(&engines, reading, policy);
        let selected = pinned.route_for_text(&route, "中文", &engines).unwrap();
        assert_eq!(selected.realized.voice_id, "english");
    }

    #[test]
    fn clarus_routes_by_language_pack_without_disabling_other_choices() {
        use omnivox_tts::resolver::language::{LanguageMatch, LanguageTier};
        let en = "en-us:adult-male-1";
        let ja = "ja-jp:adult-male-1";
        let ko = "ko-kr:adult-male-1";
        let zh = "zh-tw:adult-male-1";
        let mut clarus = synthesis_engine_with_repertoire("clarus", en, TextRepertoire::Unicode);
        let engine = &mut Arc::get_mut(&mut clarus).unwrap().descriptor;
        for (id, tag) in [(ja, "ja-JP"), (ko, "ko-KR"), (zh, "zh-TW")] {
            let mut voice = engine.voices[0].clone();
            voice.id.voice_id = id.into();
            voice.language = Some(tag.into());
            engine.voices.push(voice);
        }
        let mut engines = EngineRegistry::new();
        engines.register(clarus).unwrap();
        register_engine(&mut engines, "espeak", &["en"]);
        let mut reading = definition(vec![
            exact("clarus", en),
            exact("clarus", ja),
            exact("clarus", ko),
            exact("clarus", zh),
        ]);
        reading.id = "default".into();
        let routes = snapshot(&engines, reading.clone(), FallbackPolicy::default());
        let mut route = routes.initial_route("default", &engines).unwrap();
        for (text, expected) in [
            ("café", en),
            ("東京です", ja),
            ("안녕하세요", ko),
            ("東京", ja),
            ("ｶﾀｶﾅ", ja),
            ("resume", en),
        ] {
            route = routes.route_for_text(&route, text, &engines).unwrap();
            assert_eq!(
                route.realized,
                PhysicalVoiceId::new("clarus", expected),
                "{text}"
            );
        }
        for (id, supported, unsupported) in [
            (en, "e\u{301}lan", "中文"),
            (ja, "東京", "한글"),
            (ko, "서울 漢字", "カナ"),
            (zh, "中文", "かな"),
        ] {
            reading.preferences = vec![exact("clarus", id)];
            let exact = snapshot(&engines, reading.clone(), FallbackPolicy::default());
            let route = exact.initial_route("default", &engines).unwrap();
            assert!(
                exact.route_for_text(&route, unsupported, &engines).is_err(),
                "{id}"
            );
            let restored = exact.route_for_text(&route, supported, &engines).unwrap();
            assert_eq!(restored.realized.voice_id, id);
        }

        // An explicit reading language overrides the default reading for Han.
        let mut requested = routes;
        requested.set_language(
            LanguageRequest {
                requested: "zh-TW".into(),
                on_missing: MissingLanguage::Pause,
                tiers: vec![LanguageTier {
                    tag: "zh-TW".into(),
                    matching: LanguageMatch::Exact,
                    voices: vec![PhysicalVoiceId::new("clarus", zh)],
                }],
            },
            21,
        );
        let route = requested.initial_route("default", &engines).unwrap();
        assert_eq!(
            requested
                .route_for_text(&route, "東京", &engines)
                .unwrap()
                .realized
                .voice_id,
            zh
        );
        assert!(requested
            .route_for_text(&route, "안녕하세요", &engines)
            .is_err());
    }

    #[test]
    fn repertoire_routing_returns_to_preferred_engine_for_compatible_text() {
        let helper =
            synthesis_engine_with_repertoire("eloquence", "v1", TextRepertoire::Windows1252);
        let unicode = synthesis_engine_with_repertoire("espeak", "en-us", TextRepertoire::Unicode);
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&helper) as Arc<dyn TtsEngine>)
            .unwrap();
        engines
            .register(Arc::clone(&unicode) as Arc<dyn TtsEngine>)
            .unwrap();
        let mut routes = snapshot(
            &engines,
            definition(vec![exact("eloquence", "v1")]),
            FallbackPolicy {
                fallback_engines: vec!["espeak".to_owned()],
                ..FallbackPolicy::default()
            },
        );
        let mut route = routes.initial_route("source-code", &engines).unwrap();
        let health = RuntimeEngineHealth::new();
        let counter = AtomicU64::new(3);

        let unicode_outcome = synthesize_with_runtime_fallback(
            "日本",
            &TtsSettings::default(),
            &mut route,
            &mut routes,
            &engines,
            &health,
            3,
            &counter,
            None,
        );
        assert!(matches!(unicode_outcome, RuntimeSynthesisOutcome::Ready(_)));
        assert_eq!(route.realized.engine_id, "espeak");

        let compatible_outcome = synthesize_with_runtime_fallback(
            "Élan — €",
            &TtsSettings::default(),
            &mut route,
            &mut routes,
            &engines,
            &health,
            3,
            &counter,
            None,
        );
        assert!(matches!(
            compatible_outcome,
            RuntimeSynthesisOutcome::Ready(_)
        ));
        assert_eq!(route.realized.engine_id, "eloquence");
        assert_eq!(helper.calls.lock().unwrap().len(), 1);
        assert_eq!(unicode.calls.lock().unwrap().len(), 1);
    }

    #[test]
    fn repertoire_routing_fails_without_calling_an_incapable_engine() {
        let helper = synthesis_engine_with_repertoire("dectalk", "paul", TextRepertoire::Iso8859_1);
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&helper) as Arc<dyn TtsEngine>)
            .unwrap();
        let mut routes = snapshot(
            &engines,
            definition(vec![exact("dectalk", "paul")]),
            FallbackPolicy::default(),
        );
        let mut route = routes.initial_route("source-code", &engines).unwrap();
        let health = RuntimeEngineHealth::new();
        let counter = AtomicU64::new(5);

        let outcome = synthesize_with_runtime_fallback(
            "emoji 👋",
            &TtsSettings::default(),
            &mut route,
            &mut routes,
            &engines,
            &health,
            5,
            &counter,
            None,
        );

        assert!(matches!(outcome, RuntimeSynthesisOutcome::Exhausted));
        assert!(helper.calls.lock().unwrap().is_empty());
        assert!(matches!(routes.inventory[0].health, EngineHealth::Healthy));
    }

    #[test]
    fn language_exhaustion_governs_retry_after_a_real_synthesis_failure() {
        use omnivox_tts::resolver::language::{LanguageMatch, LanguageTier};
        for mode in [MissingLanguage::Pause, MissingLanguage::Usual] {
            let mut french =
                synthesis_engine("fr-engine", "fr-voice", Some(MockFailure::Synthesis));
            Arc::get_mut(&mut french).unwrap().descriptor.voices[0].language = Some("fr-FR".into());
            let usual = synthesis_engine("en-engine", "en-voice", None);
            let mut engines = EngineRegistry::new();
            for engine in [&french, &usual] {
                engines
                    .register(Arc::clone(engine) as Arc<dyn TtsEngine>)
                    .unwrap();
            }
            let mut reading = definition(vec![exact("en-engine", "en-voice")]);
            reading.id = "default".into();
            let mut routes = snapshot(&engines, reading, FallbackPolicy::default());
            routes.set_language(
                LanguageRequest {
                    requested: "fr".into(),
                    on_missing: mode,
                    tiers: vec![LanguageTier {
                        tag: "fr".into(),
                        matching: LanguageMatch::Range,
                        voices: vec![],
                    }],
                },
                71,
            );
            routes.replace_inventory(engines.inventory());
            let mut route = routes.initial_route("default", &engines).unwrap();
            assert_eq!(route.realized.voice_id, "fr-voice");
            let result = synthesize_with_runtime_fallback(
                "bonjour",
                &TtsSettings::default(),
                &mut route,
                &mut routes,
                &engines,
                &RuntimeEngineHealth::new(),
                0,
                &AtomicU64::new(0),
                None,
            );
            assert_eq!(french.calls.lock().unwrap().len(), 1);
            match mode {
                MissingLanguage::Pause => {
                    assert!(matches!(result, RuntimeSynthesisOutcome::Exhausted));
                    assert!(usual.calls.lock().unwrap().is_empty());
                }
                MissingLanguage::Usual => {
                    assert!(matches!(result, RuntimeSynthesisOutcome::Ready(_)));
                    assert_eq!(
                        *usual.calls.lock().unwrap(),
                        [("bonjour".into(), "en-voice".into())]
                    );
                }
            }
        }
    }

    #[test]
    fn routed_failure_retries_the_same_chunk_on_the_fallback_engine() {
        let primary = synthesis_engine("dectalk", "paul", Some(MockFailure::Synthesis));
        let fallback = synthesis_engine("espeak", "en-us", None);
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&primary) as Arc<dyn TtsEngine>)
            .unwrap();
        engines
            .register(Arc::clone(&fallback) as Arc<dyn TtsEngine>)
            .unwrap();
        let mut routes = snapshot(
            &engines,
            definition(vec![exact("dectalk", "paul")]),
            FallbackPolicy {
                fallback_engines: vec!["espeak".to_owned()],
                ..FallbackPolicy::default()
            },
        );
        let mut route = routes.initial_route("source-code", &engines).unwrap();
        let health = RuntimeEngineHealth::new();
        let counter = AtomicU64::new(7);

        let outcome = synthesize_with_runtime_fallback(
            "same chunk",
            &TtsSettings::default(),
            &mut route,
            &mut routes,
            &engines,
            &health,
            7,
            &counter,
            None,
        );

        assert!(matches!(outcome, RuntimeSynthesisOutcome::Ready(_)));
        assert_eq!(route.realized, PhysicalVoiceId::new("espeak", "en-us"));
        assert_eq!(
            *primary.calls.lock().unwrap(),
            [("same chunk".to_owned(), "paul".to_owned())]
        );
        assert_eq!(
            *fallback.calls.lock().unwrap(),
            [("same chunk".to_owned(), "en-us".to_owned())]
        );

        let runtime_inventory = health.snapshot(engines.generation(), engines.inventory());
        let mut next_routes = snapshot(
            &engines,
            definition(vec![exact("dectalk", "paul")]),
            FallbackPolicy {
                fallback_engines: vec!["espeak".to_owned()],
                ..FallbackPolicy::default()
            },
        );
        next_routes.replace_inventory(runtime_inventory.engines);
        assert_eq!(
            next_routes
                .initial_route("source-code", &engines)
                .unwrap()
                .realized,
            PhysicalVoiceId::new("espeak", "en-us")
        );
    }

    #[test]
    fn temporary_unavailability_falls_back_without_opening_a_circuit() {
        let primary = synthesis_engine(
            "eloquence",
            "reed",
            Some(MockFailure::NotAvailableOnce(AtomicUsize::new(1))),
        );
        let fallback = synthesis_engine("espeak", "en-us", None);
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&primary) as Arc<dyn TtsEngine>)
            .unwrap();
        engines
            .register(Arc::clone(&fallback) as Arc<dyn TtsEngine>)
            .unwrap();
        let policy = FallbackPolicy {
            fallback_engines: vec!["espeak".to_owned()],
            ..FallbackPolicy::default()
        };
        let health = RuntimeEngineHealth::new();
        let counter = AtomicU64::new(11);
        let mut first_routes = snapshot(
            &engines,
            definition(vec![exact("eloquence", "reed")]),
            policy.clone(),
        );
        let mut first_route = first_routes.initial_route("source-code", &engines).unwrap();

        let first = synthesize_with_runtime_fallback(
            "temporarily blocked",
            &TtsSettings::default(),
            &mut first_route,
            &mut first_routes,
            &engines,
            &health,
            11,
            &counter,
            None,
        );

        assert!(matches!(first, RuntimeSynthesisOutcome::Ready(_)));
        assert_eq!(first_route.realized.engine_id, "espeak");
        let runtime_inventory = health.snapshot(engines.generation(), engines.inventory());
        assert!(matches!(
            runtime_inventory
                .engines
                .iter()
                .find(|engine| engine.id == "eloquence")
                .unwrap()
                .health,
            EngineHealth::Healthy
        ));

        let mut next_routes = snapshot(
            &engines,
            definition(vec![exact("eloquence", "reed")]),
            policy,
        );
        next_routes.replace_inventory(runtime_inventory.engines);
        let mut next_route = next_routes.initial_route("source-code", &engines).unwrap();
        let next = synthesize_with_runtime_fallback(
            "retry immediately",
            &TtsSettings::default(),
            &mut next_route,
            &mut next_routes,
            &engines,
            &health,
            11,
            &counter,
            None,
        );

        assert!(matches!(next, RuntimeSynthesisOutcome::Ready(_)));
        assert_eq!(next_route.realized.engine_id, "eloquence");
        assert_eq!(primary.calls.lock().unwrap().len(), 2);
        assert_eq!(fallback.calls.lock().unwrap().len(), 1);
        assert_eq!(primary.recovery_preparations.load(Ordering::Acquire), 0);
    }

    #[test]
    fn implicit_legacy_route_falls_back_without_reporting_a_logical_voice() {
        let primary = synthesis_engine("eloquence", "reed", Some(MockFailure::Synthesis));
        let fallback = synthesis_engine("espeak", "en-us", None);
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&primary) as Arc<dyn TtsEngine>)
            .unwrap();
        engines
            .register(Arc::clone(&fallback) as Arc<dyn TtsEngine>)
            .unwrap();
        let mut routes = snapshot(
            &engines,
            definition(Vec::new()),
            FallbackPolicy {
                fallback_engines: vec!["espeak".to_owned()],
                ..FallbackPolicy::default()
            },
        );
        let mut route = routes
            .initial_legacy_route(PhysicalVoiceId::new("eloquence", "reed"), &engines)
            .unwrap();
        let health = RuntimeEngineHealth::new();
        let counter = AtomicU64::new(3);

        let outcome = synthesize_with_runtime_fallback(
            "plain speech",
            &TtsSettings::default(),
            &mut route,
            &mut routes,
            &engines,
            &health,
            3,
            &counter,
            None,
        );

        assert!(matches!(outcome, RuntimeSynthesisOutcome::Ready(_)));
        assert_eq!(route.realized, PhysicalVoiceId::new("espeak", "en-us"));
        assert_eq!(*primary.logical_voice_ids.lock().unwrap(), [None]);
        assert_eq!(*fallback.logical_voice_ids.lock().unwrap(), [None]);
    }

    #[test]
    fn successful_recovery_probe_prepares_engine_and_restores_primary_route() {
        let primary = synthesis_engine(
            "dectalk",
            "paul",
            Some(MockFailure::SynthesisOnce(AtomicUsize::new(1))),
        );
        let fallback = synthesis_engine("espeak", "en-us", None);
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&primary) as Arc<dyn TtsEngine>)
            .unwrap();
        engines
            .register(Arc::clone(&fallback) as Arc<dyn TtsEngine>)
            .unwrap();
        let policy = FallbackPolicy {
            fallback_engines: vec!["espeak".to_owned()],
            ..FallbackPolicy::default()
        };
        let health = RuntimeEngineHealth::new();
        let counter = AtomicU64::new(9);
        let mut failed_routes = snapshot(
            &engines,
            definition(vec![exact("dectalk", "paul")]),
            policy.clone(),
        );
        let mut failed_route = failed_routes
            .initial_route("source-code", &engines)
            .unwrap();

        let first = synthesize_with_runtime_fallback(
            "first chunk",
            &TtsSettings::default(),
            &mut failed_route,
            &mut failed_routes,
            &engines,
            &health,
            9,
            &counter,
            None,
        );
        assert!(matches!(first, RuntimeSynthesisOutcome::Ready(_)));
        assert_eq!(failed_route.realized.engine_id, "espeak");

        health.request_probe("dectalk").unwrap();
        let runtime_inventory = health.snapshot(engines.generation(), engines.inventory());
        let mut probe_routes =
            snapshot(&engines, definition(vec![exact("dectalk", "paul")]), policy);
        probe_routes.replace_inventory(runtime_inventory.engines);
        let mut probe_route = probe_routes.initial_route("source-code", &engines).unwrap();
        assert_eq!(probe_route.realized.engine_id, "dectalk");

        let probe = synthesize_with_runtime_fallback(
            "probe chunk",
            &TtsSettings::default(),
            &mut probe_route,
            &mut probe_routes,
            &engines,
            &health,
            9,
            &counter,
            None,
        );

        assert!(matches!(probe, RuntimeSynthesisOutcome::Ready(_)));
        assert_eq!(probe_route.realized.engine_id, "dectalk");
        assert_eq!(primary.recovery_preparations.load(Ordering::Acquire), 1);
        let restored = health.snapshot(engines.generation(), engines.inventory());
        assert!(matches!(restored.engines[0].health, EngineHealth::Healthy));
    }

    #[test]
    fn routed_synthesis_never_exceeds_the_attempt_limit() {
        let mut engines = EngineRegistry::new();
        let mut mocks = Vec::new();
        let mut preferences = Vec::new();
        for index in 0..=MAX_RUNTIME_SYNTHESIS_ATTEMPTS {
            let engine_id = format!("engine-{index}");
            let voice_id = format!("voice-{index}");
            let engine = synthesis_engine(&engine_id, &voice_id, Some(MockFailure::Synthesis));
            engines
                .register(Arc::clone(&engine) as Arc<dyn TtsEngine>)
                .unwrap();
            preferences.push(exact(&engine_id, &voice_id));
            mocks.push(engine);
        }
        let mut routes = snapshot(&engines, definition(preferences), FallbackPolicy::default());
        let mut route = routes.initial_route("source-code", &engines).unwrap();
        let health = RuntimeEngineHealth::new();
        let counter = AtomicU64::new(3);

        let outcome = synthesize_with_runtime_fallback(
            "bounded chunk",
            &TtsSettings::default(),
            &mut route,
            &mut routes,
            &engines,
            &health,
            3,
            &counter,
            None,
        );

        assert!(matches!(outcome, RuntimeSynthesisOutcome::Exhausted));
        assert_eq!(
            mocks
                .iter()
                .map(|engine| engine.calls.lock().unwrap().len())
                .sum::<usize>(),
            MAX_RUNTIME_SYNTHESIS_ATTEMPTS
        );
        assert!(mocks[MAX_RUNTIME_SYNTHESIS_ATTEMPTS]
            .calls
            .lock()
            .unwrap()
            .is_empty());
    }

    #[test]
    fn cancellation_after_a_failed_attempt_prevents_the_retry() {
        let counter = AtomicU64::new(11);
        let cancellation = SynthesisCancellationToken::new();
        let primary = synthesis_engine(
            "dectalk",
            "paul",
            Some(MockFailure::SynthesisAndCancel(cancellation.clone())),
        );
        let fallback = synthesis_engine("espeak", "en-us", None);
        let mut engines = EngineRegistry::new();
        engines
            .register(Arc::clone(&primary) as Arc<dyn TtsEngine>)
            .unwrap();
        engines
            .register(Arc::clone(&fallback) as Arc<dyn TtsEngine>)
            .unwrap();
        let mut routes = snapshot(
            &engines,
            definition(vec![exact("dectalk", "paul")]),
            FallbackPolicy {
                fallback_engines: vec!["espeak".to_owned()],
                ..FallbackPolicy::default()
            },
        );
        let mut route = routes.initial_route("source-code", &engines).unwrap();
        let health = RuntimeEngineHealth::new();

        let outcome = synthesize_with_runtime_fallback(
            "cancelled chunk",
            &TtsSettings::default(),
            &mut route,
            &mut routes,
            &engines,
            &health,
            11,
            &counter,
            Some(&cancellation),
        );

        assert!(matches!(outcome, RuntimeSynthesisOutcome::Cancelled));
        assert_eq!(primary.calls.lock().unwrap().len(), 1);
        assert!(fallback.calls.lock().unwrap().is_empty());
    }
}
