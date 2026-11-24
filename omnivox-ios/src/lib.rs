//! In-process Omnivox worker owned by one foreground iOS speech lane.
//! The platform supplies physical voices and reports when scheduled audio ends.

mod control;
mod ffi;
mod loudness;
mod mix;
mod presentation;
mod timeline;
use omnivox_core::text;
use std::sync::Arc;

use omnivox_core::command::{parse_finite_float, parse_silence_duration};
use omnivox_core::queue::PendingBatch;
use omnivox_core::{
    parse_command, parse_tone_arguments, CommandId, PunctuationLevel, QueueItem, TonePlacement,
    TtsState,
};
use omnivox_tts::contracts::*;
use omnivox_tts::logical_voices::{LogicalVoiceBinding, LogicalVoiceRegistry};
use omnivox_tts::routing_policy::RoutingPolicyRegistry;
use omnivox_tts::TtsSettings;
use serde::Serialize;

const ENGINE: &str = "ios";
const RECORD_LIMIT: usize = 512 * 1024;

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Item {
    Speech {
        text: String,
        voice: Option<String>,
        rate: f32,
        pitch: f32,
        gain: f32,
        #[serde(skip_serializing_if = "Option::is_none")]
        master: Option<f32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        channel: Option<omnivox_core::ChannelMode>,
        #[serde(skip_serializing_if = "Option::is_none")]
        effects: Option<String>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        marks: Vec<timeline::PositionedTone>,
        #[serde(rename = "startMarker", skip_serializing_if = "Option::is_none")]
        start_marker: Option<String>,
    },
    Tone {
        hz: f32,
        ms: u32,
        gain: f32,
        placement: Placement,
        #[serde(skip_serializing_if = "Option::is_none")]
        recipe: Option<String>,
    },
    Silence {
        ms: u32,
    },
    Sound {
        path: String,
        gain: f32,
    },
}

impl Item {
    fn mark_start(
        &mut self,
        dispatch_id: u64,
        utterance_id: u64,
        logical: Option<&str>,
    ) -> Option<()> {
        use omnivox_tts::marker_protocol::{
            format_marker_event, MarkerEvent, MarkerEventEnvelope, MARKER_PROTOCOL_VERSION,
        };
        let Self::Speech {
            text,
            voice,
            start_marker,
            ..
        } = self
        else {
            return None;
        };
        let line = format_marker_event(&MarkerEventEnvelope {
            protocol_version: MARKER_PROTOCOL_VERSION,
            dispatch_id,
            sequence: utterance_id,
            event: MarkerEvent::UtteranceStarted {
                utterance_id,
                text: text.clone(),
                engine_id: ENGINE.into(),
                actual_voice: voice.as_ref().map(|v| PhysicalVoiceId::new(ENGINE, v)),
                logical_voice_id: logical.map(str::to_owned),
                sample_rate: 44100,
                frame_count: 0,
            },
        })
        .ok()?;
        if line.len() + 2 > RECORD_LIMIT {
            return None;
        }
        *start_marker = Some(line);
        Some(())
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case")]
enum Placement {
    Independent,
    Insert,
    Overlay,
}
impl From<TonePlacement> for Placement {
    fn from(value: TonePlacement) -> Self {
        match value {
            TonePlacement::Independent => Self::Independent,
            TonePlacement::Insert => Self::Insert,
            TonePlacement::Overlay => Self::Overlay,
        }
    }
}

#[derive(Serialize)]
struct Receipts {
    completed: String,
    failed: String,
    cancelled: String,
}

impl Receipts {
    fn tracked(id: u64) -> Self {
        let line = |status| format!("__EMACSVOX_TRACKED__ {id} {status}");
        Self {
            completed: line("completed"),
            failed: line("failed"),
            cancelled: line("cancelled"),
        }
    }
}

#[derive(Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Output {
    Reply {
        line: String,
    },
    Batch {
        items: Vec<Item>,
        receipts: Option<Receipts>,
    },
    Immediate {
        item: Item,
    },
    Preview {
        bytes: usize,
    },
    Timeline {
        interrupt: bool,
        key: Option<String>,
        bytes: usize,
        receipts: Receipts,
    },
    Stop,
    Exit,
}

pub struct Worker {
    timelines: presentation::Inbox,
    pending: PendingBatch,
    state: TtsState,
    engine: Arc<EngineDescriptor>,
    health: Arc<omnivox_tts::health::RuntimeEngineHealth>,
    binding_health_generation: u64,
    route_snapshot_bytes: usize,
    inventory_generation: u64,
    logical: Arc<LogicalVoiceRegistry>,
    policy: RoutingPolicyRegistry,
}

impl Worker {
    fn new() -> Self {
        Self {
            timelines: Default::default(),
            pending: PendingBatch::default(),
            state: TtsState::from_speech_defaults(std::sync::Arc::new(
                omnivox_core::settings::SpeechDefaults {
                    rate: 1.5,
                    ..Default::default()
                },
            )),
            engine: Arc::new(control::engine()),
            health: Default::default(),
            binding_health_generation: 0,
            route_snapshot_bytes: 0,
            inventory_generation: 0,
            logical: Default::default(),
            policy: RoutingPolicyRegistry::new(ENGINE),
        }
    }

