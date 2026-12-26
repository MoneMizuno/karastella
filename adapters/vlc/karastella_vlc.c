/* Karastella 的 VLC 外掛（原生的介面模組；plugin-ipc §5）。只支援 VLC 3.0.x。
 *
 * 開法：vlc --extraintf=karastella，或在「偏好設定 ▸ 介面 ▸ 控制介面」勾選 Karastella（非官方建置是 Lyric Studio）。
 * 把「曲目＋毫秒位置＋播放狀態」經 player-bridge（adapters/bridge/）送給桌面歌詞。不讀寫任何檔、不寫記錄檔、
 * 不連結核心（plugin-ipc §7）。
 *
 * - 模組自己的執行緒輪詢播放清單目前的輸入（照 SP8）：播放中每 15 ms、沒在播放時每 250 ms；狀態變了送 state
 *   （換曲時短暫的停止延後 150 ms；OPENING_S 當作還沒開始、不報停止）；曲目變了送 now_playing；位置以值改變的
 *   那一刻標時間；位置和預期差超過半秒當成跳轉；網路串流換曲名時重送 now_playing。
 * - 標題用 input_item_GetTitle（沒有標題時不送檔名：歌詞探索自己從路徑取主檔名）。
 * - Windows：VLC 配置的字串用 **VLC 自己的 free** 釋放——從 libvlccore.dll 的匯入表找它用的那一個（不猜是哪一個 C 執行
 *   階段；找不到就不載入）。Linux 整個行程共用一份 C 程式庫，直接 free。
 * - 錯誤（被拒、驗證失敗）經 msg_Warn 印到 VLC 的訊息視窗，並經 log 交給桌面歌詞。
 */
#define MODULE_STRING "karastella"
#define VLC_MODULE_COPYRIGHT "Copyright (C) Karastella Project"
#define VLC_MODULE_LICENSE "Licensed under the terms of the MIT License or the Apache License, version 2.0."

#ifndef KARASTELLA_ADAPTER_VERSION
#define KARASTELLA_ADAPTER_VERSION "0.1.0"
#endif

#ifndef _WIN32
#ifndef _GNU_SOURCE
#define _GNU_SOURCE /* RTLD_DEFAULT、strdup */
#endif
#include <dlfcn.h>
#endif
#include <math.h>
#include <stdlib.h>
#include <string.h>

#include <vlc_common.h>
#include <vlc_input.h>
#include <vlc_interface.h>
#include <vlc_playlist.h>
#include <vlc_plugin.h>
#include <vlc_url.h>

#include "../bridge/karastella_bridge.h"

#define POLL_PLAYING_US 15000
#define POLL_IDLE_US 250000
#define STOP_DELAY_MS 150
#define SEEK_JUMP_MS 500
#define POSITION_EVERY_MS 200

static int Open(vlc_object_t *);
static void Close(vlc_object_t *);

vlc_module_begin()
    set_shortname(KB_BRAND)
    set_description(KB_BRAND " bridge " KARASTELLA_ADAPTER_VERSION " (player-bridge v1)")
    set_category(CAT_INTERFACE)
    set_subcategory(SUBCAT_INTERFACE_CONTROL)
    set_capability("interface", 0)
    set_callbacks(Open, Close)
vlc_module_end()

/* Debian、Ubuntu 24.04 起的 VLC 只認改過名的進入點（結尾多 t64：time_t 換成 64 位元時改的）。64 位元的系統上內容相同，
 * 用原版標頭編的時候兩個名稱都匯出，同一份外掛在各個發行版都載入得到。用那些發行版自己的標頭編時本來就是新名稱。 */
#if defined(__linux__) && defined(__LP64__)
#define KST_JOIN2(a, b) a##b
#define KST_JOIN(a, b) KST_JOIN2(a, b)
#define kst_plain_3_0_0f 1
#if KST_JOIN(kst_plain_, MODULE_SYMBOL)
#define KST_ALIAS(name) __attribute__((alias(name), visibility("default")))
int vlc_entry__3_0_0ft64(vlc_set_cb, void *) KST_ALIAS("vlc_entry__3_0_0f");
const char *vlc_entry_copyright__3_0_0ft64(void) KST_ALIAS("vlc_entry_copyright__3_0_0f");
const char *vlc_entry_license__3_0_0ft64(void) KST_ALIAS("vlc_entry_license__3_0_0f");
#endif
#endif

struct intf_sys_t {
    vlc_thread_t thread;
    kb_client *kb;
};

#ifdef _WIN32

static void (*vlc_crt_free)(void *);

