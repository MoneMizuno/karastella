/* Karastella player-bridge 用戶端的實作（說明見 karastella_bridge.h）。
 *
 * 執行緒：
 * - 呼叫端（播放器的回呼）：組好一行 JSON、排進佇列、叫醒背景執行緒；只持鎖做指標的搬動，不碰通道。
 * - 背景執行緒：連線、驗證伺服器、送出、讀 welcome、ping、重試。每一次讀寫都有期限。
 *
 * 協定、佇列、重送的規則兩個平台共用；平台各自的只有鎖、事件、執行緒與連線：
 * - Windows：具名管道、重疊 I/O；取消後等不到完成的 I/O，它用到的記憶體（kb_conn）刻意不釋放。
 * - Linux：抽象命名空間的 Unix socket、poll；SO_PEERCRED 驗證伺服器的使用者。
 */
#ifdef _WIN32
#ifndef _WIN32_WINNT
#define _WIN32_WINNT 0x0601 /* GetNamedPipeServerProcessId、CancelIoEx（Windows 7 以上） */
#endif
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <sddl.h>
#elif defined(__linux__)
#ifndef _GNU_SOURCE
#define _GNU_SOURCE /* struct ucred、pipe2、dladdr */
#endif
#include <dlfcn.h>
#include <errno.h>
#include <fcntl.h>
#include <poll.h>
#include <pthread.h>
#include <signal.h>
#include <stddef.h>
#include <stdio.h>
#include <sys/socket.h>
#include <sys/stat.h>
#include <sys/un.h>
#include <time.h>
#include <unistd.h>
#else
#error "player-bridge 用戶端目前只支援 Windows 與 Linux"
#endif
#include <stdlib.h>
#include <string.h>

#include "karastella_bridge.h"

/* 協定第 1 版的上限（和核心的 bridge 模組相同） */
#define KB_MAX_LINE 65536u /* 一則（不含結尾的 \n） */
#define KB_MAX_PATH 32768u
#define KB_MAX_TEXT 1024u
#define KB_MAX_TAGS 32
#define KB_MAX_TAG_KEY 64u
#define KB_MAX_TAGS_TOTAL 16384u
/* 用戶端自己的（暫定，PV-70） */
#define KB_QUEUE_MAX 64
#define KB_WELCOME_MAX 1024u /* welcome 只解析固定欄位、一則最多 1 KiB */
#define KB_DRAIN_MS 1000.0   /* 寫入失敗時讀完剩下的資料 */
#define KB_CLOSE_MS 300      /* kb_close 最多等背景執行緒多久 */
#define KB_BYE_MS 150.0      /* 結束時送佇列與 bye 的期限（在 KB_CLOSE_MS 之內） */
#define KB_CANCEL_MS 100     /* 取消 I/O 之後等它完成（Windows） */
#define KB_READ_ROUNDS 64    /* 一輪最多收幾塊（每塊 512 位元組） */


/* ── 平台的小零件：鎖、計數、事件（叫醒、結束） */

#ifdef _WIN32

typedef LONG kb_num;
typedef CRITICAL_SECTION kb_mutex;
typedef HANDLE kb_event;
typedef HANDLE kb_thread;
typedef WCHAR kb_name; /* 通道名稱的字元 */
#define mutex_init(m) InitializeCriticalSection(m)
#define mutex_free(m) DeleteCriticalSection(m)
#define mutex_lock(m) EnterCriticalSection(m)
#define mutex_unlock(m) LeaveCriticalSection(m)
#define num_set(p, v) ((void)InterlockedExchange((p), (v)))
#define num_inc(p) ((void)InterlockedIncrement(p))
#define num_get(p) (*(p))

/* manual＝設定之後一直是設定的；否則等到它的那一次就清掉 */
static int event_new(kb_event *e, int manual)
{
    *e = CreateEventW(NULL, manual ? TRUE : FALSE, FALSE, NULL);
    return *e != NULL;
}
static void event_free(kb_event *e)
{
    if (*e)
        CloseHandle(*e);
    *e = NULL;
}
static void event_set(kb_event *e) { SetEvent(*e); }

#else

typedef long kb_num;
typedef pthread_mutex_t kb_mutex;
/* 非阻塞的管道：寫一個位元組＝設定；叫醒用的等到之後讀光，結束用的不讀 */
typedef struct {
    int rd, wr;
} kb_event;
typedef struct {
    pthread_t id;
    kb_event done; /* 背景執行緒結束時設定（pthread_join 沒有期限） */
} kb_thread;
typedef char kb_name;
#define mutex_init(m) ((void)pthread_mutex_init((m), NULL))
#define mutex_free(m) ((void)pthread_mutex_destroy(m))
#define mutex_lock(m) ((void)pthread_mutex_lock(m))
#define mutex_unlock(m) ((void)pthread_mutex_unlock(m))
#define num_set(p, v) __atomic_store_n((p), (v), __ATOMIC_SEQ_CST)
#define num_inc(p) ((void)__atomic_add_fetch((p), 1, __ATOMIC_SEQ_CST))
#define num_get(p) __atomic_load_n((p), __ATOMIC_SEQ_CST)

static int event_new(kb_event *e, int manual)
{
    int fd[2];
    (void)manual;
    if (pipe2(fd, O_CLOEXEC | O_NONBLOCK) != 0)
        return 0;
    e->rd = fd[0];
    e->wr = fd[1];
    return 1;
}
static void event_free(kb_event *e)
{
    if (e->rd >= 0)
        close(e->rd);
    if (e->wr >= 0)
        close(e->wr);
    e->rd = e->wr = -1;
}
static void event_set(kb_event *e)
{
    /* 管道滿了＝已經設定過 */
    while (write(e->wr, "", 1) < 0 && errno == EINTR) {
    }
}
static void event_clear(kb_event *e)
{
    char junk[64];
    for (;;) {
        ssize_t n = read(e->rd, junk, sizeof junk);
        if (n < (ssize_t)sizeof junk && !(n < 0 && errno == EINTR))
            return;
    }
}

#endif

struct kb_conn;

struct kb_client {
    kb_mutex lock;
    kb_event wake;    /* 有新訊息（等到就清掉） */
    kb_event stop_ev; /* kb_close（一直是設定的） */
    kb_thread thread;
    volatile kb_num stop;
    volatile kb_num status;
    volatile kb_num connects, lines_sent, dropped, write_timeouts;
    char player[33];
    char *player_version, *adapter_version;
    kb_console_fn console;
    void *console_ctx;
    kb_mutex say_lock;   /* 回報訊息的期間拿著：kb_close 等它，之後播放器那一邊的物件才可以放掉 */
    kb_name *pipe_name;
    double retry_ms, reject_retry_ms, write_ms, ping_ms;
    /* 以下由 lock 保護 */
    char *queue[KB_QUEUE_MAX];
    int qn;
    char *pending_pos;   /* 最新的位置（還沒送） */
    char *last_pos;      /* 最近的位置（重新連上時重送） */
    char *replay_np;     /* 目前的曲目（replay:true） */
    char *replay_state;  /* 目前的播放狀態（replay:true） */
};