    fn voice_id(&self, requested: &str) -> Option<String> {
        if self.engine_disabled() {
            return None;
        }
        self.engine
            .voice(requested)
            .map(|v| v.id.voice_id)
            .or_else(|| self.engine.default_voice_id.clone())
    }

    fn engine_disabled(&self) -> bool {
        self.policy
            .policy()
            .disabled_engine_ids
            .iter()
            .any(|id| id == ENGINE)
    }

    fn speech(
        &self,
        text: String,
        settings: &TtsSettings,
        effects: Option<&PostSynthesisStyle>,
    ) -> Item {
        let channel = self.state.speech_routing.channel_mode;
        Item::Speech {
            text,
            voice: self.voice_id(&settings.voice),
            rate: settings.rate.clamp(0.0, 2.0),
            pitch: settings.pitch.clamp(0.5, 2.0),
            gain: settings.volume.clamp(0.0, 1.0),
            master: (self.state.voice_volume != 1.0)
                .then_some(self.state.voice_volume.clamp(0.0, 1.0)),
            channel: (channel != omnivox_core::ChannelMode::Both).then_some(channel),
            effects: effects
                .filter(|style| **style != PostSynthesisStyle::default())
                .map(|style| serde_json::to_string(style).expect("numeric voice effects")),
            marks: Vec::new(),
            start_marker: None,
        }
    }

    fn registered_voice(&self, id: Option<&str>) -> (&str, Option<&LogicalVoiceDefinition>) {
        if let Some(id) = id.filter(|id| !self.logical.is_engine_layered(id)) {
            if let Some(LogicalVoiceBinding::Resolved { resolution }) = self
                .logical
                .bindings()
                .iter()
                .find(|b| b.logical_voice_id() == id)
            {
                let style = self.logical.definitions().iter().find(|d| d.id == id);
                return (&resolution.realized.voice_id, style);
            }
        }
        (&self.state.current_voice, None)
    }

    fn logical_settings(
        &self,
        id: Option<&str>,
        override_style: Option<&NormalizedAcss>,
    ) -> TtsSettings {
        let (voice, registered) = self.registered_voice(id);
        let mut settings = synthesis_settings(&self.state, voice);
        if let Some(style) = override_style.or(registered.map(|d| &d.acss)) {
            settings.apply_normalized_acss(style);
        }
        settings
    }

    fn batch(&mut self, id: Option<u64>, marked: bool) -> Option<Output> {
        let receipts = id.map(Receipts::tracked);
        let Ok(items) = self.pending.take() else {
            return receipts.map(|r| Output::Reply { line: r.failed });
        };
        if items.is_empty() {
            return receipts.map(|r| Output::Reply { line: r.completed });
        }
        let state = &self.state;
        let mut physical = self.logical_settings(None, None);
        let mut settings = physical.clone();
        let mut effects = None;
        let mut actions = Vec::with_capacity(items.len());
        let mut utterance_id = 0;
        let mut logical_voice = None;
        for item in items {
            let action = match item {
                QueueItem::Speech(words) => {
                    let prepared = text::prepare_speech_text(&words, state);
                    if !marked {
                        self.speech(prepared.text, &settings, effects)
                    } else {
                        for chunk in
                            text::chunk_prepared_speech(prepared, state.max_chunk_words.get())
                        {
                            if chunk.text.trim().is_empty() {
                                continue;
                            }
                            let mut item = self.speech(chunk.text, &settings, effects);
                            utterance_id += 1;
                            if item
                                .mark_start(id?, utterance_id, logical_voice.as_deref())
                                .is_none()
                            {
                                return receipts.map(|r| Output::Reply { line: r.failed });
                            }
                            actions.push(item);
                        }
                        continue;
                    }
                }
                QueueItem::Code(codes) => {
                    if let Some(id) = text::extract_voice(&codes) {
                        physical.voice = id;
                        settings = physical.clone();
                        effects = None;
                        logical_voice = None;
                    }
                    if let Some(id) = text::extract_logical_voice(&codes) {
                        let (voice, registered) = self.registered_voice(Some(&id));
                        settings = physical.clone();
                        if let Some(definition) = registered {
                            settings.voice = voice.to_owned();
                            settings.apply_normalized_acss(&definition.acss);
                        }
                        effects = registered.map(|d| &d.effects);
                        logical_voice = registered.map(|_| id);
                    }
                    if let Some(value) = text::extract_pitch(&codes) {
                        physical.pitch = value;
                        settings.pitch = value;
                    }
                    continue;
                }
                QueueItem::Tone {
                    frequency,
                    duration,
                    placement,
                } => Item::Tone {
                    hz: frequency,
                    ms: duration,
                    gain: state.tone_volume.clamp(0.0, 1.0),
                    placement: placement.into(),
                    recipe: None,
                },
                QueueItem::Silence { duration } => Item::Silence { ms: duration },
                QueueItem::AudioIcon { path } => Item::Sound {
                    path: path.to_string_lossy().into_owned(),
                    gain: state.sound_volume.clamp(0.0, 1.0),
                },
                QueueItem::ShapedTone { tone, placement } => {
                    let recipe = mix::ToneRecipe {
                        tone,
                        gain: state.tone_volume,
                        channels: state.tone_routing.channel_mode,
                    };
                    Item::Tone {
                        hz: tone.frequency_hz,
                        ms: tone.duration_ms,
                        gain: state.tone_volume,
                        placement: placement.into(),
                        recipe: Some(serde_json::to_string(&recipe).ok()?),
                    }
                }
            };
            actions.push(action);
        }
        Some(Output::Batch {
            items: actions,
            receipts,
        })
    }