/* libvlccore.dll 的匯入表裡、它自己用的 free（VLC 配置的記憶體要還給同一個堆積）。 */
static void *imported_free(void)
{
    HMODULE m = GetModuleHandleW(L"libvlccore.dll");
    if (!m)
        return NULL;
    BYTE *base = (BYTE *)m;
    IMAGE_DOS_HEADER *dos = (IMAGE_DOS_HEADER *)base;
    if (dos->e_magic != IMAGE_DOS_SIGNATURE)
        return NULL;
    IMAGE_NT_HEADERS *nt = (IMAGE_NT_HEADERS *)(base + dos->e_lfanew);
    if (nt->Signature != IMAGE_NT_SIGNATURE)
        return NULL;
    IMAGE_DATA_DIRECTORY dir = nt->OptionalHeader.DataDirectory[IMAGE_DIRECTORY_ENTRY_IMPORT];
    if (!dir.VirtualAddress)
        return NULL;
    for (IMAGE_IMPORT_DESCRIPTOR *d = (IMAGE_IMPORT_DESCRIPTOR *)(base + dir.VirtualAddress); d->Name; d++) {
        const char *dll = (const char *)(base + d->Name);
        /* msvcrt.dll，或 UCRT 的 api-ms-win-crt-heap-*.dll／ucrtbase.dll */
        if (_stricmp(dll, "msvcrt.dll") != 0 && _strnicmp(dll, "api-ms-win-crt-heap", 19) != 0 &&
            _stricmp(dll, "ucrtbase.dll") != 0)
            continue;
        IMAGE_THUNK_DATA *names = (IMAGE_THUNK_DATA *)(base + (d->OriginalFirstThunk ? d->OriginalFirstThunk : d->FirstThunk));
        IMAGE_THUNK_DATA *iat = (IMAGE_THUNK_DATA *)(base + d->FirstThunk);
        for (; names->u1.AddressOfData; names++, iat++) {
            if (IMAGE_SNAP_BY_ORDINAL(names->u1.Ordinal))
                continue;
            IMAGE_IMPORT_BY_NAME *ibn = (IMAGE_IMPORT_BY_NAME *)(base + names->u1.AddressOfData);
            if (strcmp((const char *)ibn->Name, "free") == 0)
                return (void *)(uintptr_t)iat->u1.Function;
        }
    }
    return NULL;
}

/* VLC 的版本字串：libvlc.dll 的 libvlc_get_version（libvlccore 沒有匯出版本函式）。 */
static const char *vlc_version(void)
{
    HMODULE m = GetModuleHandleW(L"libvlc.dll");
    const char *(*get)(void) = m ? (const char *(*)(void))(void *)GetProcAddress(m, "libvlc_get_version") : NULL;
    return get ? get() : NULL;
}

static void vfree(void *p)
{
    if (p && vlc_crt_free)
        vlc_crt_free(p);
}

static int ready(void)
{
    vlc_crt_free = (void (*)(void *))imported_free();
    return vlc_crt_free != NULL;
}

#else

/* VLC 的版本字串：載入這個模組的程式已經連結了 libvlc（libvlccore 沒有匯出版本函式）。 */
static const char *vlc_version(void)
{
    const char *(*get)(void) = NULL;
    void *found = dlsym(RTLD_DEFAULT, "libvlc_get_version");
    memcpy(&get, &found, sizeof get);
    return get ? get() : NULL;
}

static void vfree(void *p) { free(p); }

static int ready(void) { return 1; }

#endif

static void console(void *ctx, const char *message)
{
    intf_thread_t *intf = ctx;
    msg_Warn(intf, "%s", message);
}

static int is_stream(const char *uri)
{
    return uri && strncmp(uri, "file://", 7) != 0;
}

static void announce(kb_client *kb, input_item_t *item, char **last_title)
{
    char *uri = input_item_GetURI(item);
    char *path = uri && !is_stream(uri) ? vlc_uri2path(uri) : NULL;
    char *title = input_item_GetTitle(item);
    char *artist = input_item_GetArtist(item);
    char *album = input_item_GetAlbum(item);
    char *now_playing = input_item_GetNowPlaying(item); /* 網路電台的目前曲名 */
    mtime_t dur = input_item_GetDuration(item);
    kb_track t;
    memset(&t, 0, sizeof t);
    t.path = path ? path : uri;
    t.subsong = -1;
    t.title = now_playing && now_playing[0] ? now_playing : (title && title[0] ? title : NULL);
    t.artist = artist && artist[0] ? artist : NULL;
    t.album = album && album[0] ? album : NULL;
    t.duration_ms = dur > 0 ? (long long)(dur / 1000) : -1;
    kb_now_playing(kb, &t);
    free(*last_title);
    *last_title = t.title ? strdup(t.title) : NULL;
    vfree(uri);
    vfree(path);
    vfree(title);
    vfree(artist);
    vfree(album);
    vfree(now_playing);
}