/* ── 時鐘與行程 */

#ifdef _WIN32

KB_API double kb_mono_ms(void)
{
    static volatile LONGLONG freq;
    LARGE_INTEGER now;
    if (freq == 0) {
        LARGE_INTEGER f;
        QueryPerformanceFrequency(&f);
        freq = f.QuadPart;
    }
    QueryPerformanceCounter(&now);
    /* 拆成整數部分再換算，計數很大時不失精度 */
    return (double)(now.QuadPart / freq) * 1000.0 + (double)(now.QuadPart % freq) * 1000.0 / (double)freq;
}

static long long my_pid(void) { return (long long)GetCurrentProcessId(); }

#else

KB_API double kb_mono_ms(void)
{
    struct timespec now;
    if (clock_gettime(CLOCK_MONOTONIC, &now) != 0)
        return 0.0;
    return (double)now.tv_sec * 1000.0 + (double)now.tv_nsec / 1.0e6;
}

static long long my_pid(void) { return (long long)getpid(); }

#endif

/* ── 組字串 */

typedef struct {
    char *p;
    size_t n, cap;
    int oom;
} buf;

static void b_put(buf *b, const void *s, size_t n)
{
    if (b->oom)
        return;
    if (b->n + n + 1 > b->cap) {
        size_t cap = b->cap ? b->cap : 256;
        while (cap < b->n + n + 1)
            cap *= 2;
        char *q = (char *)realloc(b->p, cap);
        if (!q) {
            b->oom = 1;
            return;
        }
        b->p = q;
        b->cap = cap;
    }
    memcpy(b->p + b->n, s, n);
    b->n += n;
    b->p[b->n] = 0;
}

static void b_cstr(buf *b, const char *s) { b_put(b, s, strlen(s)); }

/* 整數（不經 printf：不受播放器設的地區格式影響） */
static void b_i64(buf *b, long long v)
{
    char t[24];
    int i = 0;
    unsigned long long u = v < 0 ? 0ULL - (unsigned long long)v : (unsigned long long)v;
    do {
        t[i++] = (char)('0' + (int)(u % 10));
        u /= 10;
    } while (u);
    if (v < 0)
        t[i++] = '-';
    while (i)
        b_put(b, &t[--i], 1);
}

/* 毫秒（小數 3 位；小數點一律是 .） */
static void b_ms(buf *b, double ms)
{
    if (!(ms >= 0.0) || ms > 9.0e15)
        ms = 0.0;
    long long whole = (long long)ms;
    long long frac = (long long)((ms - (double)whole) * 1000.0 + 0.5);
    if (frac >= 1000) {
        whole++;
        frac -= 1000;
    }
    b_i64(b, whole);
    char t[4] = {'.', (char)('0' + (int)(frac / 100)), (char)('0' + (int)(frac / 10 % 10)), (char)('0' + (int)(frac % 10))};
    b_put(b, t, 4);
}

/* 一個 UTF-8 字（嚴格：不收過長的編碼、代理字元、超過 U+10FFFF）。回傳長度 1～4；不合法回 0。 */
static size_t u8_next(const unsigned char *s, size_t n, unsigned *cp)
{
    unsigned c = s[0], v, min;
    size_t len, i;
    if (c < 0x80) {
        *cp = c;
        return 1;
    }
    if (c >= 0xC2 && c <= 0xDF) {
        len = 2;
        v = c & 0x1F;
        min = 0x80;
    } else if (c >= 0xE0 && c <= 0xEF) {
        len = 3;
        v = c & 0x0F;
        min = 0x800;
    } else if (c >= 0xF0 && c <= 0xF4) {
        len = 4;
        v = c & 0x07;
        min = 0x10000;
    } else {
        return 0;
    }
    if (n < len)
        return 0;
    for (i = 1; i < len; i++) {
        if ((s[i] & 0xC0) != 0x80)
            return 0;
        v = (v << 6) | (s[i] & 0x3F);
    }
    if (v < min || v > 0x10FFFF || (v >= 0xD800 && v <= 0xDFFF))
        return 0;
    *cp = v;
    return len;
}

/* 控制字元（和核心用的 Rust char::is_control 相同：C0、DEL、C1） */
static int is_control(unsigned cp) { return cp < 0x20 || (cp >= 0x7F && cp <= 0x9F); }

/* JSON 字串（含引號）。不合法的 UTF-8 換成 U+FFFD；值（跳脫前）超過 max 位元組時在字的邊界截斷。 */
static void b_jtext(buf *b, const char *s, size_t max)
{
    static const char hex[] = "0123456789abcdef";
    const unsigned char *p = (const unsigned char *)s;
    size_t n = strlen(s), i = 0, used = 0;
    b_put(b, "\"", 1);
    while (i < n) {
        unsigned cp;
        size_t len = u8_next(p + i, n - i, &cp);
        const char *bytes = (const char *)p + i;
        size_t out = len;
        if (len == 0) {
            cp = 0xFFFD;
            bytes = "\xEF\xBF\xBD";
            out = 3;
            len = 1;
        }
        if (used + out > max)
            break;
        used += out;
        if (cp == '"' && out == 1) {
            b_put(b, "\\\"", 2);
        } else if (cp == '\\' && out == 1) {
            b_put(b, "\\\\", 2);
        } else if (out == 1 && cp < 0x20) {
            char e[6] = {'\\', 'u', '0', '0', hex[cp >> 4], hex[cp & 15]};
            b_put(b, e, 6);
        } else {
            b_put(b, bytes, out);
        }
        i += len;
    }
    b_put(b, "\"", 1);
}

/* b_jtext 送出的值（跳脫前）有幾位元組 */
static size_t text_len(const char *s, size_t max)
{
    const unsigned char *p = (const unsigned char *)s;
    size_t n = strlen(s), i = 0, used = 0;
    while (i < n) {
        unsigned cp;
        size_t len = u8_next(p + i, n - i, &cp);
        size_t out = len ? len : 3;
        if (used + out > max)
            break;
        used += out;
        i += len ? len : 1;
    }
    return used;
}

/* 合規的 UTF-8、沒有控制字元、長度在 max 以內 */
static int clean_utf8(const char *s, size_t max)
{
    const unsigned char *p = (const unsigned char *)s;
    size_t n = strlen(s), i = 0;
    if (n > max)
        return 0;
    while (i < n) {
        unsigned cp;
        size_t len = u8_next(p + i, n - i, &cp);
        if (len == 0 || is_control(cp))
            return 0;
        i += len;
    }
    return 1;
}

