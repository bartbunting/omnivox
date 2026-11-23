//! In-process Omnivox worker owned by one foreground iOS speech lane.
//! The platform supplies physical voices and reports when scheduled audio ends.

mod control;
mod ffi;
mod mix;
mod timeline;
use omnivox_core::text;

use omnivox_core::command::{parse_finite_float, parse_silence_duration};
use omnivox_core::queue::PendingBatch;
use omnivox_core::{
    parse_command, parse_tone_arguments, CommandId, PunctuationLevel, QueueItem, TonePlacement,
    TtsState,
};
use omnivox_tts::contracts::*;
use omnivox_tts::logical_voices::{LogicalVoiceBinding, LogicalVoiceRegistry};
use omnivox_tts::routing_policy::RoutingPolicyRegistry;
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
        #[serde(skip_serializing_if = "Vec::is_empty")]
        marks: Vec<timeline::PositionedTone>,
    },
    Tone {
        hz: f32,
        ms: u32,
        gain: f32,
        placement: Placement,
    },
    Silence {
        ms: u32,
    },
    Sound {
        path: String,
        gain: f32,
    },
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
    Stop,
    Exit,
}

pub struct Worker {
    pending: PendingBatch,
    state: TtsState,
    engine: EngineDescriptor,
    inventory_generation: u64,
    logical: LogicalVoiceRegistry,
    policy: RoutingPolicyRegistry,
}

impl Worker {
    fn new() -> Self {
        Self {
            pending: PendingBatch::default(),
            state: TtsState::from_speech_defaults(std::sync::Arc::new(
                omnivox_core::settings::SpeechDefaults {
                    rate: 1.5,
                    ..Default::default()
                },
            )),
            engine: control::engine(),
            inventory_generation: 0,
            logical: LogicalVoiceRegistry::default(),
            policy: RoutingPolicyRegistry::new(ENGINE),
        }
    }

    fn speech(&self, text: String, voice: &str, rate: f32, pitch: f32, gain: f32) -> Item {
        let voice = self
            .engine
            .voice(voice)
            .map(|v| v.id.voice_id)
            .or_else(|| self.engine.default_voice_id.clone());
        Item::Speech {
            text,
            voice,
            rate: rate.clamp(0.0, 2.0),
            pitch: pitch.clamp(0.5, 2.0),
            gain: gain.clamp(0.0, 1.0),
            marks: Vec::new(),
        }
    }

    fn logical_settings(&self, id: Option<&str>) -> (String, f32, f32, f32) {
        let mut voice = self.state.current_voice.clone();
        let (mut rate, mut pitch, mut gain) = (
            self.state.speech_rate,
            self.state.pitch_multiplier,
            self.state.voice_volume,
        );
        if let Some(id) = id {
            if let Some(LogicalVoiceBinding::Resolved { resolution }) = self
                .logical
                .bindings()
                .iter()
                .find(|b| b.logical_voice_id() == id)
            {
                voice.clone_from(&resolution.realized.voice_id);
                if let Some(def) = self.logical.definitions().iter().find(|d| d.id == id) {
                    apply_style(&def.acss, &mut rate, &mut pitch, &mut gain);
                }
            }
        }
        (voice, rate, pitch, gain)
    }