static void *Run(void *data)
{
    intf_thread_t *intf = data;
    intf_sys_t *sys = intf->p_sys;
    playlist_t *pl = pl_Get(intf);
    char *last_uri = NULL, *last_title = NULL;
    int last_state = -1; /* 0 停止、1 播放、2 暫停 */
    double next_pos = 0, stop_at = 0;
    double raw = -1, sample_pos = -1, sample_mono = 0, expect_pos = -1, expect_mono = 0;
    double rate = 1.0, last_rate = 1.0; /* 播放速度（VLC 的 input「rate」） */
    for (;;) {
        int canc = vlc_savecancel();
        double now = kb_mono_ms();
        input_thread_t *in = playlist_CurrentInput(pl);
        int st = 0, opening = 0;
        double pos = -1;
        if (in) {
            int s = var_GetInteger(in, "state");
            opening = s == OPENING_S || s == INIT_S;
            st = s == PLAYING_S ? 1 : s == PAUSE_S ? 2 : 0;
            if (st != 0) {
                input_item_t *item = input_GetItem(in);
                char *uri = item ? input_item_GetURI(item) : NULL;
                if (uri && (!last_uri || strcmp(uri, last_uri) != 0)) {
                    free(last_uri);
                    last_uri = strdup(uri);
                    announce(sys->kb, item, &last_title);
                    last_state = -1;
                    raw = sample_pos = expect_pos = -1;
                } else if (uri && is_stream(uri) && item) {
                    char *np = input_item_GetNowPlaying(item);
                    if (np && np[0] && (!last_title || strcmp(np, last_title) != 0))
                        announce(sys->kb, item, &last_title);
                    vfree(np);
                }
                vfree(uri);
                pos = (double)var_GetInteger(in, "time") / 1000.0;
                float r = var_GetFloat(in, "rate");
                if (r >= 0.1f && r <= 10.0f)
                    rate = r;
            }
            vlc_object_release(in);
        }
        if (opening) {
            /* 還在開（網路串流可能很久）：不報停止，等它真的開始 */
            stop_at = 0;
        } else if (st == 0 && last_state != 0) {
            if (stop_at == 0)
                stop_at = now + STOP_DELAY_MS;
            if (now >= stop_at) {
                stop_at = 0;
                last_state = 0;
                free(last_uri);
                last_uri = NULL;
                kb_state(sys->kb, "stop");
            }
        } else if (st != last_state && st != 0) {
            stop_at = 0;
            last_state = st;
            kb_state(sys->kb, st == 1 ? "play" : "pause");
            raw = sample_pos = expect_pos = -1;
        } else {
            stop_at = 0;
        }
        if (st == 1 && pos >= 0 && pos != raw) {
            if (expect_pos >= 0 && fabs(pos - (expect_pos + (now - expect_mono) * rate)) > SEEK_JUMP_MS)
                kb_seek(sys->kb, (long long)pos);
            raw = sample_pos = expect_pos = pos;
            sample_mono = expect_mono = now;
        }
        /* 速率改變時立刻送一則，之後每則照常帶著 */
        if (fabs(rate - last_rate) > 0.001)
            next_pos = now;
        last_rate = rate;
        if (now >= next_pos) {
            if (st == 1 && sample_pos >= 0)
                kb_position_rate(sys->kb, (long long)sample_pos, sample_mono, rate);
            next_pos = now + POSITION_EVERY_MS;
        }
        vlc_restorecancel(canc);
        mtime_t wait = st == 1 || stop_at != 0 || opening ? POLL_PLAYING_US : POLL_IDLE_US;
        /* 播放中刻意每 15 ms 查一次（要知道位置值改變的那一刻；plugin-ipc §3）：括號跳過 VLC 對短等待的編譯期檢查 */
        (msleep)(wait);
    }
    return NULL;
}

static int Open(vlc_object_t *obj)
{
    intf_thread_t *intf = (intf_thread_t *)obj;
    if (!ready()) {
        msg_Err(intf, KB_BRAND ": could not find the C runtime used by VLC; not loading");
        return VLC_EGENERIC;
    }
    intf_sys_t *sys = calloc(1, sizeof *sys);
    if (!sys)
        return VLC_ENOMEM;
    kb_options o;
    memset(&o, 0, sizeof o);
    o.player = "vlc";
    o.player_version = vlc_version();
    o.adapter_version = KARASTELLA_ADAPTER_VERSION;
    o.console = console;
    o.console_ctx = intf;
    sys->kb = kb_open(&o);
    if (!sys->kb) {
        free(sys);
        msg_Err(intf, KB_BRAND ": could not start the connection to " KB_LYRICS);
        return VLC_EGENERIC;
    }
    intf->p_sys = sys;
    if (vlc_clone(&sys->thread, Run, intf, VLC_THREAD_PRIORITY_LOW)) {
        kb_close(sys->kb);
        free(sys);
        return VLC_EGENERIC;
    }
    return VLC_SUCCESS;
}

static void Close(vlc_object_t *obj)
{
    intf_thread_t *intf = (intf_thread_t *)obj;
    intf_sys_t *sys = intf->p_sys;
    vlc_cancel(sys->thread);
    vlc_join(sys->thread, NULL);
    kb_close(sys->kb);
    free(sys);
}
