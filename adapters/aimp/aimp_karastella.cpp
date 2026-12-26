// Karastella 的 AIMP 外掛（plugin-ipc §5）。x64。
//
// 把「曲目＋毫秒位置＋播放狀態」經 player-bridge（adapters/bridge/）送給桌面歌詞。不讀寫任何檔、不寫記錄檔、
// 不連結核心（plugin-ipc §7）。
//
// - 事件：AIMP_MSG_EVENT_STREAM_START（換曲）、STREAM_START_SUBTRACK（網路電台換曲名）、PLAYING_FILE_INFO（曲目資訊
//   變了）、PLAYER_STATE（狀態）、PROPERTY_VALUE（使用者改了位置＝跳轉；SP8 就是用它）。
// - 位置：主執行緒上的計時器讀 IAIMPServicePlayer::GetPosition，以值改變的那一刻當時刻；播放中每 15 ms、沒在播放時
//   每 250 ms。AIMP 回報的位置固定比實際聲音早約 240 ms（跳轉與從頭開始都一樣），
//   由桌面歌詞的內建預設偏移補（`aimp` +240）。
// - 每個回呼都包 try/catch（不讓 AIMP 當掉）；錯誤經 log 交給桌面歌詞（AIMP 沒有主控台）。
// - 執行中停用再啟用外掛（AIMP 允許）：Finalize → Initialize。上一次結束時用戶端沒在期限內結束（被釘住）的話，
//   這一次不開第二個用戶端（同一個 pid 連兩條線），等 AIMP 重新啟動。
#include <cmath>
#include <windows.h>

#include <apiCore.h>
#include <apiFileManager.h>
#include <apiMessages.h>
#include <apiPlayer.h>
#include <apiPlugin.h>

#include <string>

#include "../bridge/karastella_bridge.h"

#ifndef KARASTELLA_ADAPTER_VERSION
#define KARASTELLA_ADAPTER_VERSION "0.1.0"
#endif

