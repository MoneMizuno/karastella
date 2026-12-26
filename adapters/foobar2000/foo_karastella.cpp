// Karastella 的 foobar2000 外掛（plugin-ipc §5）：把播放中的曲目、位置與播放狀態經 player-bridge
// 送給桌面歌詞（Karastella Lyrics）。不讀寫任何檔、不連結核心、沒有設定畫面（plugin-ipc §7）。
//
// 在播放器行程裡的安全：
// - 每個回呼與計時器都包在 try/catch(...) 裡，例外不逃出去；
// - playback_control 只在主執行緒用（播放的回呼與 SetTimer 的計時器都在主執行緒）；
// - 回呼只把訊息排進共用用戶端的佇列，送出在它的背景執行緒（不卡播放器）；
// - 結束時 kb_close 最多等約 300 ms；等不到就不釋放、並把這個模組釘住（karastella_bridge.h）。
#include <SDK/foobar2000.h>

#include <atomic>
#include <exception>

#include "../bridge/karastella_bridge.h"

#define KARASTELLA_ADAPTER_VERSION "0.1.0"

DECLARE_COMPONENT_VERSION(KB_BRAND, KARASTELLA_ADAPTER_VERSION,
                          "Reports the playing track, position and playback state to " KB_LYRICS " "
                          "(desktop lyrics) over a local named pipe.\n\n"
                          "Reads and writes no files, has no settings, and talks only to " KB_LYRICS " "
                          "running as the same user on this computer.\n\n"
                          "Built with the foobar2000 SDK (BSD-style license) and pfc (zlib license); see "
                          "THIRD-PARTY-NOTICES.txt in the component package.");
VALIDATE_COMPONENT_FILENAME("foo_karastella.dll");

