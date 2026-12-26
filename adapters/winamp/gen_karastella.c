/* Karastella 的 Winamp 外掛（gen_ 一般用途外掛；plugin-ipc §5）。
 *
 * 把「曲目＋毫秒位置＋播放狀態」經 player-bridge（adapters/bridge/）送給桌面歌詞。不讀寫任何檔、不寫記錄檔、
 * 不連結核心（plugin-ipc §7）。
 *
 * - Winamp 沒有給一般用途外掛的播放事件：用主執行緒上的計時器向 Winamp 的主視窗查（照 SP8，不子類化主視窗）。
 *   播放中每 15 ms 查一次、以位置值改變的那一刻當時刻；沒在播放時每 250 ms（不一直叫醒 Winamp 的介面執行緒）。
 * - 狀態變了送 state（換曲時短暫的「停止」延後 150 ms 才報）；檔案變了送 now_playing；位置和照時間推的值差超過
 *   半秒就當成跳轉（Winamp 沒有跳轉事件）。
 * - 標籤用 IPC_GET_EXTENDED_FILE_INFOW；網路串流不讀（在主執行緒上讀串流可能卡住），標題改用目前的顯示標題。
 * - 每個回呼都包結構化例外防護：Winamp 給的指標壞了也不讓 Winamp 當掉。
 * - 版本顯示在外掛清單的說明字串；player_version 用 IPC_GETVERSION。
 */
#define WIN32_LEAN_AND_MEAN
#include <windows.h>
#include <math.h>
#include <stdio.h>
#include <string.h>
#include <wchar.h>

#include <Winamp/GEN.H>
#include <Winamp/wa_ipc.h>

#include "../bridge/karastella_bridge.h"

#ifndef KARASTELLA_ADAPTER_VERSION
#define KARASTELLA_ADAPTER_VERSION "0.1.0"
#endif

#define POLL_PLAYING_MS 15
#define POLL_IDLE_MS 250
#define STOP_DELAY_MS 150
#define SEEK_JUMP_MS 500
#define POSITION_EVERY_MS 200

static int init(void);
static void config(void);
static void quit(void);

static char g_desc[] = KB_BRAND " bridge " KARASTELLA_ADAPTER_VERSION " (player-bridge v1)";
static winampGeneralPurposePlugin g_plugin = {GPPHDR_VER, g_desc, init, config, quit, 0, 0};
static kb_client *g_kb;
static UINT_PTR g_timer;
static UINT g_interval;
static double g_next_pos;
static int g_state = -1;
static wchar_t g_file[MAX_PATH * 4];
static long g_raw = -1;
static double g_sample_pos = -1, g_sample_mono, g_expect_pos = -1, g_expect_mono;
static double g_stop_at;
static wchar_t g_stream_title[1024];

static LRESULT ipc(WPARAM w, LPARAM l)
{
    return SendMessageW(g_plugin.hwndParent, WM_WA_IPC, w, l);
}

static void utf8(const wchar_t *w, char *out, int cap)
{
    out[0] = 0;
    if (w && !WideCharToMultiByte(CP_UTF8, 0, w, -1, out, cap, NULL, NULL))
        out[0] = 0;
}

static int is_stream(const wchar_t *file)
{
    return wcsstr(file, L"://") != NULL;
}

static void meta(const wchar_t *file, const wchar_t *key, char *out, int cap)
{
    wchar_t buf[1024] = {0};
    extendedFileInfoStructW q = {file, key, buf, 1024};
    out[0] = 0;
    if (ipc((WPARAM)&q, IPC_GET_EXTENDED_FILE_INFOW))
        utf8(buf, out, cap);
}

static void announce(const wchar_t *file)
{
    static char path[MAX_PATH * 12], title[4096], artist[4096], album[4096];
    kb_track t;
    memset(&t, 0, sizeof t);
    utf8(file, path, sizeof path);
    title[0] = artist[0] = album[0] = 0;
    if (is_stream(file)) {
        const wchar_t *cur = (const wchar_t *)ipc(0, IPC_GET_PLAYING_TITLE);
        utf8(cur, title, sizeof title);
        if (cur)
            wcsncpy(g_stream_title, cur, 1023);
    } else {
        meta(file, L"title", title, sizeof title);
        meta(file, L"artist", artist, sizeof artist);
        meta(file, L"album", album, sizeof album);
    }
    t.path = path;
    t.subsong = -1;
    t.title = title[0] ? title : NULL;
    t.artist = artist[0] ? artist : NULL;
    t.album = album[0] ? album : NULL;
    {
        LRESULT len = ipc(2, IPC_GETOUTPUTTIME); /* mode 2＝長度（毫秒）；不知道時 -1 */
        t.duration_ms = len > 0 ? (long long)len : -1;
    }
    kb_now_playing(g_kb, &t);
}

static void CALLBACK tick(HWND h, UINT m, UINT_PTR id, DWORD t);

static void set_interval(UINT ms)
{
    if (g_interval == ms)
        return;
    g_interval = ms;
    /* hWnd 是 NULL 時，給既有的 id 就是換掉那一個計時器 */
    g_timer = SetTimer(NULL, g_timer, ms, tick);
}