    fn record(&mut self, line: &str) -> Option<Output> {
        if line.len() > RECORD_LIMIT || line.contains('\n') {
            return None;
        }
        self.timelines.expire();
        let command = parse_command(line).ok();
        if !matches!(
            command.as_ref().map(|cmd| &cmd.id),
            Some(CommandId::EmacsvoxTimelinePart)
        ) {
            let stopped = matches!(
                command.as_ref().map(|cmd| &cmd.id),
                Some(CommandId::Stop | CommandId::TtsReset | CommandId::TtsExit)
            );
            self.timelines.abort_parts(stopped);
        }
        let cmd = command?;
        if !matches!(
            cmd.id,
            CommandId::Stop | CommandId::TtsReset | CommandId::TtsExit
        ) && self.binding_health_generation != self.health.generation_for(ENGINE)
        {
            self.refresh_voice_bindings();
        }
        let requires_argument = matches!(
            cmd.id,
            CommandId::Queue
                | CommandId::Code
                | CommandId::Letter
                | CommandId::TtsSay
                | CommandId::PlaySound
                | CommandId::AudioIcon
                | CommandId::TtsSetVoice
        );
        if requires_argument && cmd.args.is_none() {
            return None;
        }
        let arg = cmd.args.unwrap_or_default();
        let number = || parse_finite_float(&arg).ok();
        use CommandId::*;
        match cmd.id {
            Queue => {
                self.pending.push(QueueItem::Speech(arg));
            }
            Code => {
                self.pending.push(QueueItem::Code(arg));
            }
            Tone => {
                let tone = parse_tone_arguments(&arg).ok()?;
                self.pending.push(QueueItem::Tone {
                    frequency: tone.frequency_hz,
                    duration: tone.duration_ms,
                    placement: TonePlacement::Independent,
                });
            }
            kind @ (EmacsvoxTimeline | EmacsvoxLetter | EmacsvoxTimelinePart) => {
                return self.timeline_record(&arg, kind);
            }
            EmacsvoxTone => {
                self.pending
                    .push(omnivox_core::tone_command::parse_presentation_tone_item(&arg).ok()?);
            }
            Silence => {
                self.pending.push(QueueItem::Silence {
                    duration: parse_silence_duration(&arg).ok()?,
                });
            }
            AudioIcon => {
                self.pending.push(QueueItem::AudioIcon {
                    path: text::parse_resource_path(&arg).ok()?,
                });
            }
            PlaySound => {
                return Some(Output::Immediate {
                    item: Item::Sound {
                        path: text::parse_resource_path(&arg)
                            .ok()?
                            .to_string_lossy()
                            .into_owned(),
                        gain: self.state.sound_volume.clamp(0.0, 1.0),
                    },
                })
            }
            Dispatch => return self.batch(None, false),
            EmacsvoxTrackedDispatch | EmacsvoxMarkerDispatch => {
                return self.batch(
                    Some(arg.parse::<u64>().ok().filter(|id| *id > 0)?),
                    cmd.id == EmacsvoxMarkerDispatch,
                )
            }
            Stop | TtsReset => {
                self.pending.clear();
                if cmd.id == TtsReset {
                    self.state.reset();
                }
                return Some(Output::Stop);
            }
            Letter | TtsSay | Version => {
                let state = &self.state;
                let mut words = arg;
                let mut settings = synthesis_settings(state, &state.current_voice);
                if cmd.id == Letter {
                    let (spelling, uppercase) = text::prepare_isolated_letter(&words);
                    words = spelling;
                    if uppercase {
                        settings.pitch = state.capital_pitch.pitch_for(ENGINE, settings.pitch);
                    }
                    if let Some(ch) = words.chars().next().filter(|c| c.len_utf8() == words.len()) {
                        if let Some(name) = state
                            .punctuation_tables
                            .spoken_name(ch, PunctuationLevel::All)
                        {
                            words = name.to_string();
                        }
                    }
                    settings.rate = state.character_rate();
                }
                if cmd.id == Version {
                    words = format!("Omnivox {}", env!("CARGO_PKG_VERSION"));
                }
                return Some(Output::Immediate {
                    item: self.speech(words, &settings, None),
                });
            }
            TtsSetVoice => self.state.current_voice = arg,
            TtsSetSpeechRate => self.state.speech_rate = text::normalize_rate(number()?),
            TtsSetPitchMultiplier => self.state.pitch_multiplier = number()?,
            TtsSetCharacterScale => self.state.character_scale = number()?,
            TtsSetVoiceVolume => self.state.voice_volume = number()?,
            TtsSetToneVolume => self.state.tone_volume = number()?,
            TtsSetSoundVolume => self.state.sound_volume = number()?,
            TtsSetSpeechChannel => {
                self.state.speech_routing.channel_mode = omnivox_core::ChannelMode::parse(&arg)?
            }
            TtsSetPunctuationProfile => {
                use omnivox_tts::control::ControlResponse;
                let response = ControlResponse::select_punctuation(&mut self.state, arg);
                if matches!(response, ControlResponse::Error { .. }) {
                    return Some(Output::Reply {
                        line: control::envelope(None, response),
                    });
                }
            }
            TtsSetPunctuations => {
                self.state.punctuation_level = PunctuationLevel::parse(&arg)?;
                self.state.punctuation_profile = None;
            }
            TtsSplitCaps => self.state.split_caps = arg == "1",
            TtsSyncState => {
                let parts: Vec<_> = arg.split_whitespace().take(4).collect();
                if let [punct, split, _, rate] = parts[..] {
                    if let Some(level) = PunctuationLevel::parse(punct) {
                        self.state.punctuation_level = level;
                        self.state.punctuation_profile = None;
                    }
                    self.state.split_caps = split == "1";
                    if let Ok(rate) = parse_finite_float(rate) {
                        self.state.speech_rate = text::normalize_rate(rate);
                    }
                }
            }
            OmnivoxControl => return Some(self.control(&arg)),
            TtsExit => return Some(Output::Exit),
            _ => {}
        }
        None
    }
}

fn synthesis_settings(state: &TtsState, voice: &str) -> TtsSettings {
    TtsSettings {
        voice: voice.to_owned(),
        rate: state.speech_rate,
        pitch: state.pitch_multiplier,
        volume: 1.0,
    }
}

#[cfg(test)]
mod worker_tests {
    use super::*;
    use omnivox_tts::control::{
        decode_response, encode_request, ControlRequest, ControlRequestEnvelope, ControlResponse,
    };
    use serde_json::{json, Value};