static int ascii_alpha(char c) { return (c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z'); }
static int ascii_digit(char c) { return c >= '0' && c <= '9'; }

/* 路徑：絕不截斷、不替換；不合規就不送（核心 bridge 的 path 規則） */
static int path_ok(const char *s)
{
    if (!s || !clean_utf8(s, KB_MAX_PATH))
        return 0;
    if (ascii_alpha(s[0]) && s[1] == ':' && (s[2] == '\\' || s[2] == '/'))
        return 1;
    if ((s[0] == '\\' && s[1] == '\\') || s[0] == '/')
        return 1;
    const char *sep = strstr(s, "://");
    if (!sep || sep == s)
        return 0;
    for (const char *q = s; q < sep; q++) {
        if (!(ascii_alpha(*q) || ascii_digit(*q) || *q == '+' || *q == '-' || *q == '.'))
            return 0;
    }
    return 1;
}

/* 小寫英數字＋extra 裡的字元，1～max 位元組 */
static int ident_ok(const char *s, size_t max, const char *extra)
{
    size_t n = s ? strlen(s) : 0;
    if (n == 0 || n > max)
        return 0;
    for (size_t i = 0; i < n; i++) {
        char c = s[i];
        if (!((c >= 'a' && c <= 'z') || ascii_digit(c) || (c && strchr(extra, c))))
            return 0;
    }
    return 1;
}

static void head(buf *b, const char *type)
{
    b_cstr(b, "{\"v\":1,\"type\":\"");
    b_cstr(b, type);
    b_put(b, "\"", 1);
}

/* 收尾：replay 時加 "replay":true；整則（不含 \n）超過上限或記憶體不足回 NULL */
static char *finish(buf *b, int replay)
{
    if (replay)
        b_cstr(b, ",\"replay\":true");
    b_cstr(b, "}\n");
    if (b->oom || b->n - 1 > KB_MAX_LINE) {
        free(b->p);
        return NULL;
    }
    return b->p;
}

static char *dup_str(const char *s)
{
    if (!s)
        return NULL;
    size_t n = strlen(s) + 1;
    char *d = (char *)malloc(n);
    if (d)
        memcpy(d, s, n);
    return d;
}

/* ── 訊息 */

static char *build_hello(kb_client *c)
{
    buf b = {0};
    head(&b, "hello");
    b_cstr(&b, ",\"player\":");
    b_jtext(&b, c->player, KB_MAX_TEXT);
    if (c->player_version) {
        b_cstr(&b, ",\"player_version\":");
        b_jtext(&b, c->player_version, KB_MAX_TEXT);
    }
    if (c->adapter_version) {
        b_cstr(&b, ",\"adapter_version\":");
        b_jtext(&b, c->adapter_version, KB_MAX_TEXT);
    }
    b_cstr(&b, ",\"pid\":");
    b_i64(&b, my_pid());
    return finish(&b, 0);
}

static int tag_key_ok(const char *k) { return k && k[0] && clean_utf8(k, KB_MAX_TAG_KEY); }

/* 標籤：照順序收，鍵不合規或重複的略過；超過 32 項或合計 16 KiB 就停（核心 bridge 的 tags 規則） */
static void b_tags(buf *b, const kb_track *t)
{
    const char *seen[KB_MAX_TAGS];
    int count = 0;
    size_t total = 0;
    b_cstr(b, ",\"tags\":{");
    for (int i = 0; t->tags && i < t->tag_count; i++) {
        const char *k = t->tags[2 * i], *v = t->tags[2 * i + 1];
        if (!tag_key_ok(k) || !v)
            continue;
        int dup = 0;
        for (int j = 0; j < count; j++)
            dup |= strcmp(seen[j], k) == 0;
        if (dup)
            continue;
        size_t raw = text_len(v, KB_MAX_TEXT);
        if (count >= KB_MAX_TAGS || total + strlen(k) + raw > KB_MAX_TAGS_TOTAL)
            break;
        total += strlen(k) + raw;
        if (count)
            b_put(b, ",", 1);
        b_jtext(b, k, KB_MAX_TAG_KEY);
        b_put(b, ":", 1);
        b_jtext(b, v, KB_MAX_TEXT);
        seen[count++] = k;
    }
    b_put(b, "}", 1);
}

/* drop：0＝全部、1＝不送 tags、2＝再拿掉 album、3＝artist、4＝title、5＝path */
static char *build_np(const kb_track *t, int drop, int replay)
{
    buf b = {0};
    head(&b, "now_playing");
    if (drop < 5 && path_ok(t->path)) {
        b_cstr(&b, ",\"path\":");
        b_jtext(&b, t->path, KB_MAX_PATH);
    }
    if (t->subsong >= 0 && t->subsong <= 0xFFFFFFFFLL) {
        b_cstr(&b, ",\"subsong\":");
        b_i64(&b, t->subsong);
    }
    if (drop < 4 && t->title) {
        b_cstr(&b, ",\"title\":");
        b_jtext(&b, t->title, KB_MAX_TEXT);
    }
    if (drop < 3 && t->artist) {
        b_cstr(&b, ",\"artist\":");
        b_jtext(&b, t->artist, KB_MAX_TEXT);
    }
    if (drop < 2 && t->album) {
        b_cstr(&b, ",\"album\":");
        b_jtext(&b, t->album, KB_MAX_TEXT);
    }
    if (t->duration_ms >= 0) {
        b_cstr(&b, ",\"duration_ms\":");
        b_i64(&b, t->duration_ms);
    }
    if (drop < 1 && t->tags && t->tag_count > 0)
        b_tags(&b, t);
    return finish(&b, replay);
}

static char *build_np_fit(const kb_track *t, int replay)
{
    for (int drop = 0; drop <= 5; drop++) {
        char *line = build_np(t, drop, replay);
        if (line)
            return line;
    }
    return NULL;
}

static char *build_state(const char *state, double mono, int replay)
{
    buf b = {0};
    head(&b, "state");
    b_cstr(&b, ",\"state\":\"");
    b_cstr(&b, state);
    b_cstr(&b, "\",\"mono_clock_ms\":");
    b_ms(&b, mono);
    return finish(&b, replay);
}

static char *build_pos(const char *type, long long pos_ms, double mono)
{
    buf b = {0};
    head(&b, type);
    b_cstr(&b, ",\"pos_ms\":");
    b_i64(&b, pos_ms < 0 ? 0 : pos_ms);
    b_cstr(&b, ",\"mono_clock_ms\":");
    b_ms(&b, mono);
    return finish(&b, 0);
}

/* 位置＋速率（rate 以千分之一為單位寫成小數；0.1～10 以外不帶） */
static char *build_pos_rate(long long pos_ms, double mono, double rate)
{
    buf b = {0};
    head(&b, "position");
    b_cstr(&b, ",\"pos_ms\":");
    b_i64(&b, pos_ms < 0 ? 0 : pos_ms);
    b_cstr(&b, ",\"mono_clock_ms\":");
    b_ms(&b, mono);
    if (rate >= 0.1 && rate <= 10.0) {
        b_cstr(&b, ",\"rate\":");
        b_ms(&b, rate);
    }
    return finish(&b, 0);
}

static char *build_simple(const char *type)
{
    buf b = {0};
    head(&b, type);
    return finish(&b, 0);
}

/* ── 身分與通道的名稱（§3.1） */

#ifdef _WIN32

/* 行程的權杖資訊；storage 由呼叫端給 */
static int token_info(HANDLE process, TOKEN_INFORMATION_CLASS cls, void *storage, DWORD size)
{
    HANDLE tok;
    DWORD got = 0;
    if (!OpenProcessToken(process, TOKEN_QUERY, &tok))
        return 0;
    BOOL ok = GetTokenInformation(tok, cls, storage, size, &got);
    CloseHandle(tok);
    return ok != 0;
}

/* 完整性等級的 RID（例：SECURITY_MANDATORY_MEDIUM_RID）；取不到回 -1 */
static long integrity(HANDLE process)
{
    union {
        TOKEN_MANDATORY_LABEL label;
        BYTE bytes[256];
    } u;
    if (!token_info(process, TokenIntegrityLevel, &u, sizeof u))
        return -1;
    PSID sid = u.label.Label.Sid;
    if (!sid || !IsValidSid(sid))
        return -1;
    UCHAR n = *GetSidSubAuthorityCount(sid);
    if (n == 0)
        return -1;
    return (long)*GetSidSubAuthority(sid, (DWORD)n - 1);
}

KB_API int kb_server_trusted(unsigned long pid)
{
    union {
        TOKEN_USER user;
        BYTE bytes[256];
    } mine, theirs;
    HANDLE self = GetCurrentProcess();
    if (!token_info(self, TokenUser, &mine, sizeof mine))
        return 0;
    long my_level = integrity(self);
    HANDLE h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, FALSE, (DWORD)pid);
    if (!h)
        return 0;
    int ok = token_info(h, TokenUser, &theirs, sizeof theirs) && EqualSid(mine.user.User.Sid, theirs.user.User.Sid);
    long their_level = ok ? integrity(h) : -1;
    CloseHandle(h);
    return ok && my_level >= 0 && their_level >= my_level;
}

/* \\.\pipe\karastella-bridge-<使用者 SID>-<工作階段> */
static WCHAR *default_name(void)
{
    union {
        TOKEN_USER user;
        BYTE bytes[256];
    } u;
    LPWSTR sid = NULL;
    DWORD session = 0;
    if (!token_info(GetCurrentProcess(), TokenUser, &u, sizeof u) || !ConvertSidToStringSidW(u.user.User.Sid, &sid))
        return NULL;
    if (!ProcessIdToSessionId(GetCurrentProcessId(), &session)) {
        LocalFree(sid);
        return NULL;
    }
    static const WCHAR prefix[] = L"\\\\.\\pipe\\karastella-bridge-";
    size_t pn = wcslen(prefix), sn = wcslen(sid);
    WCHAR *out = (WCHAR *)malloc((pn + sn + 1 + 10 + 1) * sizeof(WCHAR));
    if (out) {
        WCHAR digits[12];
        int i = 0;
        DWORD s = session;
        do {
            digits[i++] = (WCHAR)(L'0' + s % 10);
            s /= 10;
        } while (s);
        memcpy(out, prefix, pn * sizeof(WCHAR));
        memcpy(out + pn, sid, sn * sizeof(WCHAR));
        size_t at = pn + sn;
        out[at++] = L'-';
        while (i)
            out[at++] = digits[--i];
        out[at] = 0;
    }
    LocalFree(sid);
    return out;
}

static WCHAR *name_of(const char *s)
{
    int n = MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, s, -1, NULL, 0);
    if (n <= 0)
        return NULL;
    WCHAR *w = (WCHAR *)malloc((size_t)n * sizeof(WCHAR));
    if (w && MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, s, -1, w, n) != n) {
        free(w);
        return NULL;
    }
    return w;
}

