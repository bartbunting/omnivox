//! Keep native audio and timing on one clock. Older peers use one continuous
//! converter and a bounded collector for the complete utterance.
use super::failed;
use omnivox_audio::ProgressivePcmCanonicalizer;
use omnivox_tts::contracts::AnchorSupport;
use omnivox_tts::helper_protocol::{MAX_HELPER_MARKERS, MAX_HELPER_SYNTHESIS_BYTES};
use omnivox_tts::{
    AnchorAffinity, AnchorResolution, AudioBuffer, ResolvedAnchor, SynthesisCancellationToken,
    SynthesisMarker, SynthesisRequest, SynthesisResult, SynthesisStreamCompletion,
    SynthesisStreamSink, SynthesisStreamStart, TtsError, MAX_SYNTHESIS_ANCHORS,
    STANDARD_SAMPLE_RATE,
};
use std::collections::BTreeMap;

type Group = Vec<ResolvedAnchor>;

// Split only between complete words when the engine would otherwise pronounce
// the two halves separately. Preserve opaque IDs even at shared positions.
fn plan(
    request: &SynthesisRequest,
    support: AnchorSupport,
) -> Result<BTreeMap<usize, Group>, TtsError> {
    let mut groups = BTreeMap::<usize, Group>::new();
    if request.anchors.is_empty() {
        return Ok(groups);
    }
    if request.anchors.len() > MAX_SYNTHESIS_ANCHORS {
        return Err(TtsError::InvalidParameter("too many anchors".into()));
    }
    let text = &request.text;
    let mut starts = Vec::new();
    if support == AnchorSupport::WordBoundary {
        let mut space = true;
        for (pos, ch) in text.char_indices() {
            if space && !ch.is_whitespace() {
                starts.push(pos);
            }
            space = ch.is_whitespace();
        }
    }
    for anchor in &request.anchors {
        let pos = anchor.text_offset as usize;
        if !text.is_char_boundary(pos) {
            return Err(TtsError::InvalidParameter(
                "anchor outside a UTF-8 boundary".into(),
            ));
        }
        let (offset, resolution) =
            if pos == 0 || pos == text.len() || support == AnchorSupport::Exact {
                (pos, AnchorResolution::Exact)
            } else {
                let offset = match anchor.affinity {
                    AnchorAffinity::Before => starts
                        .get(starts.partition_point(|&s| s < pos))
                        .copied()
                        .unwrap_or(text.len()),
                    AnchorAffinity::After => starts[..starts.partition_point(|&s| s <= pos)]
                        .last()
                        .copied()
                        .unwrap_or(0),
                };
                (offset, AnchorResolution::WordBoundary)
            };
        groups.entry(offset).or_default().push(ResolvedAnchor {
            id: anchor.id.clone(),
            frame_offset: None,
            resolution,
        });
    }
    Ok(groups)
}

pub struct Stream<'a> {
    sink: &'a mut dyn SynthesisStreamSink,
    cancel: &'a SynthesisCancellationToken,
    converter: Option<ProgressivePcmCanonicalizer>,
    frames: u64,
    limit: u64,
    markers_left: usize,
    groups: BTreeMap<usize, Group>,
    end: usize,
    next: u32,
}

impl<'a> Stream<'a> {
    pub(super) fn new(
        request: &SynthesisRequest,
        sink: &'a mut dyn SynthesisStreamSink,
        cancel: &'a SynthesisCancellationToken,
        rate: u32,
        support: AnchorSupport,
    ) -> Result<Self, TtsError> {
        let groups = plan(request, support)?;
        let converter = if sink.select_mono_i16(rate)? {
            None
        } else {
            Some(ProgressivePcmCanonicalizer::new(rate, 1).map_err(failed)?)
        };
        Ok(Self {
            sink,
            cancel,
            converter,
            frames: 0,
            limit: MAX_HELPER_SYNTHESIS_BYTES as u64 / 4 * u64::from(rate)
                / u64::from(STANDARD_SAMPLE_RATE),
            markers_left: MAX_HELPER_MARKERS - request.anchors.len(),
            groups,
            end: request.text.len(),
            next: 1,
        })
    }

    pub fn check(&self) -> Result<(), TtsError> {
        if self.cancel.is_cancelled() {
            Err(failed("cancelled"))
        } else {
            Ok(())
        }
    }

    pub(super) fn start(&mut self, start: SynthesisStreamStart) -> Result<(), TtsError> {
        self.check()?;
        self.sink.start(start)?;
        self.boundary(0, 0)
    }