    fn fixture() -> Worker {
        let mut worker = Worker::new();
        worker.set_voices(
            serde_json::from_value(json!([
                {"id":"one", "name":"Fixture", "language":"en-US", "quality":"compact"},
                {"id":"two", "name":"Fixture", "language":"en-AU", "quality":"enhanced"}
            ]))
            .unwrap(),
            "one",
        );
        worker
    }
    fn feed(worker: &mut Worker, line: &str) -> Value {
        serde_json::to_value(worker.record(line)).unwrap()
    }

    #[test]
    fn language_fallback_uses_the_requested_region_and_preserves_unicode() {
        let mut w = Worker::new();
        w.set_voices(
            serde_json::from_value(json!([
                {"id":"Reed", "name":"Reading", "language":"en-US", "quality":"compact"},
                {"id":"france", "name":"French", "language":"fr-FR", "quality":"compact"},
                {"id":"CA.Native", "name":"French", "language":"fr_CA", "quality":"enhanced"}
            ]))
            .unwrap(),
            "Reed",
        );
        let definition = |id: &str, language: &str, ids: &[&str]| {
            serde_json::from_value(json!({
                "id": id, "language": language, "acss": {},
                "preferences": ids.iter().map(|v| json!({"kind":"exact","engine_id":"ios","voice_id":v})).collect::<Vec<_>>()
            })).unwrap()
        };
        let request = ControlRequestEnvelope {
            protocol_version: 1,
            request_id: 1,
            request: ControlRequest::RegisterLogicalVoices {
                registry_generation: 1,
                definitions: vec![
                    definition("regional", "fr-ca", &["missing"]),
                    definition("explicit", "fr-CA", &["missing", "france"]),
                    definition("fallback", "fr-BE", &["missing"]),
                ],
                fallback_policy: serde_json::from_value(json!({
                    "allow_same_language_on_requested_engine":true,
                    "global_default":{"kind":"exact","engine_id":"ios","voice_id":"Reed"},
                    "fallback_engines":[]
                }))
                .unwrap(),
            },
        };
        w.record(&format!(
            "omnivox_control {}",
            encode_request(&request).unwrap()
        ));
        let sample = "été cafe\u{301} 東京 👩‍💻";
        for (role, expected) in [
            ("regional", "CA.Native"),
            ("explicit", "france"),
            ("fallback", "Reed"),
        ] {
            w.record(&format!("c {{[[logical_voice {role}]]}}"));
            w.record(&format!("q {{{sample}}}"));
            let item = &feed(&mut w, "d")["items"][0];
            assert_eq!(item["voice"], expected, "{role}");
            assert_eq!(item["text"], sample);
        }
    }