#else

/* 行程的使用者（測試用；連線時驗的是 SO_PEERCRED，見 try_connect） */
KB_API int kb_server_trusted(unsigned long pid)
{
    char path[40];
    struct stat st;
    snprintf(path, sizeof path, "/proc/%lu", pid);
    return stat(path, &st) == 0 && st.st_uid == getuid();
}

/* 抽象命名空間的 karastella-bridge-<uid>（和伺服器 bridge_unix.rs 的 pipe_name 相同） */
static char *default_name(void)
{
    char name[48];
    snprintf(name, sizeof name, "karastella-bridge-%lu", (unsigned long)getuid());
    return dup_str(name);
}

static char *name_of(const char *s) { return dup_str(s); }

#endif

/* ── 伺服器的回話 */

/* 讀到一半的一行 */
typedef struct {
    char line[KB_WELCOME_MAX + 1];
    size_t ln;
    int skipping;
} kb_reader;

static void set_status(kb_client *c, kb_num s) { num_set(&c->status, s); }

static void say(kb_client *c, const char *msg)
{
    /* 正在關閉：播放器那一邊的物件可能馬上就不在了，不再回報 */
    mutex_lock(&c->say_lock);
    if (c->console && !num_get(&c->stop))
        c->console(c->console_ctx, msg);
    mutex_unlock(&c->say_lock);
}

/* JSON 裡 "key": 之後的值（只認伺服器寫的固定欄位；不是完整的 JSON 解析） */
static const char *json_value(const char *line, const char *key)
{
    size_t kn = strlen(key);
    const char *p = line;
    while ((p = strchr(p, '"')) != NULL) {
        if (strncmp(p + 1, key, kn) == 0 && p[1 + kn] == '"') {
            const char *q = p + 2 + kn;
            while (*q == ' ' || *q == '\t')
                q++;
            if (*q == ':') {
                q++;
                while (*q == ' ' || *q == '\t')
                    q++;
                return q;
            }
        }
        p++;
    }
    return NULL;
}

static int starts(const char *p, const char *lit) { return p && strncmp(p, lit, strlen(lit)) == 0; }

/* 伺服器→外掛只有 welcome（第 1 版不送 config）；其他的略過 */
static void on_line(kb_client *c, const char *line)
{
    if (!starts(json_value(line, "type"), "\"welcome\""))
        return;
    const char *acc = json_value(line, "accepted");
    if (starts(acc, "true")) {
        set_status(c, KB_ACCEPTED);
        return;
    }
    if (!starts(acc, "false"))
        return;
    const char *reason = json_value(line, "reason");
    kb_num s = KB_REJECTED_OTHER;
    if (starts(reason, "\"version\""))
        s = KB_REJECTED_VERSION;
    else if (starts(reason, "\"busy\""))
        s = KB_REJECTED_BUSY;
    else if (starts(reason, "\"user\""))
        s = KB_REJECTED_USER;
    set_status(c, s);
}

static int rejected(kb_client *c)
{
    kb_num s = num_get(&c->status);
    return s >= KB_REJECTED_VERSION && s <= KB_REJECTED_OTHER;
}

/* 收到的位元組：切成一行一行（連線的欄位只有背景執行緒用） */
static void feed(kb_client *c, kb_reader *r, const char *data, size_t n)
{
    for (size_t i = 0; i < n; i++) {
        char ch = data[i];
        if (ch == '\n') {
            if (!r->skipping) {
                r->line[r->ln] = 0;
                on_line(c, r->line);
            }
            r->ln = 0;
            r->skipping = 0;
        } else if (!r->skipping) {
            if (r->ln < KB_WELCOME_MAX)
                r->line[r->ln++] = ch;
            else
                r->skipping = 1;
        }
    }
}

