#ifndef OMNIVOX_MOBILE_H
#define OMNIVOX_MOBILE_H
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
typedef struct OvWorker OvWorker;
typedef struct OvLoader OvLoader;
typedef struct OvToken OvToken;
typedef struct OvPcm OvPcm;
OvWorker *ov_ios_worker_new(void);
void ov_ios_worker_free(OvWorker *);
bool ov_ios_set_voices(OvWorker *, const char *rows_json, const char *preferred);
char *ov_ios_record(OvWorker *, const uint8_t *bytes, size_t length);
void ov_ios_string_free(char *);
OvLoader *ov_ios_loader_new(const char *resource_root);
void ov_ios_loader_free(OvLoader *);
OvToken *ov_ios_token_new(void);
void ov_ios_cancel(const OvToken *);
void ov_ios_token_free(OvToken *);
OvPcm *ov_ios_tone(float hz, uint32_t ms, float gain, const OvToken *);
OvPcm *ov_ios_sound(const OvLoader *, const char *resource_id, float gain, const OvToken *);
const float *ov_ios_samples(const OvPcm *);
size_t ov_ios_frames(const OvPcm *);
void ov_ios_pcm_free(OvPcm *);
#endif