    #[test]
    fn snapshot_and_inline_controls_end_at_dispatch_and_character_has_its_own_rate() {
        let mut w = fixture();
        for line in [
            "q first",
            "c {[{voice two}][[pitch 1.6]]}",
            "q second",
            "tts_set_speech_rate 70",
            "tts_set_voice_volume 0.4",
            "tts_set_character_scale 1.5",
            "tts_set_pitch_multiplier 0.75",
        ] {
            w.record(line);
        }
        let batch = feed(&mut w, "d");
        let items = batch["items"].as_array().unwrap();
        assert_eq!(
            (items[0]["voice"].as_str(), items[1]["voice"].as_str()),
            (Some("one"), Some("two"))
        );
        for (field, expected) in [
            ("pitch", 0.75),
            ("rate", 0.7),
            ("gain", 1.0),
            ("master", 0.4),
        ] {
            assert!((items[0][field].as_f64().unwrap() - expected).abs() < 0.00001);
        }
        assert!((items[1]["pitch"].as_f64().unwrap() - 1.6).abs() < 0.00001);
        let letter = feed(&mut w, "l A");
        assert_eq!(letter["item"]["voice"], "one");
        assert!((letter["item"]["rate"].as_f64().unwrap() - 1.05).abs() < 0.00001);
        assert_eq!(letter["item"]["pitch"], 1.5);
        w.record("tts_reset");
        assert_eq!(feed(&mut w, "tts_say fresh")["item"]["rate"], 1.5);
    }

    #[test]
    fn queued_voice_codes_keep_their_effects_until_the_physical_voice_changes() {
        let mut w = fixture();
        let request = ControlRequestEnvelope {
            protocol_version: 1,
            request_id: 3,
            request: ControlRequest::RegisterLogicalVoices {
                registry_generation: 1,
                definitions: vec![serde_json::from_value(json!({
                    "id":"accent","preferences":[{"kind":"exact","engine_id":"ios","voice_id":"two"}],
                    "acss":{"volume":0.25},"effects":{"pan":0.125,"echo":0.75}
                })).unwrap()],
                fallback_policy: Default::default(),
            },
        };
        w.record(&format!(
            "omnivox_control {}",
            encode_request(&request).unwrap()
        ));
        for dispatch in ["d", "emacsvox_marker_dispatch 44"] {
            for line in [
                "tts_set_voice_volume 0.5",
                "tts_set_speech_channel left",
                "c {[[logical_voice accent]]}",
                "q first",
                "c {[[pitch 1.25]]}",
                "q second",
                "c {[{voice one}]}",
                "q third",
                "c {[[logical_voice accent]]}",
                "q fourth",
            ] {
                w.record(line);
            }
            let batch = feed(&mut w, dispatch);
            let items = batch["items"].as_array().unwrap();
            assert_eq!(items.len(), 4);
            for (idx, item) in items.iter().enumerate() {
                let named = idx != 2;
                assert_eq!(item["voice"], if named { "two" } else { "one" });
                assert_eq!(item["master"], 0.5);
                assert_eq!(item["channel"], "left");
                assert_eq!(item["gain"], if named { 0.25 } else { 1.0 });
                if named {
                    let style: PostSynthesisStyle =
                        serde_json::from_str(item["effects"].as_str().unwrap()).unwrap();
                    assert_eq!((style.pan, style.echo), (Some(0.125), Some(0.75)));
                } else {
                    assert!(item.get("effects").is_none());
                }
                assert_eq!(item.get("startMarker").is_some(), dispatch != "d");
            }
            assert_eq!(items[1]["pitch"], 1.25);
            w.record("q following");
            let next = feed(&mut w, "d");
            assert_eq!(next["items"][0]["voice"], "one");
            assert!(next["items"][0].get("effects").is_none());
        }
    }

    #[test]
    fn a_styled_line_freezes_its_role_and_uses_desktop_pitch_and_gain() {
        use omnivox_audio::{AudioFileLoader, CancellationToken};
        use omnivox_tts::timeline_protocol::encode_presentation_timeline;
        let mut w = fixture();
        w.record("tts_set_pitch_multiplier 0.75");
        w.record("tts_set_voice_volume 0.5");
        let request = ControlRequestEnvelope {
            protocol_version: 1, request_id: 9,
            request: ControlRequest::RegisterLogicalVoices {
                registry_generation: 1,
                definitions: vec![serde_json::from_value(json!({
                    "id":"accent","preferences":[{"kind":"exact","engine_id":"ios","voice_id":"two"}],
                    "acss":{"average_pitch":7.0/9.0,"volume":0.4}
                })).unwrap()], fallback_policy: Default::default(),
            },
        };
        w.record(&format!(
            "omnivox_control {}",
            encode_request(&request).unwrap()
        ));
        let doc =
            serde_json::from_value(json!({"protocol_version":3,"generation":1,"dispatch_id":4,
            "delivery_policy":"ordered","spans":[
                {"id":1,"text":"keyword","logical_voice_id":"accent"},
                {"id":2,"text":"link","logical_voice_id":"accent","acss":{"volume":0.25}},
                {"id":3,"text":"plain"}]}))
            .unwrap();
        let wire = encode_presentation_timeline(&doc).unwrap();
        assert!(matches!(
            w.record(&format!("emacsvox_timeline {wire}")),
            Some(Output::Timeline { .. })
        ));
        let mut plan = w.timelines.ready.take().unwrap();
        w.record("tts_set_pitch_multiplier 1.75");
        let token = CancellationToken::new();
        let loader = AudioFileLoader::with_remote_icons(None).unwrap();
        let chunks: Vec<Value> =
            serde_json::from_str(&plan.prepare(&loader, None, &token).unwrap()).unwrap();
        let values = [("two", 1.4, 0.4), ("two", 0.75, 0.25), ("one", 0.75, 1.0)];
        assert_eq!(chunks.len(), values.len());
        for (chunk, (id, pitch, gain)) in chunks.iter().zip(values) {
            assert_eq!(chunk["voice"], id);
            assert!((chunk["pitch"].as_f64().unwrap() - pitch).abs() < 0.00001);
            assert!((chunk["gain"].as_f64().unwrap() - gain).abs() < 0.00001);
            let dry = vec![gain as f32 * 0.5; 256];
            let pcm = plan.render(&dry, 44100, 1, &[], &token).unwrap();
            assert!((pcm.samples[128] - gain as f32 * 0.25).abs() < 0.00001);
        }
        let next = feed(&mut w, "tts_say plain");
        assert_eq!(next["item"]["voice"], "one");
        assert_eq!(next["item"]["pitch"], 1.75);
        assert_eq!(next["item"]["gain"], 1.0);
        assert_eq!(next["item"]["master"], 0.5);
    }