/* ── 一條連線（背景執行緒專用）。平台各自的：try_connect、conn_close、pump_read、conn_write、wait_work、wait_read */

enum { CONNECT_NONE, CONNECT_OK, CONNECT_UNTRUSTED };

#ifdef _WIN32

typedef struct kb_conn {
    HANDLE pipe;
    OVERLAPPED rd, wr;
    char chunk[512];
    kb_reader reader;
    int read_pending;
    char *wbuf;
    size_t wcap;
    /* 取消之後等不到完成的 I/O：這塊記憶體（OVERLAPPED 與緩衝區）不可以再釋放 */
    int stuck;
} kb_conn;

static void conn_free(kb_conn *k)
{
    if (!k || k->stuck)
        return; /* 刻意洩漏：核心可能還會寫進 OVERLAPPED 與緩衝區 */
    if (k->rd.hEvent)
        CloseHandle(k->rd.hEvent);
    if (k->wr.hEvent)
        CloseHandle(k->wr.hEvent);
    free(k->wbuf);
    free(k);
}

static kb_conn *conn_new(HANDLE pipe)
{
    kb_conn *k = (kb_conn *)calloc(1, sizeof *k);
    if (!k)
        return NULL;
    k->pipe = pipe;
    k->rd.hEvent = CreateEventW(NULL, TRUE, FALSE, NULL);
    k->wr.hEvent = CreateEventW(NULL, TRUE, FALSE, NULL);
    if (!k->rd.hEvent || !k->wr.hEvent) {
        conn_free(k);
        return NULL;
    }
    return k;
}

/* 取消一個 I/O、最多等 ms；等不到就把整條連線標成不可釋放 */
static void cancel_wait(kb_conn *k, OVERLAPPED *ov, DWORD ms)
{
    DWORD n;
    CancelIoEx(k->pipe, ov);
    WaitForSingleObject(ov->hEvent, ms);
    if (!GetOverlappedResult(k->pipe, ov, &n, FALSE) && GetLastError() == ERROR_IO_INCOMPLETE)
        k->stuck = 1;
}

static void conn_close(kb_conn *k)
{
    if (!k)
        return;
    if (k->read_pending && !k->stuck)
        cancel_wait(k, &k->rd, KB_CANCEL_MS);
    CloseHandle(k->pipe);
    conn_free(k);
}

static int start_read(kb_conn *k)
{
    if (!ReadFile(k->pipe, k->chunk, (DWORD)sizeof k->chunk, NULL, &k->rd) && GetLastError() != ERROR_IO_PENDING)
        return 0;
    k->read_pending = 1;
    return 1;
}

/* 收已經完成的讀取並接著讀；斷線回 0 */
static int pump_read(kb_client *c, kb_conn *k)
{
    int rounds = 0;
    while (k->read_pending) {
        DWORD got = 0;
        /* 對方一直送：這一輪先到這裡，其他的事（位置、關閉）才輪得到 */
        if (num_get(&c->stop) || ++rounds > KB_READ_ROUNDS)
            return 1;
        if (!GetOverlappedResult(k->pipe, &k->rd, &got, FALSE)) {
            if (GetLastError() == ERROR_IO_INCOMPLETE)
                return 1;
            k->read_pending = 0;
            return 0;
        }
        k->read_pending = 0;
        feed(c, &k->reader, k->chunk, got);
        if (!start_read(k))
            return 0;
    }
    return 1;
}

/* 寫一則，最多等到 deadline（kb_mono_ms 的時刻）。abortable：kb_close 時立刻取消。成功回 1。 */
static int conn_write(kb_client *c, kb_conn *k, const char *data, size_t n, double deadline, int abortable)
{
    DWORD wrote = 0;
    if (k->stuck)
        return 0;
    if (n > k->wcap) {
        char *q = (char *)realloc(k->wbuf, n);
        if (!q)
            return 0;
        k->wbuf = q;
        k->wcap = n;
    }
    memcpy(k->wbuf, data, n);
    if (!WriteFile(k->pipe, k->wbuf, (DWORD)n, NULL, &k->wr) && GetLastError() != ERROR_IO_PENDING)
        return 0;
    for (;;) {
        if (GetOverlappedResult(k->pipe, &k->wr, &wrote, FALSE)) {
            if (wrote != n)
                return 0;
            num_inc(&c->lines_sent);
            return 1;
        }
        if (GetLastError() != ERROR_IO_INCOMPLETE)
            return 0;
        double now = kb_mono_ms();
        if (now >= deadline) {
            num_inc(&c->write_timeouts);
            break;
        }
        HANDLE hs[2] = {k->wr.hEvent, c->stop_ev};
        DWORD r = WaitForMultipleObjects(abortable ? 2 : 1, hs, FALSE, (DWORD)(deadline - now) + 1);
        if (r == WAIT_OBJECT_0 + 1)
            break;
    }
    cancel_wait(k, &k->wr, KB_CANCEL_MS);
    return 0;
}

static int try_connect(kb_client *c, kb_conn **out)
{
    HANDLE h = CreateFileW(c->pipe_name, GENERIC_READ | GENERIC_WRITE, 0, NULL, OPEN_EXISTING,
                           FILE_FLAG_OVERLAPPED | SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION, NULL);
    if (h == INVALID_HANDLE_VALUE)
        return CONNECT_NONE;
    ULONG server = 0;
    if (!GetNamedPipeServerProcessId(h, &server) || !kb_server_trusted(server)) {
        CloseHandle(h);
        return CONNECT_UNTRUSTED;
    }
    kb_conn *k = conn_new(h);
    if (!k) {
        CloseHandle(h);
        return CONNECT_NONE;
    }
    if (!start_read(k)) {
        conn_close(k);
        return CONNECT_NONE;
    }
    *out = k;
    return CONNECT_OK;
}

/* 等到有新訊息、要結束、（連著時）有東西可讀，最多 ms */
static void wait_work(kb_client *c, kb_conn *k, double ms)
{
    HANDLE hs[3] = {c->stop_ev, c->wake, k ? k->rd.hEvent : NULL};
    WaitForMultipleObjects(k ? 3 : 2, hs, FALSE, ms <= 0 ? 0 : (DWORD)ms + 1);
}

/* 等到有東西可讀（回 1）；要結束或過了 ms 回 0 */
static int wait_read(kb_client *c, kb_conn *k, double ms)
{
    /* 要結束的事件排在前面：兩個都亮著時回前面那一個，讀取還沒收走也不會一直當成「有東西可讀」 */
    HANDLE hs[2] = {c->stop_ev, k->rd.hEvent};
    return WaitForMultipleObjects(2, hs, FALSE, (DWORD)ms + 1) == WAIT_OBJECT_0 + 1;
}

static int still_reading(const kb_conn *k) { return k->read_pending && !k->stuck; }

/* ── 背景執行緒的開始與結束 */

static void run(kb_client *c);

