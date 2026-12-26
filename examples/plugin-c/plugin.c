/*
 * Karastella example format plugin in C (extension-and-abi section 2.8).
 *
 * Format "Example lyrics" (.exl), made up for teaching: the first line is
 * "#EXL", then one line per lyric line: "mm:ss.cc|text".
 *
 * Freestanding: no libc and no imports, so the module asks for no
 * permissions at all (the host refuses modules with imports). Everything a
 * plugin needs is here: a bump allocator, a small JSON reader for
 * write_input, JSON string escaping and UTF-8 checking.
 *
 * Build (wasi-sdk clang):
 *   clang --target=wasm32 -O2 -nostdlib -ffreestanding \
 *     -Wl,--no-entry -Wl,--strip-all -o example.wasm plugin.c
 *
 * License: MIT-0.
 */

#include <stddef.h>
#include <stdint.h>

#define EXPORT(name) __attribute__((export_name(name)))

/* ------------------------------------------------------------------ memory */

extern unsigned char __heap_base;
static uintptr_t heap_top;

void *memcpy(void *dst, const void *src, size_t n) {
    unsigned char *d = dst;
    const unsigned char *s = src;
    while (n--) *d++ = *s++;
    return dst;
}

void *memmove(void *dst, const void *src, size_t n) {
    unsigned char *d = dst;
    const unsigned char *s = src;
    if (d < s) {
        while (n--) *d++ = *s++;
    } else {
        d += n;
        s += n;
        while (n--) *--d = *--s;
    }
    return dst;
}

void *memset(void *dst, int c, size_t n) {
    unsigned char *d = dst;
    while (n--) *d++ = (unsigned char)c;
    return dst;
}

/* Bump allocator: nothing is freed; the host drops the whole instance
   after every call. Returns NULL when memory cannot grow (host limit). */
static void *alloc(size_t n) {
    if (!heap_top) heap_top = (uintptr_t)&__heap_base;
    uintptr_t p = (heap_top + 7u) & ~(uintptr_t)7u;
    uintptr_t end = p + n;
    if (end < p) return NULL;
    uintptr_t have = (uintptr_t)__builtin_wasm_memory_size(0) * 65536u;
    if (end > have) {
        uintptr_t pages = (end - have + 65535u) / 65536u;
        if (__builtin_wasm_memory_grow(0, pages) == (size_t)-1) return NULL;
    }
    heap_top = end;
    return (void *)p;
}

/* ------------------------------------------------------------------ output */

typedef struct {
    uint8_t *p;
    size_t len, cap;
    int fail;
} Buf;

static void put(Buf *b, const void *s, size_t n) {
    if (b->fail) return;
    if (b->len + n > b->cap) {
        size_t cap = b->cap ? b->cap * 2 : 256;
        while (cap < b->len + n) cap *= 2;
        uint8_t *np = alloc(cap);
        if (!np) {
            b->fail = 1;
            return;
        }
        if (b->len) memcpy(np, b->p, b->len);
        b->p = np;
        b->cap = cap;
    }
    memcpy(b->p + b->len, s, n);
    b->len += n;
}

static void put_s(Buf *b, const char *s) {
    size_t n = 0;
    while (s[n]) n++;
    put(b, s, n);
}

static void put_u64(Buf *b, uint64_t v) {
    char tmp[24];
    int i = 0;
    do {
        tmp[i++] = (char)('0' + v % 10);
        v /= 10;
    } while (v);
    while (i--) put(b, &tmp[i], 1);
}

static void put_2d(Buf *b, uint64_t v) {
    char t[2] = {(char)('0' + v / 10 % 10), (char)('0' + v % 10)};
    put(b, t, 2);
}

/* Length of a valid UTF-8 sequence at s (n bytes left), or 0 if invalid. */
static size_t utf8_len(const uint8_t *s, size_t n) {
    uint8_t c = s[0];
    if (c < 0x80) return 1;
    size_t len;
    uint32_t cp;
    if (c >= 0xC2 && c <= 0xDF) { len = 2; cp = c & 0x1F; }
    else if (c >= 0xE0 && c <= 0xEF) { len = 3; cp = c & 0x0F; }
    else if (c >= 0xF0 && c <= 0xF4) { len = 4; cp = c & 0x07; }
    else return 0;
    if (n < len) return 0;
    for (size_t i = 1; i < len; i++) {
        if ((s[i] & 0xC0) != 0x80) return 0;
        cp = (cp << 6) | (s[i] & 0x3F);
    }
    if ((len == 3 && cp < 0x800) || (len == 4 && (cp < 0x10000 || cp > 0x10FFFF))) return 0;
    if (cp >= 0xD800 && cp <= 0xDFFF) return 0;
    return len;
}