    #[test]
    fn isolated_capitals_use_the_engine_cue_and_leave_reading_pitch_alone() {
        use omnivox_core::settings::CapitalPitch;
        let mut w = fixture();
        w.record("tts_set_pitch_multiplier 0.75");
        for (key, spoken, pitch) in [
            ("J", "j", 1.5),
            ("j", "j", 0.75),
            ("İ", "i\u{307}", 1.5),
            ("7", "7", 0.75),
        ] {
            let item = &feed(&mut w, &format!("l {{{key}}}"))["item"];
            assert_eq!(item["text"], spoken);
            assert_eq!(item["pitch"], pitch);
        }
        let capitals = std::sync::Arc::make_mut(&mut w.state.capital_pitch);
        capitals
            .engines
            .insert(ENGINE.into(), CapitalPitch::Value(1.25));
        assert_eq!(feed(&mut w, "l J")["item"]["pitch"], 1.25);
        std::sync::Arc::make_mut(&mut w.state.capital_pitch)
            .engines
            .insert(ENGINE.into(), CapitalPitch::Off);
        assert_eq!(feed(&mut w, "l J")["item"]["pitch"], 0.75);
        assert_eq!(feed(&mut w, "tts_say J")["item"]["text"], "J");
        w.record("q Jazz");
        let batch = feed(&mut w, "d");
        assert_eq!(batch["items"][0]["text"], "Jazz");
        assert_eq!(batch["items"][0]["pitch"], 0.75);
    }

    #[test]
    fn an_overflow_fails_the_whole_batch_and_bad_id_does_not_consume_the_next_one() {
        let mut w = fixture();
        for _ in 0..=omnivox_core::queue::MAX_PENDING_ITEMS {
            w.record("q sample");
        }
        assert_eq!(
            feed(&mut w, "emacsvox_tracked_dispatch 3")["line"],
            "__EMACSVOX_TRACKED__ 3 failed"
        );
        w.record("q fresh");
        assert!(w.record("emacsvox_tracked_dispatch 0").is_none());
        assert_eq!(feed(&mut w, "d")["items"][0]["text"], "fresh");
    }

    #[test]
    fn named_punctuation_matches_desktop_catalogue_and_resets_per_worker() {
        use omnivox_core::punctuation::PunctuationProfile;
        let mut w = fixture();
        let table = std::collections::BTreeMap::from([('#', Some("hash mark".into()))]);
        std::sync::Arc::make_mut(&mut w.state.punctuation_tables)
            .profiles
            .insert(
                "code".into(),
                PunctuationProfile {
                    fallback: PunctuationLevel::Some,
                    table,
                },
            );
        let ask = |w: &mut Worker, request| {
            let arg = encode_request(&ControlRequestEnvelope {
                protocol_version: 1,
                request_id: 4,
                request,
            })
            .unwrap();
            let Output::Reply { line } = w.control(&arg) else {
                panic!("control reply")
            };
            decode_response(line.strip_prefix("__OMNIVOX_CONTROL__ ").unwrap())
                .unwrap()
                .response
        };
        let ControlResponse::PunctuationProfilesV1 { profiles } =
            ask(&mut w, ControlRequest::GetPunctuationProfilesV1)
        else {
            panic!("punctuation catalogue")
        };
        assert_eq!(profiles.len(), 1);
        assert_eq!(profiles[0].id, "code");
        assert_eq!(profiles[0].sha256.len(), 64);
        assert!(matches!(
            ask(
                &mut w,
                ControlRequest::SetPunctuationProfileV1 {
                    profile: "code".into()
                }
            ),
            ControlResponse::PunctuationProfileSelectedV1 { .. }
        ));
        assert!(matches!(
            ask(
                &mut w,
                ControlRequest::SetPunctuationProfileV1 {
                    profile: "missing".into()
                }
            ),
            ControlResponse::Error { .. }
        ));
        w.record("q {#}");
        assert!(feed(&mut w, "d")["items"][0]["text"]
            .as_str()
            .unwrap()
            .contains("hash mark"));
        let mut other = fixture();
        other.record("tts_set_punctuation_profile code");
        assert!(other.state.punctuation_profile.is_none());
        for reset in [
            "tts_set_punctuations none",
            "tts_sync_state all 1 0 75",
            "tts_reset",
        ] {
            w.record("tts_set_punctuation_profile code");
            assert_eq!(w.state.punctuation_profile.as_deref(), Some("code"));
            w.record(reset);
            assert!(w.state.punctuation_profile.is_none());
        }
    }