static DWORD WINAPI worker(LPVOID arg)
{
    run((kb_client *)arg);
    return 0;
}

static int thread_start(kb_client *c)
{
    c->thread = CreateThread(NULL, 0, worker, c, 0, NULL);
    return c->thread != NULL;
}

static const char kb_module_anchor = 0;

/* 最多等 KB_CLOSE_MS；等不到回 0，並把這個模組釘住（播放器卸載外掛之後程式碼還在） */
static int thread_join(kb_client *c)
{
    int ended = WaitForSingleObject(c->thread, KB_CLOSE_MS) == WAIT_OBJECT_0;
    if (!ended) {
        HMODULE self;
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS | GET_MODULE_HANDLE_EX_FLAG_PIN,
                           (LPCWSTR)(const void *)&kb_module_anchor, &self);
    }
    CloseHandle(c->thread);
    return ended;
}

#else

typedef struct kb_conn {
    int fd;
    kb_reader reader;
} kb_conn;

/* poll 的期限：進位到整數毫秒，一次最多等一分鐘（呼叫端會再算一次） */
static int poll_ms(double ms) { return ms <= 0 ? 0 : ms > 60000.0 ? 60000 : (int)ms + 1; }

static void conn_close(kb_conn *k)
{
    if (!k)
        return;
    close(k->fd);
    free(k);
}

/* 收已經到的；斷線回 0 */
static int pump_read(kb_client *c, kb_conn *k)
{
    char chunk[512];
    /* 對方一直送：這一輪先到這裡，其他的事（位置、關閉）才輪得到 */
    for (int rounds = 0; !num_get(&c->stop) && rounds < KB_READ_ROUNDS; rounds++) {
        ssize_t n = recv(k->fd, chunk, sizeof chunk, MSG_DONTWAIT);
        if (n > 0)
            feed(c, &k->reader, chunk, (size_t)n);
        else if (n == 0)
            return 0;
        else if (errno != EINTR)
            return errno == EAGAIN || errno == EWOULDBLOCK;
    }
    return 1;
}

/* 寫一則，最多等到 deadline（kb_mono_ms 的時刻）。abortable：kb_close 時立刻停。成功回 1。
 * 寫了一半就停的那一則不完整：呼叫端一律接著斷線。 */
static int conn_write(kb_client *c, kb_conn *k, const char *data, size_t n, double deadline, int abortable)
{
    size_t at = 0;
    while (at < n) {
        ssize_t w = send(k->fd, data + at, n - at, MSG_NOSIGNAL | MSG_DONTWAIT);
        if (w > 0) {
            at += (size_t)w;
            continue;
        }
        if (w < 0 && errno == EINTR)
            continue;
        if (w == 0 || (errno != EAGAIN && errno != EWOULDBLOCK))
            return 0;
        double now = kb_mono_ms();
        if (now >= deadline) {
            num_inc(&c->write_timeouts);
            return 0;
        }
        struct pollfd f[2] = {{k->fd, POLLOUT, 0}, {abortable ? c->stop_ev.rd : -1, POLLIN, 0}};
        poll(f, 2, poll_ms(deadline - now));
        if (f[1].revents)
            return 0;
    }
    num_inc(&c->lines_sent);
    return 1;
}

static int try_connect(kb_client *c, kb_conn **out)
{
    struct sockaddr_un a;
    size_t n = strlen(c->pipe_name);
    memset(&a, 0, sizeof a);
    a.sun_family = AF_UNIX;
    if (n == 0 || n + 1 > sizeof a.sun_path)
        return CONNECT_NONE;
    /* 抽象命名空間：第一個位元組是 0，長度算到名稱的最後一個字 */
    memcpy(a.sun_path + 1, c->pipe_name, n);
    /* 非阻塞：伺服器還沒接的連線排滿時馬上回來，等下次再試 */
    int fd = socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC | SOCK_NONBLOCK, 0);
    if (fd < 0)
        return CONNECT_NONE;
    if (connect(fd, (struct sockaddr *)&a, (socklen_t)(offsetof(struct sockaddr_un, sun_path) + 1 + n)) != 0) {
        close(fd);
        return CONNECT_NONE;
    }
    /* 抽象命名空間誰都可以先佔：在聽的那個行程要是自己這個使用者的 */
    struct ucred peer;
    socklen_t len = sizeof peer;
    if (getsockopt(fd, SOL_SOCKET, SO_PEERCRED, &peer, &len) != 0 || len != sizeof peer || peer.uid != getuid()) {
        close(fd);
        return CONNECT_UNTRUSTED;
    }
    kb_conn *k = (kb_conn *)calloc(1, sizeof *k);
    if (!k) {
        close(fd);
        return CONNECT_NONE;
    }
    k->fd = fd;
    *out = k;
    return CONNECT_OK;
}

static void wait_work(kb_client *c, kb_conn *k, double ms)
{
    struct pollfd f[3] = {{c->stop_ev.rd, POLLIN, 0}, {c->wake.rd, POLLIN, 0}, {k ? k->fd : -1, POLLIN, 0}};
    poll(f, 3, poll_ms(ms));
    if (f[1].revents)
        event_clear(&c->wake);
}

static int wait_read(kb_client *c, kb_conn *k, double ms)
{
    struct pollfd f[2] = {{k->fd, POLLIN, 0}, {c->stop_ev.rd, POLLIN, 0}};
    poll(f, 2, poll_ms(ms));
    return f[0].revents != 0 && f[1].revents == 0;
}

static int still_reading(const kb_conn *k)
{
    (void)k;
    return 1;
}

/* ── 背景執行緒的開始與結束 */

static void run(kb_client *c);

static void *worker(void *arg)
{
    kb_client *c = (kb_client *)arg;
    run(c);
    event_set(&c->thread.done);
    return NULL;
}

static int thread_start(kb_client *c)
{
    sigset_t all, old;
    if (!event_new(&c->thread.done, 1))
        return 0;
    /* 播放器自己的訊號不要送到這條執行緒 */
    sigfillset(&all);
    pthread_sigmask(SIG_SETMASK, &all, &old);
    int r = pthread_create(&c->thread.id, NULL, worker, c);
    pthread_sigmask(SIG_SETMASK, &old, NULL);
    if (r != 0)
        event_free(&c->thread.done);
    return r == 0;
}

static const char kb_module_anchor = 0;

static int thread_join(kb_client *c)
{
    struct pollfd f = {c->thread.done.rd, POLLIN, 0};
    double end = kb_mono_ms() + KB_CLOSE_MS;
    double left = KB_CLOSE_MS;
    while (left > 0 && !f.revents) {
        poll(&f, 1, poll_ms(left));
        left = end - kb_mono_ms();
    }
    if (f.revents) {
        pthread_join(c->thread.id, NULL);
        event_free(&c->thread.done);
        return 1;
    }
    /* 等不到：把這個程式庫釘住（播放器卸載外掛之後程式碼還在） */
    Dl_info me;
    pthread_detach(c->thread.id);
    if (dladdr(&kb_module_anchor, &me) && me.dli_fname)
        (void)dlopen(me.dli_fname, RTLD_NOW | RTLD_NODELETE);
    return 0;
}

