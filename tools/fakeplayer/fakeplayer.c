/* 假播放器（用來逐一觸發 lyrics-ui §5 的各種情況）。
 *
 * 不開真的播放器，用和正式外掛同一個共用用戶端（adapters/bridge/）送 player-bridge 的訊息給桌面歌詞。
 * 指令從標準輸入一行一個讀（測試程式用管道送；手動時直接打字）：
 *
 *   np <曲長毫秒> <路徑>          換曲（標題＝檔名；沒有曲長寫 -1）
 *   meta <欄位>=<值>              下一次 np 的曲目資訊：title、artist、album、subsong（例：meta title=…）
 *   play | pause | stop          播放狀態（play 之後每 100 ms 自動送位置，從目前的位置往前走）
 *   seek <毫秒>                   跳轉
 *   log <level> <code> <訊息>     送一則記錄
 *   wait <毫秒>                   停一下（劇本用）
 *   status                       印出用戶端的狀態（數字，見 karastella_bridge.h 的 kb_status）
 *   quit                         送 bye、結束
 *
 * 選項：--player <名稱>（預設 fake）、--player-version <版本>、--pipe <管道名稱>（測試用）。
 * 啟動後在標準輸出印一行 ready；每個指令做完印 ok（或 error ...），方便測試程式同步。
 */
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#else
#ifndef _GNU_SOURCE
#define _GNU_SOURCE /* nanosleep */
#endif
#include <pthread.h>
#include <time.h>
#endif
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#include "../../adapters/bridge/karastella_bridge.h"

/* 平台的小零件：鎖、停一下、執行緒 */
#ifdef _WIN32
typedef CRITICAL_SECTION fp_lock;
typedef HANDLE fp_thread;
#define lock_new(l) InitializeCriticalSection(l)
#define lock_free(l) DeleteCriticalSection(l)
#define lock_on(l) EnterCriticalSection(l)
#define lock_off(l) LeaveCriticalSection(l)
#define THREAD_FN DWORD WINAPI
#define THREAD_END 0
static void pause_ms(long ms) { Sleep((DWORD)ms); }
static int thread_new(fp_thread *t, LPTHREAD_START_ROUTINE f)
{
    *t = CreateThread(NULL, 0, f, NULL, 0, NULL);
    return *t != NULL;
}
static void thread_wait(fp_thread t)
{
    WaitForSingleObject(t, 1000);
    CloseHandle(t);
}
#else
typedef pthread_mutex_t fp_lock;
typedef pthread_t fp_thread;
#define lock_new(l) pthread_mutex_init((l), NULL)
#define lock_free(l) pthread_mutex_destroy(l)
#define lock_on(l) pthread_mutex_lock(l)
#define lock_off(l) pthread_mutex_unlock(l)
#define THREAD_FN void *
#define THREAD_END NULL
static void pause_ms(long ms)
{
    struct timespec t = {ms / 1000, (ms % 1000) * 1000000L};
    nanosleep(&t, NULL);
}
static int thread_new(fp_thread *t, void *(*f)(void *)) { return pthread_create(t, NULL, f, NULL) == 0; }
static void thread_wait(fp_thread t) { pthread_join(t, NULL); }
#endif

static kb_client *g_c;
static fp_lock g_lock;
static volatile int g_quit; /* 鎖住的時候才改、才讀 */
static int g_playing;
static double g_pos_ms, g_since; /* 位置與它的時刻（播放中從這裡往前推） */
static char g_title[1024], g_artist[1024], g_album[1024];
static long long g_subsong = -1;

static double position_now(void)
{
    double p = g_pos_ms;
    if (g_playing)
        p += kb_mono_ms() - g_since;
    return p;
}

static int quitting(void)
{
    lock_on(&g_lock);
    int q = g_quit;
    lock_off(&g_lock);
    return q;
}

static THREAD_FN ticker(void *arg)
{
    (void)arg;
    while (!quitting()) {
        pause_ms(100);
        lock_on(&g_lock);
        if (g_playing)
            kb_position(g_c, (long long)position_now());
        lock_off(&g_lock);
    }
    return THREAD_END;
}

static void reply(const char *s)
{
    fputs(s, stdout);
    fputc('\n', stdout);
    fflush(stdout);
}

static const char *base_name(const char *path)
{
    const char *b = path;
    for (const char *p = path; *p; p++)
        if (*p == '\\' || *p == '/')
            b = p + 1;
    return b;
}

