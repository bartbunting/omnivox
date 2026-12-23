// Keep the layouts, enum values and ownership rules of clarus.h on the C side.
#include <clarus.h>
#include <string.h>

typedef int (*receiver)(void *, const int16_t *, size_t, uint64_t, int32_t);
struct stream {
    receiver receive;
    void *context;
};

static int forward(void *user, const clarus_event *ev) {
    struct stream *stream = user;
    if (ev->type != CLARUS_EVENT_AUDIO && ev->type != CLARUS_EVENT_MARK)
        return CLARUS_CONTINUE;
    int audio = ev->type == CLARUS_EVENT_AUDIO;
    return stream->receive(stream->context, audio ? ev->samples : NULL,
                           audio ? ev->sample_count : 0, ev->offset, audio ? 0 : ev->id)
        ? CLARUS_STOP : CLARUS_CONTINUE;
}

// Look up a preset without enumerating (and unpacking) all the language packs.
int ov_clarus_voice(const char *tag, size_t index, const char **id,
                    const char **name, int32_t *gender) {
    const clarus_language *language = clarus_language_find(tag);
    if (!language || strcmp(language->tag, tag) != 0)
        return 0;
    const clarus_voice *voice = clarus_language_voice(language, index);
    if (!voice)
        return 0;
    *id = voice->id;
    *name = voice->name;
    *gender = voice->gender;
    return 1;
}

// -1 retains the preset value. Reset before restoring a voice so a previous
// style, cancelled sentence or change of output rate cannot affect this one.
struct ov_clarus_settings {
    int32_t rate, range, volume, clarity, head_size, roughness, breathiness;
    int32_t sample_rate, wideband;
    float pitch;
};

int ov_clarus_configure(clarus_engine *engine, const char *tag, const char *id,
                        const struct ov_clarus_settings *s, int reuse) {
    const clarus_language *language = clarus_language_find(tag);
    if (!language || strcmp(language->tag, tag) != 0)
        return CLARUS_ERR_UNSUPPORTED;
    const clarus_voice *voice = clarus_language_find_voice(language, id);
    if (!voice || strcmp(voice->id, id) != 0)
        return CLARUS_ERR_NOT_FOUND;
    int baseline = (int)(voice->pitch * s->pitch + 0.5f);
    int rc = reuse ? clarus_engine_reset(engine) : CLARUS_OK;
    if (!rc) rc = clarus_engine_set_voice(engine, voice);
    if (!rc) rc = clarus_engine_set_param(engine, CLARUS_PARAM_RATE, s->rate);
    if (!rc) rc = clarus_engine_set_param(engine, CLARUS_PARAM_PITCH, baseline > 100 ? 100 : baseline);
    if (!rc && s->range >= 0) rc = clarus_engine_set_param(engine, CLARUS_PARAM_PITCH_RANGE, s->range);
    if (!rc) rc = clarus_engine_set_param(engine, CLARUS_PARAM_VOLUME, s->volume);
    if (!rc) rc = clarus_engine_set_param(engine, CLARUS_PARAM_CLARITY, s->clarity);
    if (!rc && s->head_size >= 0) rc = clarus_engine_set_param(engine, CLARUS_PARAM_HEAD_SIZE, s->head_size);
    if (!rc && s->roughness >= 0) rc = clarus_engine_set_param(engine, CLARUS_PARAM_ROUGHNESS, s->roughness);
    if (!rc && s->breathiness >= 0) rc = clarus_engine_set_param(engine, CLARUS_PARAM_BREATHINESS, s->breathiness);
    if (!rc) rc = clarus_engine_set_param(engine, CLARUS_PARAM_SAMPLE_RATE, s->sample_rate);
    if (!rc) rc = clarus_engine_set_param(engine, CLARUS_PARAM_WIDEBAND, s->wideband);
    return rc;
}

// Plain UTF-8 only. Marks are ordered byte boundaries validated by Rust.
// Clarus consumes this stack-owned callback context synchronously.
int ov_clarus_render(clarus_engine *engine, const char *text, size_t length,
                     const size_t *offsets, size_t count, receiver receive, void *context) {
    struct stream stream = { receive, context };
    int rc = clarus_engine_set_handler(engine, forward, &stream);
    size_t start = 0;
    for (size_t i = 0; !rc && i < count; i++) {
        size_t end = offsets[i];
        if (end < start || end > length) {
            rc = CLARUS_ERR_INVALID_ARGUMENT;
            break;
        }
        if (end > start)
            rc = clarus_engine_push_text(engine, text + start, end - start, 0);
        if (!rc) rc = clarus_engine_push_mark(engine, (int32_t)i + 1);
        start = end;
    }
    if (!rc && start < length)
        rc = clarus_engine_push_text(engine, text + start, length - start, 0);
    if (!rc) rc = clarus_engine_finish(engine);
    int detached = clarus_engine_set_handler(engine, NULL, NULL);
    return rc ? rc : detached;
}