#endif

/* ── 佇列與送出 */

static void free_lines(char **items, int n)
{
    for (int i = 0; i < n; i++)
        free(items[i]);
}

/* 沒連著時：排著的訊息丟掉（曲目、狀態、位置另外記著，連上時重送） */
static void discard_queue(kb_client *c)
{
    mutex_lock(&c->lock);
    free_lines(c->queue, c->qn);
    c->qn = 0;
    free(c->pending_pos);
    c->pending_pos = NULL;
    mutex_unlock(&c->lock);
}

/* 送出佇列（照順序）與最新的位置；寫入失敗回 0（剩下的丟掉） */
static int flush(kb_client *c, kb_conn *k, double *last_send, double deadline_cap, int abortable)
{
    char *items[KB_QUEUE_MAX + 1];
    int n;
    mutex_lock(&c->lock);
    n = c->qn;
    memcpy(items, c->queue, sizeof(char *) * (size_t)n);
    c->qn = 0;
    if (c->pending_pos)
        items[n++] = c->pending_pos;
    c->pending_pos = NULL;
    mutex_unlock(&c->lock);
    for (int i = 0; i < n; i++) {
        double now = kb_mono_ms();
        double deadline = now + c->write_ms;
        if (deadline > deadline_cap)
            deadline = deadline_cap;
        if (!conn_write(c, k, items[i], strlen(items[i]), deadline, abortable)) {
            free_lines(items + i, n - i);
            return 0;
        }
        *last_send = kb_mono_ms();
        free(items[i]);
    }
    return 1;
}

static int send_now(kb_client *c, kb_conn *k, const char *line, double *last_send)
{
    if (!line)
        return 1;
    if (!conn_write(c, k, line, strlen(line), kb_mono_ms() + c->write_ms, 1))
        return 0;
    *last_send = kb_mono_ms();
    return 1;
}

/* 剛連上：hello、目前的曲目與狀態（replay）、最近的位置（§3.4） */
static int greet(kb_client *c, kb_conn *k, double *last_send)
{
    char *hello = build_hello(c);
    char *np, *st, *pos;
    mutex_lock(&c->lock);
    free_lines(c->queue, c->qn); /* 排著的曲目、狀態已經包含在重送的兩則裡 */
    c->qn = 0;
    free(c->pending_pos);
    c->pending_pos = NULL;
    np = dup_str(c->replay_np);
    st = dup_str(c->replay_state);
    pos = dup_str(c->last_pos);
    mutex_unlock(&c->lock);
    int ok = hello && send_now(c, k, hello, last_send) && send_now(c, k, np, last_send) &&
             send_now(c, k, st, last_send) && send_now(c, k, pos, last_send);
    free(hello);
    free(np);
    free(st);
    free(pos);
    return ok;
}

/* 寫入失敗之後：先把讀取端剩下的讀完（最多 1 秒；可能有 welcome{accepted:false}） */
static void drain_reads(kb_client *c, kb_conn *k)
{
    double end = kb_mono_ms() + KB_DRAIN_MS;
    while (still_reading(k) && !rejected(c) && !num_get(&c->stop)) {
        if (!pump_read(c, k) || !still_reading(k) || rejected(c))
            return;
        double now = kb_mono_ms();
        if (now >= end || !wait_read(c, k, end - now))
            return;
    }
}

static void report(kb_client *c, kb_num s)
{
    switch (s) {
    case KB_UNTRUSTED:
        say(c, KB_BRAND ": the " KB_LYRICS " process belongs to another user or runs at a lower integrity level "
               "(for example, the player runs as administrator and " KB_LYRICS " does not). Nothing was sent; "
               "retrying in 60 seconds.");
        break;
    case KB_REJECTED_VERSION:
        say(c, KB_BRAND ": " KB_LYRICS " does not support this plugin's protocol version; update the plugin or "
               KB_LYRICS ". Retrying in 60 seconds.");
        break;
    case KB_REJECTED_BUSY:
        say(c, KB_BRAND ": " KB_LYRICS " has too many players connected. Retrying in 60 seconds.");
        break;
    case KB_REJECTED_USER:
        say(c, KB_BRAND ": " KB_LYRICS " rejected this player (different user). Retrying in 60 seconds.");
        break;
    case KB_REJECTED_OTHER:
        say(c, KB_BRAND ": " KB_LYRICS " rejected the connection. Retrying in 60 seconds.");
        break;
    default:
        break;
    }
}

/* 背景執行緒：連線、送出、ping、重試，直到 kb_close */
static void run(kb_client *c)
{
    kb_conn *k = NULL;
    double retry_at = 0, last_send = 0;
    kb_num reported = KB_DISCONNECTED;
    while (!num_get(&c->stop)) {
        double now = kb_mono_ms();
        if (!k) {
            if (now < retry_at) {
                wait_work(c, NULL, retry_at - now);
                discard_queue(c);
                continue;
            }
            int r = try_connect(c, &k);
            if (r == CONNECT_UNTRUSTED) {
                set_status(c, KB_UNTRUSTED);
                if (reported != KB_UNTRUSTED)
                    report(c, KB_UNTRUSTED);
                reported = KB_UNTRUSTED;
                retry_at = now + c->reject_retry_ms;
                continue;
            }
            if (r != CONNECT_OK) {
                retry_at = now + c->retry_ms;
                continue;
            }
            set_status(c, KB_CONNECTED);
            reported = KB_CONNECTED;
            num_inc(&c->connects);
            if (!greet(c, k, &last_send)) {
                drain_reads(c, k);
                goto lost;
            }
            continue;
        }
        wait_work(c, k, last_send + c->ping_ms - now);
        if (num_get(&c->stop))
            break;
        if (!pump_read(c, k) || rejected(c))
            goto lost;
        if (!flush(c, k, &last_send, 1e300, 1)) {
            drain_reads(c, k);
            goto lost;
        }
        if (kb_mono_ms() - last_send >= c->ping_ms) {
            char *ping = build_simple("ping");
            int ok = send_now(c, k, ping, &last_send);
            free(ping);
            if (!ok) {
                drain_reads(c, k);
                goto lost;
            }
        }
        continue;
    lost:
        conn_close(k);
        k = NULL;
        if (rejected(c)) {
            kb_num s = num_get(&c->status);
            if (reported != s)
                report(c, s);
            reported = s;
            retry_at = kb_mono_ms() + c->reject_retry_ms;
        } else {
            set_status(c, KB_DISCONNECTED);
            reported = KB_DISCONNECTED;
            retry_at = kb_mono_ms() + c->retry_ms;
        }
    }
    /* 結束：排著的與 bye 在期限內送（不可中止，期限本身就是上限），之後關掉 */
    if (k) {
        double cap = kb_mono_ms() + KB_BYE_MS;
        if (flush(c, k, &last_send, cap, 0)) {
            char *bye = build_simple("bye");
            if (bye)
                conn_write(c, k, bye, strlen(bye), cap, 0);
            free(bye);
        }
        conn_close(k);
    }
    set_status(c, KB_DISCONNECTED);
}

