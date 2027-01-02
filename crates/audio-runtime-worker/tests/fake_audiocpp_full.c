/* SPDX-License-Identifier: GPL-3.0-or-later
 * A stand-in libaudiocpp with every entry point the worker calls. Not an engine: each result
 * reports back what the worker fed in, so a test can see it. */
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

typedef struct { char path[512]; } audiocpp_model;
typedef struct { char task[16]; char model[512]; } audiocpp_session;
typedef struct { char text[256]; char set_text_lang[16]; char lang[16]; size_t frames; int rate; int channels; } audiocpp_request;
typedef struct { char text[1200]; char lang[16]; char task[16]; long long frames; float pcm[8]; } audiocpp_result;

uint32_t audiocpp_abi_version(void) { return (0u << 16) | (7u << 8); }
const char *audiocpp_last_error(void) { return "fake failure"; }
int audiocpp_registry_create(const char *c, void **out) { (void)c; *out = malloc(1); return 0; }
void audiocpp_registry_free(void *r) { free(r); }

int audiocpp_model_load(void *r, const char *path, const void *c, const void *o, audiocpp_model **out) {
    (void)r; (void)c; (void)o;
    if (strstr(path, "broken")) return 3;
    *out = calloc(1, sizeof **out);
    snprintf((*out)->path, sizeof (*out)->path, "%s", path);
    return 0;
}
void audiocpp_model_free(audiocpp_model *m) { free(m); }

int audiocpp_session_create(const audiocpp_model *m, const char *task, const char *mode, const void *b, const void *o,
                            audiocpp_session **out) {
    (void)mode; (void)b; (void)o;
    *out = calloc(1, sizeof **out);
    snprintf((*out)->task, sizeof (*out)->task, "%s", task);
    snprintf((*out)->model, sizeof (*out)->model, "%s", strrchr(m->path, '/') + 1);
    return 0;
}
void audiocpp_session_free(audiocpp_session *s) { free(s); }

audiocpp_request *audiocpp_request_create(void) { return calloc(1, sizeof(audiocpp_request)); }
void audiocpp_request_free(audiocpp_request *r) { free(r); }
int audiocpp_request_set_text(audiocpp_request *r, const char *text, const char *lang) {
    snprintf(r->text, sizeof r->text, "%s", text);
    snprintf(r->set_text_lang, sizeof r->set_text_lang, "%s", lang ? lang : "");
    return 0;
}
int audiocpp_request_set_text_language(audiocpp_request *r, const char *lang) {
    snprintf(r->lang, sizeof r->lang, "%s", lang);
    return 0;
}
int audiocpp_request_set_audio(audiocpp_request *r, const float *s, size_t frames, int rate, int channels) {
    (void)s; r->frames = frames; r->rate = rate; r->channels = channels;
    return 0;
}
int audiocpp_request_set_option(audiocpp_request *r, const char *k, const char *v) { (void)r; (void)k; (void)v; return 0; }

int audiocpp_session_run(audiocpp_session *s, const audiocpp_request *q, audiocpp_result **out) {
    if (strstr(q->text, "hang")) sleep(30);
    if (strstr(q->text, "abort")) abort();
    *out = calloc(1, sizeof **out);
    snprintf((*out)->task, sizeof (*out)->task, "%s", s->task);
    snprintf((*out)->lang, sizeof (*out)->lang, "%s", q->lang[0] ? q->lang : q->set_text_lang);
    snprintf((*out)->text, sizeof (*out)->text, "model=%s task=%s rate=%d ch=%d text=%s option_lang=%s", s->model, s->task,
             q->rate, q->channels, q->text, q->set_text_lang);
    (*out)->frames = (long long)q->frames;
    return 0;
}
void audiocpp_result_free(audiocpp_result *r) { free(r); }
int audiocpp_result_audio(const audiocpp_result *r, const float **s, size_t *frames, int *rate, int *ch) {
    if (strcmp(r->task, "tts")) return 7;
    *s = r->pcm; *frames = 8; *rate = 24000; *ch = 1;
    return 0;
}
int audiocpp_result_text(const audiocpp_result *r, const char **text, const char **lang) {
    *text = r->text; *lang = r->lang;
    return 0;
}
size_t audiocpp_result_segment_count(const audiocpp_result *r) { return !strcmp(r->task, "vad") || !strcmp(r->task, "asr"); }
int audiocpp_result_segment(const audiocpp_result *r, size_t i, int64_t *a, int64_t *b, float *c, const char **t) {
    (void)i; *a = 0; *b = r->frames; *c = 0.5f; *t = "span";
    return 0;
}
size_t audiocpp_result_word_count(const audiocpp_result *r) { return !strcmp(r->task, "align"); }
int audiocpp_result_word(const audiocpp_result *r, size_t i, const char **w, int64_t *a, int64_t *b, float *c) {
    (void)i; *w = "word"; *a = 1; *b = r->frames; *c = 1.0f;
    return 0;
}
size_t audiocpp_result_speaker_turn_count(const audiocpp_result *r) { (void)r; return 0; }
int audiocpp_result_speaker_turn(const audiocpp_result *r, size_t i, int64_t *a, int64_t *b, const char **s, float *c,
                                 const char **t) {
    (void)r; (void)i; (void)a; (void)b; (void)s; (void)c; (void)t;
    return 6;
}