    #[test]
    fn earlier_timeline_versions_apply_relative_rate_without_changing_the_host() {
        use omnivox_audio::{AudioFileLoader, CancellationToken};
        use omnivox_tts::timeline_protocol::encode_presentation_timeline;
        let mut w = fixture();
        w.record("tts_set_speech_rate 75");
        let loader = AudioFileLoader::with_remote_icons(None).unwrap();
        for version in 1..=3 {
            let mut doc = json!({"protocol_version":version,"generation":version,"dispatch_id":version,
                                 "spans":[{"id":1,"text":"example","rate_offset":4}]});
            if version > 1 {
                doc["delivery_policy"] = json!("ordered");
            }
            let wire = encode_presentation_timeline(&serde_json::from_value(doc).unwrap()).unwrap();
            assert!(matches!(
                w.record(&format!("emacsvox_timeline {wire}")),
                Some(Output::Timeline { .. })
            ));
            let mut plan = w.timelines.ready.take().unwrap();
            let items: Vec<Value> = serde_json::from_str(
                &plan
                    .prepare(&loader, None, &CancellationToken::new())
                    .unwrap(),
            )
            .unwrap();
            assert!((items[0]["rate"].as_f64().unwrap() - 0.79).abs() < 0.0001);
            assert_eq!(w.state.speech_rate, 0.75);
        }
    }

    #[test]
    fn disabling_apple_speech_freezes_admitted_work_and_survives_inventory_refresh() {
        use omnivox_tts::routing_policy::RoutingPolicy;
        use omnivox_tts::timeline_protocol::encode_presentation_timeline;
        let mut worker = fixture();
        let ask = |w: &mut Worker, request| {
            let envelope = ControlRequestEnvelope {
                protocol_version: 1,
                request_id: 21,
                request,
            };
            let Output::Reply { line } = w.control(&encode_request(&envelope).unwrap()) else {
                panic!("Expected an immediate reply");
            };
            decode_response(line.strip_prefix("__OMNIVOX_CONTROL__ ").unwrap())
                .unwrap()
                .response
        };
        let policy = |generation, disabled| ControlRequest::SetRoutingPolicy {
            routing_policy_generation: generation,
            policy: RoutingPolicy {
                preferred_engine_ids: vec![ENGINE.into()],
                fallback_engine_ids: vec![],
                disabled_engine_ids: if disabled {
                    vec![ENGINE.into()]
                } else {
                    vec![]
                },
            },
        };
        let admit = |w: &mut Worker, generation| {
            let doc = serde_json::from_value(json!({"protocol_version":3,"generation":generation,
                "dispatch_id":generation,"delivery_policy":"ordered","spans":[{"id":1,"text":"sample","logical_voice_id":"accent"}]})).unwrap();
            w.record(&format!(
                "emacsvox_timeline {}",
                encode_presentation_timeline(&doc).unwrap()
            ));
            w.timelines.ready.take().unwrap()
        };
        let registry = ControlRequest::RegisterLogicalVoices {
            registry_generation: 1,
            definitions: vec![serde_json::from_value(json!({
                "id":"accent","preferences":[{"kind":"exact","engine_id":"ios","voice_id":"two"}],"acss":{}
            }))
            .unwrap()],
            fallback_policy: Default::default(),
        };
        assert!(matches!(
            ask(&mut worker, registry),
            ControlResponse::LogicalVoicesRegistered { .. }
        ));
        let mut before = admit(&mut worker, 1);
        assert!(matches!(
            ask(&mut worker, policy(4, true)),
            ControlResponse::RoutingPolicyApplied { .. }
        ));
        worker.set_voices(
            serde_json::from_value(json!([
                {"id":"one", "name":"Installed one", "language":"en-US", "quality":"compact"},
                {"id":"two", "name":"Installed two", "language":"en-US", "quality":"enhanced"}
            ]))
            .unwrap(),
            "one",
        );
        let ControlResponse::Inventory {
            engines,
            engine_runtime,
            ..
        } = ask(&mut worker, ControlRequest::Inventory)
        else {
            panic!("Missing inventory");
        };
        assert!(!engines[0].availability.is_available() && engine_runtime[0].disabled_by_policy);
        assert!(matches!(
            worker.logical.bindings()[0],
            LogicalVoiceBinding::Unresolved { .. }
        ));
        assert!(feed(&mut worker, "l a")["item"]["voice"].is_null());
        worker.record("q unheard");
        let pending = feed(&mut worker, "emacsvox_marker_dispatch 37");
        assert!(pending["items"][0]["voice"].is_null());
        assert_eq!(
            pending["receipts"]["failed"],
            "__EMACSVOX_TRACKED__ 37 failed"
        );
        worker.record("emacsvox_tone 1 insert 440 20");
        assert_eq!(feed(&mut worker, "d")["items"][0]["kind"], "tone");
        let preview = ControlRequest::Preview {
            text: "audition".into(),
            selector: VoiceSelector::Exact(PhysicalVoiceId::new(ENGINE, "two")),
            language: None,
            acss: Default::default(),
            rate_offset: None,
            effects: Default::default(),
        };
        assert!(matches!(
            ask(&mut worker, preview),
            ControlResponse::PreviewCompleted {
                status: omnivox_tts::control::PreviewStatus::Failed,
                realized: None,
                ..
            }
        ));
        let mut disabled = admit(&mut worker, 2);
        assert!(matches!(
            ask(&mut worker, policy(3, false)),
            ControlResponse::Error { .. }
        ));
        assert!(matches!(
            ask(&mut worker, policy(5, false)),
            ControlResponse::RoutingPolicyApplied { .. }
        ));
        let mut after = admit(&mut worker, 3);
        for (plan, expected) in [
            (&mut before, vec!["two"]),
            (&mut disabled, vec![]),
            (&mut after, vec!["two"]),
        ] {
            let mut acquired = Vec::new();
            plan.bind_voices(None, |_, id| {
                acquired.push(id.to_owned());
                true
            })
            .unwrap();
            assert_eq!(acquired, expected);
        }
        assert_eq!(feed(&mut worker, "l a")["item"]["voice"], "one");
    }