namespace {

kb_client *g_kb = nullptr;
UINT_PTR g_timer = 0;
// 主控台只在外掛的生命期內用（SDK：dll 卸載中不可以呼叫）
std::atomic<bool> g_console_ok{false};
// 每種錯誤只在主控台印一次
std::atomic<int> g_errors_printed{0};

// 位置每 100 ms 讀一次（主執行緒；暫定，PV-71）
constexpr UINT kTimerMs = 100;
// 只送常用的幾個標籤（暫定，PV-71）
const char *const kTags[] = {"album artist", "date", "tracknumber", "discnumber", "genre", "language"};

void console_sink(void *, const char *message)
{
    if (!g_console_ok.load())
        return;
    try {
        console::print(message);
    } catch (...) {
    }
}

// 例外：主控台印一次、送一則記錄給桌面歌詞
void report(const char *where, const char *what)
{
    try {
        pfc::string8 msg;
        msg << KB_BRAND ": " << where << ": " << (what ? what : "unknown error");
        if (g_errors_printed.fetch_add(1) < 10)
            console_sink(nullptr, msg.c_str());
        kb_log(g_kb, "warn", "fb2k.callback_error", msg.c_str());
    } catch (...) {
    }
}

// 本體放在可變參數裡：裡面最外層的逗號不會被當成巨集參數的分隔
#define GUARD(where, ...)                                                                                             \
    try {                                                                                                              \
        __VA_ARGS__;                                                                                                   \
    } catch (const std::exception &e) {                                                                                \
        report(where, e.what());                                                                                       \
    } catch (...) {                                                                                                    \
        report(where, nullptr);                                                                                        \
    }

long long to_ms(double seconds)
{
    if (!(seconds >= 0.0))
        return -1;
    return (long long)(seconds * 1000.0 + 0.5);
}

const char *meta(const file_info &info, const char *name)
{
    return info.meta_get(name, 0);
}

// 曲目資訊。dynamic：網路電台換曲名時的動態資訊（標題、演唱者以它為準）
void announce(metadb_handle_ptr track, const file_info *dynamic)
{
    if (!g_kb || !track.is_valid())
        return;
    pfc::string8 path;
    // foobar2000 的路徑是 file:// 開頭：本機檔送本機路徑，其他（網址）照原樣
    filesystem::g_get_display_path(track->get_path(), path);
    auto ref = track->get_info_ref();
    const file_info &fi = ref->info();
    const file_info &names = dynamic ? *dynamic : fi;
    const char *tags[2 * (sizeof kTags / sizeof kTags[0])];
    int n = 0;
    for (const char *k : kTags) {
        const char *v = meta(fi, k);
        if (v) {
            tags[2 * n] = k;
            tags[2 * n + 1] = v;
            n++;
        }
    }
    kb_track t{};
    t.path = path.c_str();
    // 分軌序號只在真的是分軌時送：一般的檔是 0，CUE 等分軌從 1 起（送 0 的話桌面歌詞會把每一首都當成分軌，
    // 跳過「工作目錄」「音檔旁」兩層）
    t.subsong = track->get_subsong_index() > 0 ? (long long)track->get_subsong_index() : -1;
    t.title = meta(names, "title");
    t.artist = meta(names, "artist");
    t.album = meta(fi, "album");
    t.duration_ms = to_ms(track->get_length());
    t.tags = tags;
    t.tag_count = n;
    kb_now_playing(g_kb, &t);
}

void CALLBACK tick(HWND, UINT, UINT_PTR, DWORD)
{
    GUARD("timer", {
        if (!g_kb)
            return;
        auto pc = playback_control::get();
        if (pc->is_playing() && !pc->is_paused())
            kb_position(g_kb, to_ms(pc->playback_get_position()));
    });
}

class callbacks : public play_callback_static {
public:
    unsigned get_flags() override
    {
        return flag_on_playback_new_track | flag_on_playback_stop | flag_on_playback_seek | flag_on_playback_pause |
               flag_on_playback_dynamic_info_track;
    }
    void on_playback_starting(play_control::t_track_command, bool) override {}
    void on_playback_new_track(metadb_handle_ptr track) override
    {
        GUARD("new track", {
            announce(track, nullptr);
            kb_state(g_kb, playback_control::get()->is_paused() ? "pause" : "play");
        });
    }
    void on_playback_stop(play_control::t_stop_reason reason) override
    {
        // 換曲時也會先停：那不算停止
        GUARD("stop", {
            if (reason != play_control::stop_reason_starting_another)
                kb_state(g_kb, "stop");
        });
    }
    void on_playback_seek(double t) override { GUARD("seek", kb_seek(g_kb, to_ms(t))); }
    void on_playback_pause(bool paused) override { GUARD("pause", kb_state(g_kb, paused ? "pause" : "play")); }
    void on_playback_edited(metadb_handle_ptr) override {}
    void on_playback_dynamic_info(const file_info &) override {}
    void on_playback_dynamic_info_track(const file_info &info) override
    {
        // 網路電台換曲名：同一個網址、新的標題
        GUARD("dynamic info", {
            metadb_handle_ptr track;
            if (playback_control::get()->get_now_playing(track))
                announce(track, &info);
        });
    }
    void on_playback_time(double) override {}
    void on_volume_change(float) override {}
};

class lifetime : public initquit {
public:
    void on_init() override
    {
        GUARD("init", {
            g_console_ok.store(true);
            kb_options o{};
            o.player = "fb2k";
            o.player_version = core_version_info::g_get_version_string();
            o.adapter_version = KARASTELLA_ADAPTER_VERSION;
            o.console = console_sink;
            g_kb = kb_open(&o);
            if (!g_kb)
                console_sink(nullptr, KB_BRAND ": could not start the connection to " KB_LYRICS ".");
            g_timer = SetTimer(nullptr, 0, kTimerMs, tick);
            // 已經在播（例：外掛比播放晚載入）：先報目前的曲目與狀態
            metadb_handle_ptr track;
            auto pc = playback_control::get();
            if (pc->get_now_playing(track)) {
                announce(track, nullptr);
                kb_state(g_kb, pc->is_paused() ? "pause" : "play");
            }
        });
    }
    void on_quit() override
    {
        GUARD("quit", {
            if (g_timer)
                KillTimer(nullptr, g_timer);
            g_timer = 0;
            kb_client *c = g_kb;
            g_kb = nullptr;
            kb_close(c);
            g_console_ok.store(false);
        });
    }
};

FB2K_SERVICE_FACTORY(callbacks);
FB2K_SERVICE_FACTORY(lifetime);

} // namespace