    fn batch(&mut self, id: Option<u64>) -> Option<Output> {
        let receipts = id.map(Receipts::tracked);
        let Ok(items) = self.pending.take() else {
            return receipts.map(|r| Output::Reply { line: r.failed });
        };
        if items.is_empty() {
            return receipts.map(|r| Output::Reply { line: r.completed });
        }
        let state = &self.state;
        let (mut voice, mut rate, mut pitch, mut gain) = self.logical_settings(None);
        let mut actions = Vec::with_capacity(items.len());
        for item in items {
            let action = match item {
                QueueItem::Speech(words) => self.speech(
                    text::prepare_speech_text(&words, state).text,
                    &voice,
                    rate,
                    pitch,
                    gain,
                ),
                QueueItem::Code(codes) => {
                    if let Some(id) = text::extract_logical_voice(&codes) {
                        (voice, rate, pitch, gain) = self.logical_settings(Some(&id));
                    }
                    if let Some(id) = text::extract_voice(&codes) {
                        voice = id;
                    }
                    if let Some(value) = text::extract_pitch(&codes) {
                        pitch = value;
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
                },
                QueueItem::Silence { duration } => Item::Silence { ms: duration },
                QueueItem::AudioIcon { path } => Item::Sound {
                    path: path.to_string_lossy().into_owned(),
                    gain: state.sound_volume.clamp(0.0, 1.0),
                },
                QueueItem::ShapedTone { .. } => unreachable!("not admitted on this worker"),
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
        let cmd = parse_command(line).ok()?;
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
            EmacsvoxTone => {
                let tone = omnivox_core::parse_presentation_tone_arguments(&arg).ok()?;
                self.pending.push(QueueItem::Tone {
                    frequency: tone.frequency_hz,
                    duration: tone.duration_ms,
                    placement: tone.placement,
                });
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
            Dispatch => return self.batch(None),
            EmacsvoxTrackedDispatch => {
                return self.batch(Some(arg.parse::<u64>().ok().filter(|id| *id > 0)?))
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
                let mut pitch = state.pitch_multiplier;
                let rate = if cmd.id == Letter {
                    let (spelling, uppercase) = text::prepare_isolated_letter(&words);
                    words = spelling;
                    if uppercase {
                        pitch = state.capital_pitch.pitch_for(ENGINE, pitch);
                    }
                    if let Some(ch) = words.chars().next().filter(|c| c.len_utf8() == words.len()) {
                        if let Some(name) = state
                            .punctuation_tables
                            .spoken_name(ch, PunctuationLevel::All)
                        {
                            words = name.to_string();
                        }
                    }
                    state.character_rate()
                } else {
                    state.speech_rate
                };
                if cmd.id == Version {
                    words = format!("Omnivox {}", env!("CARGO_PKG_VERSION"));
                }
                return Some(Output::Immediate {
                    item: self.speech(words, &state.current_voice, rate, pitch, state.voice_volume),
                });
            }
            TtsSetVoice => self.state.current_voice = arg,
            TtsSetSpeechRate => self.state.speech_rate = text::normalize_rate(number()?),
            TtsSetPitchMultiplier => self.state.pitch_multiplier = number()?,
            TtsSetCharacterScale => self.state.character_scale = number()?,
            TtsSetVoiceVolume => self.state.voice_volume = number()?,
            TtsSetToneVolume => self.state.tone_volume = number()?,
            TtsSetSoundVolume => self.state.sound_volume = number()?,
            TtsSetPunctuations => self.state.punctuation_level = PunctuationLevel::parse(&arg)?,
            TtsSplitCaps => self.state.split_caps = arg == "1",
            TtsSyncState => {
                let parts: Vec<_> = arg.split_whitespace().take(4).collect();
                if let [punct, split, _, rate] = parts[..] {
                    if let Some(level) = PunctuationLevel::parse(punct) {
                        self.state.punctuation_level = level;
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

fn apply_style(style: &NormalizedAcss, rate: &mut f32, pitch: &mut f32, gain: &mut f32) {
    let style = style.clone().clamped();
    if let Some(v) = style.rate {
        *rate = v;
    }
    if let Some(v) = style.average_pitch {
        *pitch *= 2f32.powf(2.0 * v - 1.0);
    }
    if let Some(v) = style.volume {
        *gain *= v;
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
        for (field, expected) in [("pitch", 0.75), ("rate", 0.7), ("gain", 0.4)] {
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
        assert_eq!(feed(&mut w, &wire)["items"][0]["voice"], "two");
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