namespace {

constexpr UINT kPollPlayingMs = 15;
constexpr UINT kPollIdleMs = 250;
constexpr double kStopDelayMs = 150;
constexpr double kPositionEveryMs = 200;

IAIMPCore *g_core = nullptr;
IAIMPServicePlayer *g_player = nullptr;
IAIMPServiceMessageDispatcher *g_disp = nullptr;
kb_client *g_kb = nullptr;
bool g_pinned = false; // 上一次的用戶端沒在期限內結束：這個行程不再開新的
UINT_PTR g_timer = 0;
UINT g_interval = 0;
double g_next_pos = 0;
double g_raw = -1, g_sample_pos = -1, g_sample_mono = 0;
double g_last_rate = 1.0; // 播放速度（速度效果×節奏效果）
int g_last_state = -1;
double g_stop_at = 0;
std::string g_player_version;
bool g_reported = false;

std::string utf8(const wchar_t *w, int n = -1)
{
    if (!w)
        return {};
    int len = WideCharToMultiByte(CP_UTF8, 0, w, n, nullptr, 0, nullptr, nullptr);
    std::string s(len > 0 ? len : 0, '\0');
    if (len > 0)
        WideCharToMultiByte(CP_UTF8, 0, w, n, s.data(), len, nullptr, nullptr);
    if (n < 0 && !s.empty())
        s.pop_back();
    return s;
}

std::string prop(IAIMPFileInfo *fi, int id)
{
    IAIMPString *s = nullptr;
    if (FAILED(fi->GetValueAsObject(id, IID_IAIMPString, (void **)&s)) || !s)
        return {};
    std::string r = utf8(s->GetData(), s->GetLength());
    s->Release();
    return r;
}

void report(const char *where)
{
    if (!g_reported && g_kb) {
        g_reported = true;
        std::string m = std::string("an exception in ") + where + " was caught";
        kb_log(g_kb, "error", "adapter.exception", m.c_str());
    }
}

// AIMP 的速度效果（0.5～1.5）× 節奏效果（0.8～1.5）＝歌曲時間走的速率；讀不到時 1.0（讀得到才送）
double play_rate()
{
    if (!g_disp)
        return 1.0;
    float speed = 1.0f, tempo = 1.0f;
    if (FAILED(g_disp->Send(AIMP_MSG_PROPERTY_SPEED, AIMP_MSG_PROPVALUE_GET, &speed)) || !(speed > 0.0f))
        speed = 1.0f;
    if (FAILED(g_disp->Send(AIMP_MSG_PROPERTY_TEMPO, AIMP_MSG_PROPVALUE_GET, &tempo)) || !(tempo > 0.0f))
        tempo = 1.0f;
    return (double)speed * (double)tempo;
}

double position_ms()
{
    double p = 0;
    return g_player && SUCCEEDED(g_player->GetPosition(&p)) ? p * 1000.0 : 0;
}

void announce()
{
    IAIMPFileInfo *fi = nullptr;
    if (!g_player || FAILED(g_player->GetInfo(&fi)) || !fi)
        return;
    double dur = 0;
    fi->GetValueAsFloat(AIMP_FILEINFO_PROPID_DURATION, &dur);
    std::string path = prop(fi, AIMP_FILEINFO_PROPID_FILENAME), title = prop(fi, AIMP_FILEINFO_PROPID_TITLE),
                artist = prop(fi, AIMP_FILEINFO_PROPID_ARTIST), album = prop(fi, AIMP_FILEINFO_PROPID_ALBUM);
    fi->Release();
    kb_track t = {};
    t.path = path.empty() ? nullptr : path.c_str();
    t.subsong = -1;
    t.title = title.empty() ? nullptr : title.c_str();
    t.artist = artist.empty() ? nullptr : artist.c_str();
    t.album = album.empty() ? nullptr : album.c_str();
    t.duration_ms = dur > 0 ? (long long)(dur * 1000.0 + 0.5) : -1;
    kb_now_playing(g_kb, &t);
}

void send_state(int st)
{
    if (st == AIMP_PLAYER_STATE_STOPPED && g_last_state != st) {
        if (g_stop_at == 0)
            g_stop_at = kb_mono_ms() + kStopDelayMs;
        return;
    }
    g_stop_at = 0;
    if (st == g_last_state)
        return;
    g_last_state = st;
    kb_state(g_kb, st == AIMP_PLAYER_STATE_PLAYING ? "play" : "pause");
    g_raw = g_sample_pos = -1;
}

void CALLBACK tick(HWND, UINT, UINT_PTR, DWORD);

void set_interval(UINT ms)
{
    if (g_interval == ms || !g_timer)
        return;
    g_interval = ms;
    g_timer = SetTimer(nullptr, g_timer, ms, tick);
}

void poll()
{
    if (!g_player || !g_kb)
        return;
    double now = kb_mono_ms();
    int st = g_player->GetState();
    bool playing = st == AIMP_PLAYER_STATE_PLAYING;
    if (g_stop_at != 0 && now >= g_stop_at) {
        g_stop_at = 0;
        if (st == AIMP_PLAYER_STATE_STOPPED && g_last_state != st) {
            g_last_state = st;
            kb_state(g_kb, "stop");
        }
    }
    if (playing) {
        double pos = position_ms();
        if (pos != g_raw) {
            g_raw = pos;
            g_sample_pos = pos;
            g_sample_mono = now;
        }
    }
    double rate = play_rate();
    // 速率改變時立刻送一則，之後每則照常帶著
    if (std::fabs(rate - g_last_rate) > 0.001)
        g_next_pos = now;
    g_last_rate = rate;
    if (now >= g_next_pos) {
        if (playing && g_sample_pos >= 0)
            kb_position_rate(g_kb, (long long)(g_sample_pos + 0.5), g_sample_mono, rate);
        g_next_pos = now + kPositionEveryMs;
    }
    set_interval(playing || g_stop_at != 0 ? kPollPlayingMs : kPollIdleMs);
}

void CALLBACK tick(HWND, UINT, UINT_PTR, DWORD)
{
    try {
        poll();
    } catch (...) {
        report("the AIMP poll timer");
    }
}

class Hook : public IAIMPMessageHook {
    LONG m_ref = 1;

public:
    HRESULT WINAPI QueryInterface(REFIID riid, void **obj) override
    {
        if (riid == IID_IUnknown || riid == IID_IAIMPMessageHook) {
            *obj = this;
            AddRef();
            return S_OK;
        }
        *obj = nullptr;
        return E_NOINTERFACE;
    }
    ULONG WINAPI AddRef() override { return InterlockedIncrement(&m_ref); }
    ULONG WINAPI Release() override
    {
        ULONG r = InterlockedDecrement(&m_ref);
        if (r == 0)
            delete this;
        return r;
    }
    void WINAPI CoreMessage(LongWord msg, int p1, void *, HRESULT *) override
    {
        try {
            if (!g_kb)
                return;
            switch (msg) {
            case AIMP_MSG_EVENT_STREAM_START:
                announce();
                g_last_state = -1;
                send_state(g_player ? g_player->GetState() : AIMP_PLAYER_STATE_PLAYING);
                break;
            case AIMP_MSG_EVENT_STREAM_START_SUBTRACK: // 網路電台換曲名
            case AIMP_MSG_EVENT_PLAYING_FILE_INFO:     // 曲目資訊變了
                announce();
                break;
            case AIMP_MSG_EVENT_PLAYER_STATE:
                send_state(p1);
                break;
            case AIMP_MSG_EVENT_PROPERTY_VALUE:
                // 只有使用者改了位置時才會有這個（AIMP SDK 的說明）：當成跳轉。停止時 AIMP 也會先把位置設成 0
                // 再報停止（量測時看到）：跳到 0 不報（真的跳回開頭時，之後的位置和畫面差超過 1 秒，
                // 桌面歌詞照樣當成跳轉）
                if (p1 == AIMP_MSG_PROPERTY_PLAYER_POSITION) {
                    double pos = position_ms();
                    if (pos >= 1.0)
                        kb_seek(g_kb, (long long)(pos + 0.5));
                    g_raw = g_sample_pos = -1;
                }
                break;
            default:
                break;
            }
        } catch (...) {
            report("an AIMP message hook");
        }
    }
};

Hook *g_hook = nullptr;

class Plugin : public IAIMPPlugin {
    LONG m_ref = 1;

public:
    HRESULT WINAPI QueryInterface(REFIID riid, void **obj) override
    {
        if (riid == IID_IUnknown) {
            *obj = this;
            AddRef();
            return S_OK;
        }
        *obj = nullptr;
        return E_NOINTERFACE;
    }
    ULONG WINAPI AddRef() override { return InterlockedIncrement(&m_ref); }
    ULONG WINAPI Release() override
    {
        ULONG r = InterlockedDecrement(&m_ref);
        if (r == 0)
            delete this;
        return r;
    }
    TChar *WINAPI InfoGet(int index) override
    {
        switch (index) {
        case AIMP_PLUGIN_INFO_NAME: return (TChar *)KB_BRAND_W L" bridge " TEXT(KARASTELLA_ADAPTER_VERSION);
        case AIMP_PLUGIN_INFO_AUTHOR: return (TChar *)KB_BRAND_W;
        case AIMP_PLUGIN_INFO_SHORT_DESCRIPTION:
            return (TChar *)L"Reports the playing track, position and playback state to " KB_LYRICS_W L" (desktop "
                            L"lyrics) over a local named pipe (player-bridge v1). Reads and writes no files and has "
                            L"no settings.";
        default: return nullptr;
        }
    }
    LongWord WINAPI InfoGetCategories() override { return AIMP_PLUGIN_CATEGORY_ADDONS; }
    HRESULT WINAPI Initialize(IAIMPCore *core) override
    {
        try {
            g_core = core;
            core->QueryInterface(IID_IAIMPServicePlayer, (void **)&g_player);
            core->QueryInterface(IID_IAIMPServiceMessageDispatcher, (void **)&g_disp);
            if (!g_player || !g_disp)
                return E_FAIL;
            IAIMPServiceVersionInfo *vi = nullptr;
            if (SUCCEEDED(core->QueryInterface(IID_IAIMPServiceVersionInfo, (void **)&vi)) && vi) {
                IAIMPString *s = nullptr;
                if (SUCCEEDED(vi->FormatInfo(&s)) && s) {
                    g_player_version = utf8(s->GetData(), s->GetLength());
                    s->Release();
                }
                vi->Release();
            }
            if (!g_pinned) {
                kb_options o = {};
                o.player = "aimp";
                o.player_version = g_player_version.empty() ? nullptr : g_player_version.c_str();
                o.adapter_version = KARASTELLA_ADAPTER_VERSION;
                g_kb = kb_open(&o);
            }
            g_hook = new Hook();
            g_disp->Hook(g_hook);
            g_timer = SetTimer(nullptr, 0, kPollIdleMs, tick);
            g_interval = kPollIdleMs;
            g_last_state = -1;
            // 外掛比播放晚載入（例：執行中啟用）：先報目前的曲目與狀態
            if (g_kb && g_player->GetState() != AIMP_PLAYER_STATE_STOPPED) {
                announce();
                send_state(g_player->GetState());
            }
            return S_OK;
        } catch (...) {
            return E_FAIL;
        }
    }
    HRESULT WINAPI Finalize() override
    {
        try {
            if (g_timer)
                KillTimer(nullptr, g_timer);
            g_timer = 0;
            g_interval = 0;
            if (g_disp && g_hook)
                g_disp->Unhook(g_hook);
            if (g_hook)
                g_hook->Release();
            g_hook = nullptr;
            if (g_kb && !kb_close(g_kb))
                g_pinned = true;
            g_kb = nullptr;
            if (g_player)
                g_player->Release();
            if (g_disp)
                g_disp->Release();
            g_player = nullptr;
            g_disp = nullptr;
        } catch (...) {
        }
        return S_OK;
    }
    void WINAPI SystemNotification(int, IUnknown *) override {}
};

} // namespace

extern "C" __declspec(dllexport) HRESULT WINAPI AIMPPluginGetHeader(IAIMPPlugin **header)
{
    try {
        *header = new Plugin();
        return S_OK;
    } catch (...) {
        return E_FAIL;
    }
}
