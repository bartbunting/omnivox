//! Keep anchors on the selected PCM clock. Only canonical sinks need a local resampler.
use super::failed;
use omnivox_audio::ProgressivePcmCanonicalizer;
use omnivox_tts::helper_protocol::MAX_HELPER_SYNTHESIS_BYTES;
use omnivox_tts::{
    AnchorResolution, AudioBuffer, RequestedAnchor, ResolvedAnchor, SynthesisCancellationToken,
    SynthesisMarker, SynthesisRequest, SynthesisResult, SynthesisStreamCompletion,
    SynthesisStreamSink, SynthesisStreamStart, TtsError, MAX_SYNTHESIS_ANCHORS,
    STANDARD_SAMPLE_RATE,
};
use std::collections::BTreeMap;

pub struct Capture<'a> {
    sink: &'a mut dyn SynthesisStreamSink,
    cancellation: Option<&'a SynthesisCancellationToken>,
    converter: Option<ProgressivePcmCanonicalizer>,
    source_frames: u64,
    source_limit: u64,
    groups: BTreeMap<usize, Vec<&'a RequestedAnchor>>,
    end: usize,
    next_mark: usize,
    pub error: Option<TtsError>,
}

impl<'a> Capture<'a> {
    pub fn new(
        request: &'a SynthesisRequest,
        sink: &'a mut dyn SynthesisStreamSink,
        sample_rate: u32,
    ) -> Result<Self, TtsError> {
        if request.anchors.len() > MAX_SYNTHESIS_ANCHORS {
            return Err(TtsError::InvalidParameter("too many anchors".into()));
        }
        let mut groups = BTreeMap::<_, Vec<_>>::new();
        for anchor in &request.anchors {
            let pos = anchor.text_offset as usize;
            if !request.text.is_char_boundary(pos) {
                return Err(TtsError::InvalidParameter(
                    "anchor outside a UTF-8 boundary".into(),
                ));
            }
            groups.entry(pos).or_default().push(anchor);
        }
        let converter = if sink.select_mono_i16(sample_rate)? {
            None
        } else {
            Some(ProgressivePcmCanonicalizer::new(sample_rate, 1).map_err(failed)?)
        };
        // Keep the same maximum playback duration even on the smaller wire
        // format. Both native rates divide the canonical stereo rate exactly.
        let source_limit = (MAX_HELPER_SYNTHESIS_BYTES as u64 / 4) * u64::from(sample_rate)
            / u64::from(STANDARD_SAMPLE_RATE);
        Ok(Self {
            sink,
            groups,
            end: request.text.len(),
            converter,
            source_frames: 0,
            source_limit,
            cancellation: request.cancellation.as_ref(),
            next_mark: 1,
            error: None,
        })
    }
    pub fn check(&self) -> Result<(), TtsError> {
        if self
            .cancellation
            .is_some_and(SynthesisCancellationToken::is_cancelled)
        {
            return Err(failed("cancelled"));
        }
        Ok(())
    }
    pub fn start(&mut self, start: SynthesisStreamStart) -> Result<(), TtsError> {
        self.check()?;
        self.sink.start(start)?;
        self.resolve(0, 0)
    }
    pub fn offsets(&self) -> Vec<usize> {
        self.groups.range(..self.end).map(|(&pos, _)| pos).collect()
    }
    fn resolve(&mut self, pos: usize, frame: u64) -> Result<(), TtsError> {
        if let Some(group) = self.groups.remove(&pos) {
            let anchors = group
                .into_iter()
                .map(|anchor| ResolvedAnchor {
                    id: anchor.id.clone(),
                    frame_offset: Some(frame),
                    resolution: AnchorResolution::Exact,
                })
                .collect();
            self.sink.markers(Vec::new(), anchors)?;
        }
        Ok(())
    }
    pub fn mark(&mut self, id: usize, offset: u64) -> Result<(), TtsError> {
        self.check()?;
        let (&pos, _) = self
            .groups
            .first_key_value()
            .ok_or_else(|| failed("unexpected mark"))?;
        if id != self.next_mark || pos >= self.end || offset != self.source_frames {
            return Err(failed("invalid native mark sequence or offset"));
        }
        self.next_mark += 1;
        let frame = match &self.converter {
            Some(converter) => converter.canonical_frame_offset(offset).map_err(failed)?,
            None => offset,
        };
        self.resolve(pos, frame)
    }
    pub fn audio(&mut self, pcm: &[i16], offset: u64) -> Result<(), TtsError> {
        self.check()?;
        if self.source_frames != offset || pcm.is_empty() {
            return Err(failed("discontinuous native PCM"));
        }
        self.source_frames = offset
            .checked_add(pcm.len() as u64)
            .filter(|&end| end <= self.source_limit)
            .ok_or_else(|| failed("PCM limit exceeded"))?;
        if let Some(converter) = &mut self.converter {
            let windows = converter.push_interleaved_i16(pcm).map_err(failed)?;
            self.emit(windows)
        } else {
            self.sink.audio_mono_i16(pcm)?;
            self.check()
        }
    }
    fn emit(&mut self, windows: Vec<AudioBuffer>) -> Result<(), TtsError> {
        for window in windows {
            self.check()?;
            if !window.is_empty() {
                self.sink.audio(window)?
            }
        }
        self.check()
    }
    pub fn finish(mut self) -> Result<SynthesisStreamCompletion, TtsError> {
        self.check()?;
        let frame_count = if let Some(mut converter) = self.converter.take() {
            let windows = converter.finish().map_err(failed)?;
            self.emit(windows)?;
            converter.output_frames()
        } else {
            self.source_frames
        };
        self.resolve(self.end, frame_count)?;
        if !self.groups.is_empty() {
            return Err(failed("missing requested marks"));
        }
        Ok(SynthesisStreamCompletion { frame_count })
    }
}

#[derive(Default)]
pub struct Collector(pub Option<SynthesisResult>);
impl SynthesisStreamSink for Collector {
    fn start(&mut self, start: SynthesisStreamStart) -> Result<(), TtsError> {
        let mut result =
            SynthesisResult::audio(start.engine_id, start.actual_voice, AudioBuffer::empty());
        result.degraded_acss = start.degraded_acss;
        self.0 = Some(result);
        Ok(())
    }
    fn audio(&mut self, audio: AudioBuffer) -> Result<(), TtsError> {
        let result = self
            .0
            .as_mut()
            .ok_or_else(|| failed("audio before start"))?;
        if audio.samples.len()
            > (MAX_HELPER_SYNTHESIS_BYTES / size_of::<f32>())
                .saturating_sub(result.audio.samples.len())
        {
            return Err(failed("buffered PCM limit exceeded"));
        }
        result
            .audio
            .samples
            .try_reserve(audio.samples.len())
            .map_err(failed)?;
        result.audio.samples.extend(audio.samples);
        Ok(())
    }
    fn markers(
        &mut self,
        _markers: Vec<SynthesisMarker>,
        anchors: Vec<ResolvedAnchor>,
    ) -> Result<(), TtsError> {
        self.0
            .as_mut()
            .ok_or_else(|| failed("marks before start"))?
            .anchors
            .extend(anchors);
        Ok(())
    }
}