    fn boundary(&mut self, pos: usize, frame: u64) -> Result<(), TtsError> {
        if let Some(mut anchors) = self.groups.remove(&pos) {
            for anchor in &mut anchors {
                anchor.frame_offset = Some(frame);
            }
            self.sink.markers(Vec::new(), anchors)?;
        }
        Ok(())
    }

    /// Index one names the first interior position. The endpoints are local.
    pub fn offsets(&self) -> impl Iterator<Item = (usize, u32)> + '_ {
        self.groups
            .range(..self.end)
            .enumerate()
            .map(|(index, (&pos, _))| (pos, index as u32 + 1))
    }

    fn clock(&self, source: u64) -> Result<u64, TtsError> {
        match &self.converter {
            Some(c) => c.canonical_frame_offset(source).map_err(failed),
            None => Ok(source),
        }
    }

    /// All event times are absolute native frames. Announce them before
    /// passing the block containing those frames to the host.
    pub fn block(
        &mut self,
        pcm: &[i16],
        mut words: Vec<SynthesisMarker>,
        marks: &[(u32, usize)],
    ) -> Result<(), TtsError> {
        self.check()?;
        let end = self
            .frames
            .checked_add(pcm.len() as u64)
            .filter(|&n| n <= self.limit)
            .ok_or_else(|| failed("PCM limit exceeded"))?;
        self.markers_left = self
            .markers_left
            .checked_sub(words.len())
            .ok_or_else(|| failed("word marker limit exceeded"))?;
        for word in &mut words {
            if !(self.frames..=end).contains(&word.frame_offset) {
                return Err(failed("word marker outside current PCM block"));
            }
            word.frame_offset = self.clock(word.frame_offset)?;
        }
        let mut anchors = Vec::new();
        for &(id, source) in marks {
            let (pos, mut group) = self
                .groups
                .pop_first()
                .ok_or_else(|| failed("unexpected index"))?;
            if id != self.next || pos == self.end || !(self.frames..=end).contains(&(source as u64))
            {
                return Err(failed("invalid index sequence or position"));
            }
            self.next += 1;
            let frame = self.clock(source as u64)?;
            for anchor in &mut group {
                anchor.frame_offset = Some(frame);
            }
            anchors.extend(group);
        }
        if !words.is_empty() || !anchors.is_empty() {
            self.sink.markers(words, anchors)?;
        }
        if !pcm.is_empty() {
            self.check()?;
            if let Some(converter) = &mut self.converter {
                let windows = converter.push_interleaved_i16(pcm).map_err(failed)?;
                self.emit(windows)?;
            } else {
                self.sink.audio_mono_i16(pcm)?;
            }
            self.frames = end;
        }
        self.check()
    }

    fn emit(&mut self, windows: Vec<AudioBuffer>) -> Result<(), TtsError> {
        for window in windows {
            self.check()?;
            if !window.is_empty() {
                self.sink.audio(window)?;
            }
        }
        Ok(())
    }

    pub(super) fn finish(mut self) -> Result<SynthesisStreamCompletion, TtsError> {
        self.check()?;
        let frame_count = if let Some(mut converter) = self.converter.take() {
            self.emit(converter.finish().map_err(failed)?)?;
            converter.output_frames()
        } else {
            self.frames
        };
        self.boundary(self.end, frame_count)?;
        if !self.groups.is_empty() {
            return Err(failed("missing requested index"));
        }
        self.check()?;
        Ok(SynthesisStreamCompletion { frame_count })
    }
}

#[derive(Default)]
pub(super) struct Collector(pub Option<SynthesisResult>);

impl SynthesisStreamSink for Collector {
    fn start(&mut self, start: SynthesisStreamStart) -> Result<(), TtsError> {
        let mut result =
            SynthesisResult::audio(start.engine_id, start.actual_voice, AudioBuffer::empty());
        result.degraded_acss = start.degraded_acss;
        self.0 = Some(result);
        Ok(())
    }

    fn audio(&mut self, audio: AudioBuffer) -> Result<(), TtsError> {
        let samples = &mut self
            .0
            .as_mut()
            .ok_or_else(|| failed("PCM before start"))?
            .audio
            .samples;
        if samples.len() + audio.samples.len() > MAX_HELPER_SYNTHESIS_BYTES / size_of::<f32>() {
            return Err(failed("buffered PCM limit exceeded"));
        }
        samples.try_reserve(audio.samples.len()).map_err(failed)?;
        samples.extend(audio.samples);
        Ok(())
    }

    fn markers(&mut self, markers: Vec<SynthesisMarker>, anchors: Group) -> Result<(), TtsError> {
        let result = self
            .0
            .as_mut()
            .ok_or_else(|| failed("markers before start"))?;
        result.markers.extend(markers);
        result.anchors.extend(anchors);
        Ok(())
    }
}