/* A JSON string; invalid UTF-8 becomes U+FFFD so the output stays valid. */
static void put_json_str(Buf *b, const uint8_t *s, size_t n) {
    static const char hex[] = "0123456789abcdef";
    put(b, "\"", 1);
    size_t i = 0;
    while (i < n) {
        uint8_t c = s[i];
        if (c == '"' || c == '\\') {
            char e[2] = {'\\', (char)c};
            put(b, e, 2);
            i++;
        } else if (c < 0x20) {
            char e[6] = {'\\', 'u', '0', '0', hex[c >> 4], hex[c & 15]};
            put(b, e, 6);
            i++;
        } else {
            size_t len = utf8_len(s + i, n - i);
            if (len) {
                put(b, s + i, len);
                i += len;
            } else {
                put(b, "\xEF\xBF\xBD", 3);
                i++;
            }
        }
    }
    put(b, "\"", 1);
}

static uint8_t *out_ptr;
static int32_t out_len;

static int32_t finish(Buf *b, int32_t status) {
    if (b->fail) {
        __builtin_trap(); /* out of memory: the host reports it */
    }
    out_ptr = b->p;
    out_len = (int32_t)b->len;
    return status;
}

/* ------------------------------------------------------------------ exports */

EXPORT("koto_api_version") int32_t koto_api_version(void) { return 1; }

EXPORT("koto_alloc") int32_t koto_alloc(int32_t n) {
    void *p = alloc(n < 0 ? 0 : (size_t)n);
    if (!p) __builtin_trap();
    return (int32_t)(uintptr_t)p;
}

EXPORT("koto_output_ptr") int32_t koto_output_ptr(void) { return (int32_t)(uintptr_t)out_ptr; }
EXPORT("koto_output_len") int32_t koto_output_len(void) { return out_len; }

static int starts_with(const uint8_t *s, size_t n, const char *lit) {
    size_t i = 0;
    for (; lit[i]; i++) {
        if (i >= n || s[i] != (uint8_t)lit[i]) return 0;
    }
    return 1;
}

static const uint8_t *skip_bom(const uint8_t *s, size_t *n) {
    if (*n >= 3 && s[0] == 0xEF && s[1] == 0xBB && s[2] == 0xBF) {
        *n -= 3;
        return s + 3;
    }
    return s;
}

EXPORT("koto_sniff")
int32_t koto_sniff(int32_t f, int32_t fl, int32_t head, int32_t head_len, int32_t e, int32_t el) {
    (void)f; (void)fl; (void)e; (void)el;
    size_t n = head_len < 0 ? 0 : (size_t)head_len;
    const uint8_t *s = skip_bom((const uint8_t *)(uintptr_t)head, &n);
    if (starts_with(s, n, "#EXL\n") || starts_with(s, n, "#EXL\r\n") || (n == 4 && starts_with(s, n, "#EXL")))
        return 950;
    return 0;
}

static int digit2(const uint8_t *s, uint64_t *v) {
    if (s[0] < '0' || s[0] > '9' || s[1] < '0' || s[1] > '9') return 0;
    *v = (uint64_t)(s[0] - '0') * 10 + (uint64_t)(s[1] - '0');
    return 1;
}

/* "mm:ss.cc|" -> milliseconds; 0 if the line does not match. */
static int parse_time(const uint8_t *s, size_t n, uint64_t *ms) {
    uint64_t m, sec, cs;
    if (n < 9 || s[2] != ':' || s[5] != '.' || s[8] != '|') return 0;
    if (!digit2(s, &m) || !digit2(s + 3, &sec) || !digit2(s + 6, &cs) || sec >= 60) return 0;
    *ms = (m * 60 + sec) * 1000 + cs * 10;
    return 1;
}

