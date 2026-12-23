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

int ov_clarus_open(const char *tag, const char *id, clarus_engine **out,
                   int rate, float pitch, int range, int volume, int clarity) {
    const clarus_language *language = clarus_language_find(tag);
    if (!language || strcmp(language->tag, tag) != 0)
        return CLARUS_ERR_UNSUPPORTED;
    const clarus_voice *voice = clarus_language_find_voice(language, id);
    if (!voice || strcmp(voice->id, id) != 0)
        return CLARUS_ERR_NOT_FOUND;
    int baseline = (int)(voice->pitch * pitch + 0.5f);
    int rc = clarus_engine_new(tag, out);
    if (!rc) rc = clarus_engine_set_voice(*out, voice);
    if (!rc) rc = clarus_engine_set_param(*out, CLARUS_PARAM_RATE, rate);
    if (!rc) rc = clarus_engine_set_param(*out, CLARUS_PARAM_PITCH, baseline > 100 ? 100 : baseline);
    if (!rc && range >= 0) rc = clarus_engine_set_param(*out, CLARUS_PARAM_PITCH_RANGE, range);
    if (!rc) rc = clarus_engine_set_param(*out, CLARUS_PARAM_VOLUME, volume);
    if (!rc) rc = clarus_engine_set_param(*out, CLARUS_PARAM_CLARITY, clarity);
    if (rc && *out) {
        clarus_engine_free(*out);
        *out = NULL;
    }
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
    clarus_engine_set_handler(engine, NULL, NULL);
    return rc;
}