static void poll(void)
{
    double now = kb_mono_ms();
    int st = (int)ipc(0, IPC_ISPLAYING); /* 1 播放、3 暫停、0 停止 */
    if (st != 0) {
        const wchar_t *f = (const wchar_t *)ipc(0, IPC_GET_PLAYING_FILENAME);
        if (f && f[0] && wcsncmp(f, g_file, MAX_PATH * 4 - 1) != 0) {
            wcsncpy(g_file, f, MAX_PATH * 4 - 1);
            g_file[MAX_PATH * 4 - 1] = 0;
            announce(g_file);
            g_state = -1;
            g_raw = -1;
            g_sample_pos = g_expect_pos = -1;
        } else if (f && is_stream(f)) {
            /* 網路電台換曲名：顯示標題變了就重送 now_playing */
            const wchar_t *cur = (const wchar_t *)ipc(0, IPC_GET_PLAYING_TITLE);
            if (cur && wcsncmp(cur, g_stream_title, 1023) != 0)
                announce(g_file);
        }
    }
    if (st == 0 && g_state != 0) {
        if (g_stop_at == 0)
            g_stop_at = now + STOP_DELAY_MS;
        if (now >= g_stop_at) {
            g_stop_at = 0;
            g_state = 0;
            g_file[0] = 0;
            kb_state(g_kb, "stop");
        }
    } else if (st != g_state && st != 0) {
        g_stop_at = 0;
        g_state = st;
        kb_state(g_kb, st == 1 ? "play" : "pause");
        g_raw = -1;
        g_sample_pos = g_expect_pos = -1;
    } else {
        g_stop_at = 0;
    }
    if (st == 1) {
        long pos = (long)ipc(0, IPC_GETOUTPUTTIME);
        if (pos >= 0 && pos != g_raw) {
            if (g_expect_pos >= 0 && fabs(pos - (g_expect_pos + (now - g_expect_mono))) > SEEK_JUMP_MS)
                kb_seek(g_kb, pos);
            g_raw = pos;
            g_sample_pos = pos;
            g_sample_mono = now;
            g_expect_pos = pos;
            g_expect_mono = now;
        }
    }
    if (now >= g_next_pos) {
        if (st == 1 && g_sample_pos >= 0)
            kb_position_at(g_kb, (long long)g_sample_pos, g_sample_mono);
        g_next_pos = now + POSITION_EVERY_MS;
    }
    set_interval(st == 1 || g_stop_at != 0 ? POLL_PLAYING_MS : POLL_IDLE_MS);
}

static void CALLBACK tick(HWND h, UINT m, UINT_PTR id, DWORD t)
{
    static int reported;
    (void)h, (void)m, (void)id, (void)t;
    __try {
        poll();
    } __except (EXCEPTION_EXECUTE_HANDLER) {
        /* 不讓 Winamp 當掉；同一種錯只報一次 */
        if (!reported && g_kb) {
            reported = 1;
            kb_log(g_kb, "error", "adapter.exception", "an exception in the Winamp poll timer was caught");
        }
    }
}

static int init(void)
{
    static char player_version[32];
    kb_options o;
    LRESULT v = ipc(0, IPC_GETVERSION); /* 例：0x5092 → 5.92 */
    memset(&o, 0, sizeof o);
    _snprintf(player_version, sizeof player_version - 1, "%x.%02x", (unsigned)((v >> 12) & 0xF),
              (unsigned)(v & 0xFF));
    o.player = "winamp";
    o.player_version = player_version;
    o.adapter_version = KARASTELLA_ADAPTER_VERSION;
    g_kb = kb_open(&o);
    g_interval = 0;
    g_timer = 0;
    g_timer = SetTimer(NULL, 0, POLL_IDLE_MS, tick);
    g_interval = POLL_IDLE_MS;
    return GEN_INIT_SUCCESS;
}

static void config(void)
{
    static const wchar_t *names[] = {L"not connected (is " KB_LYRICS_W L" running?)", L"connected", L"connected",
                                     L"version mismatch: update this plug-in or " KB_LYRICS_W,
                                     KB_LYRICS_W L" has too many connections", L"user mismatch",
                                     L"rejected by " KB_LYRICS_W,
                                     KB_LYRICS_W L" could not be verified (for example, one side runs as administrator)"};
    wchar_t msg[640];
    int s = g_kb ? kb_status(g_kb) : 0;
    if (s < 0 || s > 7)
        s = 0;
    _snwprintf(msg, 639,
               KB_BRAND_W L" bridge %hs (player-bridge v1)\n\nStatus: %ls\n\n"
               L"Reports the playing track, position and playback state to " KB_LYRICS_W L" (desktop lyrics) "
               L"over a local named pipe. Reads and writes no files and has no settings.",
               KARASTELLA_ADAPTER_VERSION, names[s]);
    msg[639] = 0;
    MessageBoxW(g_plugin.hwndParent, msg, KB_BRAND_W, MB_OK | MB_ICONINFORMATION);
}

static void quit(void)
{
    if (g_timer)
        KillTimer(NULL, g_timer);
    g_timer = 0;
    if (g_kb)
        kb_close(g_kb);
    g_kb = NULL;
}

__declspec(dllexport) winampGeneralPurposePlugin *winampGetGeneralPurposePlugin(void)
{
    return &g_plugin;
}