EXPORT("koto_read")
int32_t koto_read(int32_t f, int32_t fl, int32_t data, int32_t data_len, int32_t in, int32_t in_len) {
    (void)f; (void)fl; (void)in; (void)in_len;
    size_t n = data_len < 0 ? 0 : (size_t)data_len;
    const uint8_t *s = skip_bom((const uint8_t *)(uintptr_t)data, &n);
    Buf lines = {0}, diags = {0}, out = {0};
    uint64_t next_id = 2; /* 1 is the main track */
    size_t i = 0, src_line = 0;
    while (i < n) {
        size_t start = i;
        while (i < n && s[i] != '\n') i++;
        size_t end = i;
        if (i < n) i++;
        if (end > start && s[end - 1] == '\r') end--;
        src_line++;
        const uint8_t *l = s + start;
        size_t len = end - start;
        if (src_line == 1 && len == 4 && starts_with(l, len, "#EXL")) continue;
        int blank = 1;
        for (size_t k = 0; k < len; k++) {
            if (l[k] != ' ' && l[k] != '\t') { blank = 0; break; }
        }
        if (blank) continue;
        uint64_t ms;
        if (parse_time(l, len, &ms) && len > 9) {
            if (lines.len) put(&lines, ",", 1);
            put_s(&lines, "{\"id\":");
            put_u64(&lines, next_id);
            put_s(&lines, ",\"start\":");
            put_u64(&lines, ms);
            put_s(&lines, ",\"words\":[{\"id\":");
            put_u64(&lines, next_id + 1);
            put_s(&lines, ",\"text\":");
            put_json_str(&lines, l + 9, len - 9);
            put_s(&lines, "}]}");
            next_id += 2;
        } else {
            if (diags.len) put(&diags, ",", 1);
            put_s(&diags, "{\"severity\":\"warning\",\"code\":\"ext.bad_line\","
                          "\"message\":\"this line is not `mm:ss.cc|text`; it was skipped\","
                          "\"at\":{\"src_line\":");
            put_u64(&diags, src_line);
            put_s(&diags, "}}");
        }
    }
    put_s(&out, "{\"document\":{\"ir_version\":1,\"meta\":{},\"tracks\":[{\"id\":1,\"role\":\"main\"");
    if (lines.len) {
        put_s(&out, ",\"lines\":[");
        put(&out, lines.p, lines.len);
        put_s(&out, "]");
    }
    put_s(&out, "}],\"next_id\":");
    put_u64(&out, next_id);
    put_s(&out, ",\"source\":{\"format\":\"a2\",\"encoding\":\"utf-8\"}}");
    if (diags.len) {
        put_s(&out, ",\"diagnostics\":[");
        put(&out, diags.p, diags.len);
        put_s(&out, "]");
    }
    put_s(&out, "}");
    if (lines.fail || diags.fail) out.fail = 1;
    return finish(&out, 0);
}

/* ------------------------------------------------------------------ JSON reader */

typedef struct {
    const uint8_t *p, *e;
    int bad;
} J;

static void ws(J *j) {
    while (j->p < j->e && (*j->p == ' ' || *j->p == '\t' || *j->p == '\n' || *j->p == '\r')) j->p++;
}

static int peek(J *j) {
    ws(j);
    return j->p < j->e ? *j->p : -1;
}

static int eat(J *j, uint8_t c) {
    if (peek(j) == c) {
        j->p++;
        return 1;
    }
    return 0;
}

