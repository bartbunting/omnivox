#ifndef OMNIVOX_MOBILE_H
#define OMNIVOX_MOBILE_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
typedef struct OvWorker OvWorker;
typedef struct OvLoader OvLoader;
typedef struct OvToken OvToken;
typedef struct OvPcm OvPcm;
typedef struct OvMix OvMix;
OvWorker *ov_ios_worker_new(void);
void ov_ios_worker_free(OvWorker *);
typedef struct OvSynthesisAttempt OvSynthesisAttempt;
typedef enum { OvSpeechCancelled, OvSpeechSucceeded, OvSpeechFailed } OvSynthesisOutcome;
/* A permit covers one native synthesis attempt. Finish it once, including on Stop. */
OvSynthesisAttempt *ov_ios_synthesis_begin(const OvWorker *, bool *recovery);
void ov_ios_synthesis_finish(OvSynthesisAttempt *, OvSynthesisOutcome);
bool ov_ios_set_voices(OvWorker *, const char *rows_json, const char *preferred);
char *ov_ios_record(OvWorker *, const uint8_t *bytes, size_t length);
/* Local audition of a Base64 Omnivox envelope using the worker's current voice
   settings. The returned JSON array belongs to the caller. */
char *ov_ios_local_speech(const OvWorker *, const uint8_t *bytes, size_t length);
char *ov_ios_timing_sample(const OvWorker *, const uint8_t *bytes, size_t length);
typedef struct { uint32_t offset; uint32_t frame; } OvWordBoundary;
bool ov_ios_word_frame(uint32_t offset, bool after, const OvWordBoundary *, size_t count, uint32_t *frame);
/* Transfer one admitted presentation to its playback job. Prepare and render on
   a serial queue. All returned strings and PCM have caller ownership. */
typedef struct OvPresentation OvPresentation;
typedef struct { uint32_t frame; uint8_t precision; } OvAnchorFrame;
OvPresentation *ov_ios_take_presentation(OvWorker *);
/* Transfer preview evidence to the playback queue before preparing the audio.
   Finish consumes the handle and returns an owned control reply. */
typedef struct OvPreview OvPreview;
OvPreview *ov_ios_take_preview(OvPresentation *);
void ov_ios_preview_accepted(OvPreview *);
void ov_ios_preview_started(const OvPreview *);
typedef enum { OvPreviewCompleted, OvPreviewFailed, OvPreviewCancelled } OvPreviewStatus;
char *ov_ios_preview_finish(OvPreview *, uint8_t status);
void ov_ios_preview_free(OvPreview *);
char *ov_ios_take_notice(OvWorker *);
int32_t ov_ios_parts_remaining(OvWorker *);
void ov_ios_presentation_free(OvPresentation *);
void ov_ios_presentation_set_loudness(OvPresentation *, uint8_t boost_db);
/* Synchronously acquire each requested physical voice while the plan and its
   detached preview are exclusively owned. The platform retains successful handles. */
typedef bool (*OvVoiceLookup)(void *, const uint8_t *, size_t, const uint8_t *, size_t);
bool ov_ios_bind_voices(OvPresentation *, OvPreview *, void *, OvVoiceLookup);
char *ov_ios_prepare_presentation(OvPresentation *, const OvLoader *bundle, const OvLoader *personal, const OvToken *);
OvPcm *ov_ios_render_presentation(OvPresentation *, const float *, size_t sample_count, uint32_t rate,
    uint16_t channels, const OvAnchorFrame *, size_t anchor_count, const OvToken *);
char *ov_ios_playback_events(OvPresentation *);
OvPcm *ov_ios_presentation_tail(OvPresentation *);
void ov_ios_string_free(char *);
OvLoader *ov_ios_loader_new(const char *resource_root);
void ov_ios_loader_free(OvLoader *);
OvToken *ov_ios_token_new(void);
void ov_ios_cancel(const OvToken *);
void ov_ios_token_free(OvToken *);
OvPcm *ov_ios_tone(float hz, uint32_t ms, float gain, const OvToken *);
OvPcm *ov_ios_shaped_tone(const char *recipe_json, const OvToken *);
OvPcm *ov_ios_sound(const OvLoader *, const char *resource_id, float gain, const OvToken *);
const float *ov_ios_samples(const OvPcm *);
size_t ov_ios_frames(const OvPcm *);
void ov_ios_pcm_free(OvPcm *);
/* One serial owner per presentation. Each non-null PCM is owned by the caller.
   Empty PCM means the converter is waiting for more input. An overlay tail
   plays beyond the primary clock and contributes to tracked completion. */
OvMix *ov_ios_mix_new(void);
void ov_ios_mix_free(OvMix *);
bool ov_ios_mix_begin_voice(OvMix *, float master, const char *channel, const char *effects_json);
void ov_ios_mix_set_loudness(OvMix *, uint8_t boost_db);
bool ov_ios_mix_tone(OvMix *, bool insert, float hz, uint32_t ms, float gain, const OvToken *);
bool ov_ios_mix_shaped_tone(OvMix *, bool insert, const char *recipe_json, const OvToken *);
OvPcm *ov_ios_mix_speech(OvMix *, const float *, size_t sample_count, uint32_t rate,
                         uint16_t channels, bool end_voice, const OvToken *);
OvPcm *ov_ios_mix_finish(OvMix *, bool play_pending, OvPcm **tail, const OvToken *);
typedef struct { uint32_t frame; float hz; uint32_t ms; float gain; bool insert; } OvToneMark;
OvPcm *ov_ios_mix_marked(OvMix *, const float *, size_t sample_count, uint32_t rate, uint16_t channels,
                         const OvToneMark *, size_t mark_count, const OvToken *);
#endif