static void set_meta(const char *kv)
{
    const char *eq = strchr(kv, '=');
    if (!eq) {
        reply("error meta");
        return;
    }
    size_t k = (size_t)(eq - kv);
    const char *v = eq + 1;
    if (k == 5 && strncmp(kv, "title", 5) == 0)
        snprintf(g_title, sizeof g_title, "%s", v);
    else if (k == 6 && strncmp(kv, "artist", 6) == 0)
        snprintf(g_artist, sizeof g_artist, "%s", v);
    else if (k == 5 && strncmp(kv, "album", 5) == 0)
        snprintf(g_album, sizeof g_album, "%s", v);
    else if (k == 7 && strncmp(kv, "subsong", 7) == 0)
        g_subsong = atoll(v);
    else {
        reply("error meta");
        return;
    }
    reply("ok");
}

static void command(char *line)
{
    size_t n = strlen(line);
    while (n && (line[n - 1] == '\n' || line[n - 1] == '\r'))
        line[--n] = 0;
    char *arg = strchr(line, ' ');
    if (arg)
        *arg++ = 0;
    lock_on(&g_lock);
    if (strcmp(line, "np") == 0 && arg) {
        char *path = strchr(arg, ' ');
        if (!path) {
            reply("error np");
        } else {
            *path++ = 0;
            kb_track t = {0};
            t.path = path;
            t.subsong = g_subsong;
            t.title = g_title[0] ? g_title : base_name(path);
            t.artist = g_artist[0] ? g_artist : NULL;
            t.album = g_album[0] ? g_album : NULL;
            t.duration_ms = atoll(arg);
            kb_now_playing(g_c, &t);
            g_title[0] = g_artist[0] = g_album[0] = 0;
            g_subsong = -1;
            g_pos_ms = 0;
            g_since = kb_mono_ms();
            reply("ok");
        }
    } else if (strcmp(line, "meta") == 0 && arg) {
        set_meta(arg);
    } else if (strcmp(line, "play") == 0 || strcmp(line, "pause") == 0 || strcmp(line, "stop") == 0) {
        g_pos_ms = position_now();
        g_since = kb_mono_ms();
        if (strcmp(line, "stop") == 0)
            g_pos_ms = 0;
        g_playing = strcmp(line, "play") == 0;
        kb_state(g_c, line);
        reply("ok");
    } else if (strcmp(line, "seek") == 0 && arg) {
        g_pos_ms = (double)atoll(arg);
        g_since = kb_mono_ms();
        kb_seek(g_c, atoll(arg));
        reply("ok");
    } else if (strcmp(line, "log") == 0 && arg) {
        char *code = strchr(arg, ' ');
        char *msg = code ? strchr(code + 1, ' ') : NULL;
        if (!code || !msg) {
            reply("error log");
        } else {
            *code++ = 0;
            *msg++ = 0;
            kb_log(g_c, arg, code, msg);
            reply("ok");
        }
    } else if (strcmp(line, "wait") == 0 && arg) {
        lock_off(&g_lock);
        pause_ms(atol(arg));
        reply("ok");
        return;
    } else if (strcmp(line, "status") == 0) {
        char s[16];
        snprintf(s, sizeof s, "%d", kb_status(g_c));
        reply(s);
    } else if (strcmp(line, "quit") == 0) {
        g_quit = 1;
        reply("ok");
    } else if (line[0]) {
        reply("error unknown");
    }
    lock_off(&g_lock);
}

int main(int argc, char **argv)
{
    kb_options o = {0};
    o.player = "fake";
    o.adapter_version = "0.1.0";
    for (int i = 1; i + 1 < argc; i += 2) {
        if (strcmp(argv[i], "--player") == 0)
            o.player = argv[i + 1];
        else if (strcmp(argv[i], "--player-version") == 0)
            o.player_version = argv[i + 1];
        else if (strcmp(argv[i], "--pipe") == 0)
            o.pipe_name = argv[i + 1];
        else {
            fprintf(stderr, "不認得的選項：%s\n", argv[i]);
            return 2;
        }
    }
    lock_new(&g_lock);
    g_c = kb_open(&o);
    if (!g_c) {
        fprintf(stderr, "kb_open 失敗（player 要是小寫英數字與 -）\n");
        return 1;
    }
    fp_thread t;
    int ticking = thread_new(&t, ticker);
    reply("ready");
    char line[8192];
    while (!quitting() && fgets(line, sizeof line, stdin))
        command(line);
    lock_on(&g_lock);
    g_quit = 1;
    lock_off(&g_lock);
    if (ticking)
        thread_wait(t);
    int clean = kb_close(g_c);
    lock_free(&g_lock);
    return clean ? 0 : 3;
}