static int hexval(uint8_t c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static int hex4(J *j, uint32_t *v) {
    if (j->e - j->p < 4) return 0;
    uint32_t r = 0;
    for (int i = 0; i < 4; i++) {
        int h = hexval(j->p[i]);
        if (h < 0) return 0;
        r = (r << 4) | (uint32_t)h;
    }
    j->p += 4;
    *v = r;
    return 1;
}

static void put_cp(Buf *b, uint32_t cp) {
    uint8_t t[4];
    if (cp < 0x80) { t[0] = (uint8_t)cp; put(b, t, 1); }
    else if (cp < 0x800) { t[0] = (uint8_t)(0xC0 | cp >> 6); t[1] = (uint8_t)(0x80 | (cp & 0x3F)); put(b, t, 2); }
    else if (cp < 0x10000) {
        t[0] = (uint8_t)(0xE0 | cp >> 12); t[1] = (uint8_t)(0x80 | (cp >> 6 & 0x3F));
        t[2] = (uint8_t)(0x80 | (cp & 0x3F)); put(b, t, 3);
    } else {
        t[0] = (uint8_t)(0xF0 | cp >> 18); t[1] = (uint8_t)(0x80 | (cp >> 12 & 0x3F));
        t[2] = (uint8_t)(0x80 | (cp >> 6 & 0x3F)); t[3] = (uint8_t)(0x80 | (cp & 0x3F)); put(b, t, 4);
    }
}

/* A string value, unescaped into out (out may be NULL to skip it). */
static int str(J *j, Buf *out) {
    if (!eat(j, '"')) return 0;
    while (j->p < j->e) {
        uint8_t c = *j->p++;
        if (c == '"') return 1;
        if (c < 0x20) return 0;
        if (c != '\\') {
            if (out) put(out, &c, 1);
            continue;
        }
        if (j->p >= j->e) return 0;
        c = *j->p++;
        uint32_t cp;
        switch (c) {
            case '"': case '\\': case '/': cp = c; break;
            case 'b': cp = 8; break;
            case 'f': cp = 12; break;
            case 'n': cp = 10; break;
            case 'r': cp = 13; break;
            case 't': cp = 9; break;
            case 'u':
                if (!hex4(j, &cp)) return 0;
                if (cp >= 0xD800 && cp <= 0xDBFF) {
                    uint32_t lo;
                    if (j->e - j->p >= 6 && j->p[0] == '\\' && j->p[1] == 'u') {
                        j->p += 2;
                        if (!hex4(j, &lo)) return 0;
                        cp = (lo >= 0xDC00 && lo <= 0xDFFF) ? 0x10000 + ((cp - 0xD800) << 10) + (lo - 0xDC00) : 0xFFFD;
                    } else {
                        cp = 0xFFFD;
                    }
                } else if (cp >= 0xDC00 && cp <= 0xDFFF) {
                    cp = 0xFFFD;
                }
                break;
            default: return 0;
        }
        if (out) put_cp(out, cp);
    }
    return 0;
}

static int skip(J *j, int depth);

static int lit(J *j, const char *s) {
    ws(j);
    size_t i = 0;
    for (; s[i]; i++) {
        if (j->p + i >= j->e || j->p[i] != (uint8_t)s[i]) return 0;
    }
    j->p += i;
    return 1;
}

static int number(J *j, uint64_t *v, int *is_uint) {
    ws(j);
    const uint8_t *s = j->p;
    uint64_t r = 0;
    int digits = 0, ok = 1;
    if (j->p < j->e && *j->p == '-') { ok = 0; j->p++; }
    while (j->p < j->e && *j->p >= '0' && *j->p <= '9') {
        r = r * 10 + (uint64_t)(*j->p - '0');
        digits++;
        j->p++;
    }
    if (j->p < j->e && (*j->p == '.' || *j->p == 'e' || *j->p == 'E')) {
        ok = 0;
        while (j->p < j->e && (*j->p == '.' || *j->p == 'e' || *j->p == 'E' || *j->p == '+' ||
                               *j->p == '-' || (*j->p >= '0' && *j->p <= '9')))
            j->p++;
    }
    if (!digits || digits > 18) ok = ok && digits && digits <= 18;
    if (j->p == s) return 0;
    if (v) *v = r;
    if (is_uint) *is_uint = ok && digits > 0;
    return 1;
}

/* Iterate an object: call first with *started = 0; returns 1 with the key in
   key (unescaped) when there is another member, 0 at the end. */
static int member(J *j, int *started, Buf *key) {
    if (!*started) {
        if (!eat(j, '{')) { j->bad = 1; return 0; }
        *started = 1;
        if (eat(j, '}')) return 0;
    } else {
        if (eat(j, '}')) return 0;
        if (!eat(j, ',')) { j->bad = 1; return 0; }
    }
    key->len = 0;
    if (!str(j, key) || !eat(j, ':')) { j->bad = 1; return 0; }
    return 1;
}

/* Iterate an array: like member(). */
static int element(J *j, int *started) {
    if (!*started) {
        if (!eat(j, '[')) { j->bad = 1; return 0; }
        *started = 1;
        if (eat(j, ']')) return 0;
        return 1;
    }
    if (eat(j, ']')) return 0;
    if (!eat(j, ',')) { j->bad = 1; return 0; }
    return 1;
}

static int skip(J *j, int depth) {
    if (depth > 64) return 0;
    int c = peek(j);
    if (c == '"') return str(j, NULL);
    if (c == '{') {
        int st = 0;
        Buf k = {0};
        while (member(j, &st, &k)) {
            if (!skip(j, depth + 1)) return 0;
        }
        return !j->bad;
    }
    if (c == '[') {
        int st = 0;
        while (element(j, &st)) {
            if (!skip(j, depth + 1)) return 0;
        }
        return !j->bad;
    }
    if (c == 't') return lit(j, "true");
    if (c == 'f') return lit(j, "false");
    if (c == 'n') return lit(j, "null");
    return number(j, NULL, NULL);
}

static int key_is(Buf *k, const char *s) {
    size_t n = 0;
    while (s[n]) n++;
    if (k->len != n) return 0;
    for (size_t i = 0; i < n; i++) {
        if (k->p[i] != (uint8_t)s[i]) return 0;
    }
    return 1;
}

/* ------------------------------------------------------------------ losses */

/* What .exl cannot hold (formats/README section 8.3). The host counts,
   sorts and deduplicates the positions. */
enum {
    L_META, L_TRACK, L_UNPAIRED, L_PASSTHROUGH, L_UNTIMED, L_EMPTY, L_ROUNDING,
    L_LINE_END, L_SINGER, L_ATTRS, L_WORD_TIME, L_BOUNDARY, L_WORD_END,
    L_READING, L_PART, L_EMPHASIS, L_COUNT
};

static const char *const loss_code[L_COUNT] = {
    "loss.meta", "loss.track", "loss.unpaired_line", "loss.passthrough",
    "loss.untimed", "ext.empty_line", "loss.rounding", "loss.line_end",
    "loss.singer", "loss.format_attrs", "loss.word_time", "loss.unit_boundary",
    "loss.word_end", "loss.reading", "loss.part", "loss.emphasis",
};

typedef struct {
    Buf text;          /* the .exl file */
    Buf pos[L_COUNT];  /* positions per loss code: JSON objects, comma-separated */
    Buf rows;          /* where each written row came from (W-4) */
    Buf too_late;      /* lines after 99:59.99 (write.out_of_range) */
    uint64_t row;      /* rows written so far ("#EXL" is row 1) */
} Out;

static void put_at(Buf *b, uint64_t track, uint64_t line, const uint64_t *word) {
    if (b->len) put(b, ",", 1);
    put_s(b, "{\"track\":");
    put_u64(b, track);
    put_s(b, ",\"line\":");
    put_u64(b, line);
    if (word) {
        put_s(b, ",\"word\":");
        put_u64(b, *word);
    }
    put_s(b, "}");
}

static int uint_value(J *j, uint64_t *v) {
    int u;
    return number(j, v, &u) && u;
}

/* What the writer needs from one line. The words get a second pass because
   the line's start may come after them. */
typedef struct {
    int has_id, has_start, has_end, passthrough, singers, attrs;
    uint64_t id, start;
    const uint8_t *words_at;
} LineInfo;

static int line_info(J *j, LineInfo *li) {
    int st = 0;
    Buf key = {0}, kind = {0};
    while (member(j, &st, &key)) {
        if (key_is(&key, "id")) {
            if (!uint_value(j, &li->id)) return 0;
            li->has_id = 1;
        } else if (key_is(&key, "start")) {
            if (!uint_value(j, &li->start)) return 0;
            li->has_start = 1;
        } else if (key_is(&key, "kind")) {
            kind.len = 0;
            if (!str(j, &kind)) return 0;
            li->passthrough = key_is(&kind, "passthrough");
        } else {
            if (key_is(&key, "words")) {
                ws(j);
                li->words_at = j->p;
            } else if (key_is(&key, "end")) {
                li->has_end = 1;
            } else if (key_is(&key, "singers")) {
                li->singers = 1;
            } else if (key_is(&key, "format_attrs")) {
                li->attrs = 1;
            }
            if (!skip(j, 0)) return 0;
        }
    }
    return !j->bad && li->has_id;
}

/* One word: its text goes to lyric, what .exl cannot hold to the losses. */
static int write_word(J *j, Out *o, uint64_t track, const LineInfo *li, int index, Buf *lyric) {
    int st = 0, has_id = 0, has_start = 0;
    int lose[L_COUNT] = {0};
    uint64_t id = 0, start = 0;
    Buf key = {0};
    while (member(j, &st, &key)) {
        if (key_is(&key, "id")) {
            if (!uint_value(j, &id)) return 0;
            has_id = 1;
        } else if (key_is(&key, "text")) {
            if (!str(j, lyric)) return 0;
        } else if (key_is(&key, "start")) {
            if (!uint_value(j, &start)) return 0;
            has_start = 1;
        } else if (key_is(&key, "emphasis")) {
            if (lit(j, "true")) lose[L_EMPHASIS] = 1;
            else if (!lit(j, "false")) return 0;
        } else {
            if (key_is(&key, "end")) lose[L_WORD_END] = 1;
            else if (key_is(&key, "readings")) lose[L_READING] = 1;
            else if (key_is(&key, "part")) lose[L_PART] = 1;
            else if (key_is(&key, "format_attrs")) lose[L_ATTRS] = 1;
            if (!skip(j, 0)) return 0;
        }
    }
    if (j->bad || !has_id) return 0;
    /* The whole line is one unit: word boundaries and word times are lost. */
    lose[L_WORD_TIME] = has_start && (index > 0 || start != li->start);
    lose[L_BOUNDARY] = index > 0;
    for (int c = 0; c < L_COUNT; c++) {
        if (lose[c]) put_at(&o->pos[c], track, li->id, &id);
    }
    return 1;
}

/* One line of the main track: "mm:ss.cc|text\n". */
static int write_line(J *j, Out *o, uint64_t track) {
    LineInfo li = {0};
    if (!line_info(j, &li)) return 0;
    Buf *at = NULL;
    if (li.passthrough) at = &o->pos[L_PASSTHROUGH];
    else if (!li.has_start) at = &o->pos[L_UNTIMED];
    else if (li.start >= 100u * 60u * 1000u) at = &o->too_late; /* two digits of minutes */
    else if (!li.words_at) at = &o->pos[L_EMPTY]; /* "time|" reads back as a bad line */
    if (at) {
        put_at(at, track, li.id, NULL);
        return 1;
    }
    if (li.start % 10) put_at(&o->pos[L_ROUNDING], track, li.id, NULL);
    if (li.has_end) put_at(&o->pos[L_LINE_END], track, li.id, NULL);
    if (li.singers) put_at(&o->pos[L_SINGER], track, li.id, NULL);
    if (li.attrs) put_at(&o->pos[L_ATTRS], track, li.id, NULL);
    Buf lyric = {0};
    J wj = {li.words_at, j->e, 0};
    int wst = 0, index = 0;
    while (element(&wj, &wst)) {
        if (!write_word(&wj, o, track, &li, index++, &lyric)) return 0;
    }
    if (wj.bad) return 0;
    uint64_t cs = li.start / 10;
    put_2d(&o->text, cs / 6000);
    put(&o->text, ":", 1);
    put_2d(&o->text, cs / 100 % 60);
    put(&o->text, ".", 1);
    put_2d(&o->text, cs % 100);
    put(&o->text, "|", 1);
    put(&o->text, lyric.p, lyric.len);
    put(&o->text, "\n", 1);
    if (lyric.fail) o->text.fail = 1;
    o->row++;
    if (o->rows.len) put(&o->rows, ",", 1);
    put_s(&o->rows, "{\"row\":");
    put_u64(&o->rows, o->row);
    put_s(&o->rows, ",\"line\":");
    put_u64(&o->rows, li.id);
    put_s(&o->rows, ",\"role\":\"main\"}");
    return 1;
}

/* A line of another track: .exl has one track only. */
static int other_line(J *j, Out *o, uint64_t track, int code) {
    LineInfo li = {0};
    if (!line_info(j, &li)) return 0;
    if (!li.passthrough) put_at(&o->pos[code], track, li.id, NULL);
    return 1;
}

/* document.meta: .exl has no header, so every tag is lost. */
static int meta_tags(J *j, Out *o) {
    int st = 0;
    Buf key = {0};
    while (member(j, &st, &key)) {
        if (!key_is(&key, "tags")) {
            if (!skip(j, 0)) return 0;
            continue;
        }
        int ts = 0;
        uint64_t i = 0;
        while (element(j, &ts)) {
            if (!skip(j, 0)) return 0;
            Buf *b = &o->pos[L_META];
            if (b->len) put(b, ",", 1);
            put_s(b, "{\"tag\":");
            put_u64(b, i++);
            put_s(b, "}");
        }
        if (j->bad) return 0;
    }
    return !j->bad;
}

static int32_t fail_message(const char *msg) {
    Buf out = {0};
    put_s(&out, "{\"message\":");
    size_t n = 0;
    while (msg[n]) n++;
    put_json_str(&out, (const uint8_t *)msg, n);
    put_s(&out, "}");
    return finish(&out, 1);
}

EXPORT("koto_write")
int32_t koto_write(int32_t f, int32_t fl, int32_t in, int32_t in_len) {
    (void)f; (void)fl;
    J j = {(const uint8_t *)(uintptr_t)in, (const uint8_t *)(uintptr_t)in + (in_len < 0 ? 0 : in_len), 0};
    Out o = {0};
    Buf key = {0};
    put_s(&o.text, "#EXL\n");
    o.row = 1;
    int st = 0, found = 0;
    while (member(&j, &st, &key)) {
        if (!key_is(&key, "document")) {
            if (!skip(&j, 0)) return fail_message("write_input could not be parsed");
            continue;
        }
        found = 1;
        int dst = 0;
        Buf dk = {0};
        while (member(&j, &dst, &dk)) {
            if (key_is(&dk, "meta")) {
                if (!meta_tags(&j, &o)) return fail_message("bad meta");
                continue;
            }
            if (!key_is(&dk, "tracks")) {
                if (!skip(&j, 0)) return fail_message("write_input could not be parsed");
                continue;
            }
            int ts = 0;
            while (element(&j, &ts)) {
                /* The role may come after the lines: remember where the lines are. */
                int tst = 0, has_id = 0;
                uint64_t tid = 0;
                const uint8_t *lines_at = NULL;
                Buf tk = {0}, role = {0};
                while (member(&j, &tst, &tk)) {
                    if (key_is(&tk, "role")) {
                        if (!str(&j, &role)) return fail_message("bad role");
                    } else if (key_is(&tk, "id")) {
                        if (!uint_value(&j, &tid)) return fail_message("bad track id");
                        has_id = 1;
                    } else if (key_is(&tk, "lines")) {
                        ws(&j);
                        lines_at = j.p;
                        if (!skip(&j, 0)) return fail_message("bad lines");
                    } else if (!skip(&j, 0)) {
                        return fail_message("write_input could not be parsed");
                    }
                }
                if (j.bad || !has_id) return fail_message("write_input could not be parsed");
                if (lines_at) {
                    int main = key_is(&role, "main");
                    int code = key_is(&role, "translation") || key_is(&role, "romanization")
                                   ? L_UNPAIRED
                                   : L_TRACK;
                    J lj = {lines_at, j.e, 0};
                    int ls = 0;
                    while (element(&lj, &ls)) {
                        int ok = main ? write_line(&lj, &o, tid) : other_line(&lj, &o, tid, code);
                        if (!ok) return fail_message("bad line");
                    }
                    if (lj.bad) return fail_message("bad lines");
                }
            }
            if (j.bad) return fail_message("write_input could not be parsed");
        }
        if (j.bad) return fail_message("write_input could not be parsed");
    }
    if (j.bad || !found) return fail_message("write_input could not be parsed");
    Buf out = {0};
    if (o.too_late.len) {
        /* Times the format cannot write: not a loss; nothing is written (X-4). */
        put_s(&out, "{\"error\":{\"code\":\"write.out_of_range\",\"positions\":[");
        put(&out, o.too_late.p, o.too_late.len);
        put_s(&out, "]}}");
        if (o.too_late.fail) out.fail = 1;
        return finish(&out, 0);
    }
    put_s(&out, "{\"files\":[{\"role\":\"main\",\"text\":");
    put_json_str(&out, o.text.p, o.text.len);
    put_s(&out, "}]");
    int any = 0;
    for (int c = 0; c < L_COUNT; c++) {
        Buf *b = &o.pos[c];
        if (!b->len) continue;
        put_s(&out, any ? "," : ",\"losses\":[");
        any = 1;
        put_s(&out, "{\"code\":\"");
        put_s(&out, loss_code[c]);
        put_s(&out, "\",\"positions\":[");
        put(&out, b->p, b->len);
        put_s(&out, "]}");
        if (b->fail) out.fail = 1;
    }
    if (any) put_s(&out, "]");
    if (o.rows.len) {
        put_s(&out, ",\"lines\":[");
        put(&out, o.rows.p, o.rows.len);
        put_s(&out, "]");
    }
    put_s(&out, "}");
    if (o.text.fail || o.rows.fail) out.fail = 1;
    return finish(&out, 0);
}