/* ── 對外的函式 */

static void client_free(kb_client *c)
{
    free_lines(c->queue, c->qn);
    free(c->pending_pos);
    free(c->last_pos);
    free(c->replay_np);
    free(c->replay_state);
    free(c->player_version);
    free(c->adapter_version);
    free(c->pipe_name);
    event_free(&c->wake);
    event_free(&c->stop_ev);
    mutex_free(&c->lock);
    mutex_free(&c->say_lock);
    free(c);
}

static char *version_copy(const char *s)
{
    /* 顯示用的字串：送出時再截斷與替換；這裡只限制長度免得無謂的大字串 */
    if (!s)
        return NULL;
    size_t n = strlen(s);
    if (n > KB_MAX_TEXT * 4)
        n = KB_MAX_TEXT * 4;
    char *d = (char *)malloc(n + 1);
    if (d) {
        memcpy(d, s, n);
        d[n] = 0;
    }
    return d;
}

KB_API kb_client *kb_open(const kb_options *o)
{
    if (!o || !ident_ok(o->player, 32, "-"))
        return NULL;
    kb_client *c = (kb_client *)calloc(1, sizeof *c);
    if (!c)
        return NULL;
    mutex_init(&c->lock);
    mutex_init(&c->say_lock);
#ifndef _WIN32
    /* calloc 的 0 是有效的檔案描述子：先標成沒有 */
    c->wake.rd = c->wake.wr = c->stop_ev.rd = c->stop_ev.wr = c->thread.done.rd = c->thread.done.wr = -1;
#endif
    memcpy(c->player, o->player, strlen(o->player) + 1);
    c->player_version = version_copy(o->player_version);
    c->adapter_version = version_copy(o->adapter_version);
    c->console = o->console;
    c->console_ctx = o->console_ctx;
    c->retry_ms = o->retry_ms ? o->retry_ms : 1000;
    c->reject_retry_ms = o->reject_retry_ms ? o->reject_retry_ms : 60000;
    c->write_ms = o->write_ms ? o->write_ms : 1000;
    c->ping_ms = o->ping_ms ? o->ping_ms : 2000;
    c->pipe_name = o->pipe_name ? name_of(o->pipe_name) : default_name();
    if (!c->pipe_name || !event_new(&c->wake, 0) || !event_new(&c->stop_ev, 1) || !thread_start(c)) {
        client_free(c);
        return NULL;
    }
    return c;
}

KB_API int kb_close(kb_client *c)
{
    if (!c)
        return 1;
    num_set(&c->stop, 1);
    /* 正在回報的那一則做完才往下；之後的看到 stop 就不回報了。背景執行緒 300 ms 內停不下來時，播放器照樣會卸載 */
    mutex_lock(&c->say_lock);
    mutex_unlock(&c->say_lock);
    event_set(&c->stop_ev);
    event_set(&c->wake);
    /* 背景執行緒沒在時間內結束：不釋放它還在用的記憶體 */
    if (!thread_join(c))
        return 0;
    client_free(c);
    return 1;
}

/* 訊息進佇列。播放的事件（曲目、狀態、跳轉）：在它之前取樣、還沒送出的位置已經過時，丟掉（記錄不算） */
static void enqueue(kb_client *c, char *line, int playback)
{
    if (!line)
        return;
    mutex_lock(&c->lock);
    if (playback) {
        free(c->pending_pos);
        c->pending_pos = NULL;
    }
    if (c->qn < KB_QUEUE_MAX) {
        c->queue[c->qn++] = line;
        line = NULL;
    }
    mutex_unlock(&c->lock);
    if (line) {
        num_inc(&c->dropped);
        free(line);
    }
    event_set(&c->wake);
}

/* 記住重送用的一則（取代舊的） */
static void remember(kb_client *c, char **slot, char *line)
{
    mutex_lock(&c->lock);
    free(*slot);
    *slot = line;
    mutex_unlock(&c->lock);
}

KB_API void kb_now_playing(kb_client *c, const kb_track *t)
{
    if (!c || !t)
        return;
    char *line = build_np_fit(t, 0);
    if (!line)
        return;
    remember(c, &c->replay_np, build_np_fit(t, 1));
    remember(c, &c->last_pos, NULL);
    enqueue(c, line, 1);
}

KB_API void kb_state(kb_client *c, const char *state)
{
    if (!c || !state || (strcmp(state, "play") && strcmp(state, "pause") && strcmp(state, "stop")))
        return;
    double now = kb_mono_ms();
    char *line = build_state(state, now, 0);
    if (!line)
        return;
    remember(c, &c->replay_state, build_state(state, now, 1));
    enqueue(c, line, 1);
}

KB_API void kb_seek(kb_client *c, long long pos_ms)
{
    if (!c)
        return;
    remember(c, &c->last_pos, NULL);
    enqueue(c, build_pos("seek", pos_ms, kb_mono_ms()), 1);
}

KB_API void kb_position(kb_client *c, long long pos_ms) { kb_position_at(c, pos_ms, kb_mono_ms()); }

static void put_position(kb_client *c, char *line)
{
    char *copy = dup_str(line);
    if (!line) {
        free(copy);
        return;
    }
    mutex_lock(&c->lock);
    free(c->pending_pos);
    c->pending_pos = line;
    free(c->last_pos);
    c->last_pos = copy;
    mutex_unlock(&c->lock);
    event_set(&c->wake);
}

KB_API void kb_position_rate(kb_client *c, long long pos_ms, double mono_ms, double rate)
{
    if (!c)
        return;
    put_position(c, build_pos_rate(pos_ms, mono_ms, rate));
}

KB_API void kb_position_at(kb_client *c, long long pos_ms, double mono_ms)
{
    if (!c)
        return;
    put_position(c, build_pos("position", pos_ms, mono_ms));
}

KB_API void kb_log(kb_client *c, const char *level, const char *code, const char *message)
{
    if (!c || !level || (strcmp(level, "error") && strcmp(level, "warn") && strcmp(level, "info")) ||
        !ident_ok(code, 64, "._") || !message)
        return;
    buf b = {0};
    head(&b, "log");
    b_cstr(&b, ",\"level\":\"");
    b_cstr(&b, level);
    b_cstr(&b, "\",\"code\":\"");
    b_cstr(&b, code);
    b_cstr(&b, "\",\"message\":");
    b_jtext(&b, message, KB_MAX_TEXT);
    enqueue(c, finish(&b, 0), 0);
}

KB_API int kb_status(kb_client *c) { return c ? (int)num_get(&c->status) : KB_DISCONNECTED; }

KB_API void kb_get_stats(kb_client *c, kb_stats *out)
{
    if (!c || !out)
        return;
    out->connects = (unsigned)num_get(&c->connects);
    out->lines_sent = (unsigned)num_get(&c->lines_sent);
    out->dropped = (unsigned)num_get(&c->dropped);
    out->write_timeouts = (unsigned)num_get(&c->write_timeouts);
}