    #[test]
    fn parameter_discovery_describes_the_current_worker_without_playing_audio() {
        use omnivox_tts::control::ControlErrorCode;
        use omnivox_tts::engine_parameters::{
            CatalogueQuery, CatalogueResult, CatalogueUnavailable,
        };
        let mut worker = fixture();
        let mut query = CatalogueQuery {
            engine_id: ENGINE.into(),
            voice_id: None,
            cursor: None,
            expected_catalogue_revision: None,
        };
        let mut ask = |query: &CatalogueQuery| {
            let envelope = ControlRequestEnvelope {
                protocol_version: 1,
                request_id: 32,
                request: ControlRequest::GetEngineParametersV1(query.clone()),
            };
            let output = worker.control(&encode_request(&envelope).unwrap());
            let Output::Reply { line } = output else {
                panic!("discovery scheduled playback")
            };
            let reply =
                decode_response(line.strip_prefix("__OMNIVOX_CONTROL__ ").unwrap()).unwrap();
            assert_eq!(reply.request_id, Some(32));
            reply.response
        };
        let expected = |result: ControlResponse, reason: CatalogueUnavailable| {
            assert!(
                matches!(result, ControlResponse::EngineParametersV1 { result: CatalogueResult::Unavailable { reason: actual, .. }, .. } if actual == reason)
            );
        };
        expected(ask(&query), CatalogueUnavailable::NotDescribed);
        query.voice_id = Some("one".into());
        expected(ask(&query), CatalogueUnavailable::NotDescribed);
        query.expected_catalogue_revision = Some("0".repeat(64));
        assert!(matches!(
            ask(&query),
            ControlResponse::Error {
                code: ControlErrorCode::StaleGeneration,
                ..
            }
        ));
        query.expected_catalogue_revision = None;
        query.voice_id = Some("removed".into());
        expected(ask(&query), CatalogueUnavailable::VoiceUnavailable);
        query.engine_id = "another".into();
        expected(ask(&query), CatalogueUnavailable::EngineUnavailable);
    }

    #[test]
    fn removing_a_voice_changes_inventory_and_an_exact_preview_cannot_fall_back() {
        let mut w = fixture();
        let selector = VoiceSelector::Exact(PhysicalVoiceId::new(ENGINE, "two"));
        let request = ControlRequestEnvelope {
            protocol_version: 1,
            request_id: 7,
            request: ControlRequest::Preview {
                selector,
                text: "sample".into(),
                language: None,
                acss: Default::default(),
                effects: Default::default(),
                rate_offset: None,
            },
        };
        let wire = format!("omnivox_control {{{}}}", encode_request(&request).unwrap());
        assert_eq!(feed(&mut w, &wire)["op"], "preview");
        let mut plan = w.timelines.ready.take().unwrap();
        let chunks = plan
            .prepare(
                &omnivox_audio::AudioFileLoader::new(),
                None,
                &omnivox_audio::CancellationToken::new(),
            )
            .unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&chunks).unwrap()[0]["voice"],
            "two"
        );
        assert_eq!(feed(&mut w, "tts_say sample")["item"]["voice"], "one");
        w.set_voices(vec![], "two");
        let out = feed(&mut w, &wire);
        let data = out["line"]
            .as_str()
            .unwrap()
            .strip_prefix("__OMNIVOX_CONTROL__ ")
            .unwrap();
        assert!(matches!(
            decode_response(data).unwrap().response,
            ControlResponse::PreviewCompleted {
                status: omnivox_tts::control::PreviewStatus::Failed,
                realized: None,
                ..
            }
        ));
        assert_eq!(w.inventory_generation, 2);
    }
}
