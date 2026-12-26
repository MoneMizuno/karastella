/* Karastella player-bridge：播放器外掛共用的用戶端（協定第 1 版，plugin-ipc §2；Windows、Linux）。
 *
 * 播放器外掛把「曲目＋毫秒位置＋播放狀態」經本機的通道送給桌面歌詞（Karastella Lyrics）。
 *
 * - 通道（雙向）：Windows 是具名管道 \\.\pipe\karastella-bridge-<使用者 SID>-<工作階段>；Linux 是抽象命名空間的
 *   Unix socket karastella-bridge-<uid>。每次寫入最多等 1 秒，逾時就取消、當作斷線（桌面歌詞卡住時播放器不會跟著卡住）。
 * - 連上後先驗證伺服器：那個行程的使用者必須是自己（Windows 上完整性等級也不可以低於自己）；不符就不送任何訊息、
 *   60 秒後再試，並經主控台回呼說一次原因。Windows 開管道時帶 SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION。
 * - 送完 hello 就照常送（不等 welcome）；讀到 welcome{accepted:false} 就停、60 秒後再試。
 * - 一般斷線每秒重試；重新連上時依序送 hello、目前的曲目與狀態（replay:true）、最新的位置。
 * - 播放器的回呼只把訊息排進佇列（位置只留最新一則），送出在背景執行緒。所有函式都可以從任何執行緒呼叫，
 *   而且不會等管道（kb_close 例外，最多約 300 ms）。
 * - 2 秒沒送過任何訊息就送 ping（暫停、停止時也送）。
 * - 不讀寫任何檔、不寫記錄檔（plugin-ipc §7）。
 *
 * 字串一律是 UTF-8（NULL＝沒有）。不合法的 UTF-8：顯示用的字串換成 U+FFFD，路徑整個不送。
 */
#ifndef KARASTELLA_BRIDGE_H
#define KARASTELLA_BRIDGE_H

/* 給人看的名稱（docs/design/branding.md §2）：只有官方建置（xtask 帶 KARASTELLA_OFFICIAL_BRAND）用正式名稱，
 * 其他建置用中性名稱（和核心 brand 同一張表）。 */
#ifdef KARASTELLA_OFFICIAL_BRAND
#define KB_BRAND "Karastella"
#define KB_BRAND_W L"Karastella"
#define KB_LYRICS "Karastella Lyrics"
#define KB_LYRICS_W L"Karastella Lyrics"
#else
#define KB_BRAND "Lyric Studio"
#define KB_BRAND_W L"Lyric Studio"
#define KB_LYRICS "Desktop Lyrics"
#define KB_LYRICS_W L"Desktop Lyrics"
#endif

#ifdef __cplusplus
extern "C" {
#endif

#if defined(KB_BUILD_DLL) && defined(_WIN32)
#define KB_API __declspec(dllexport)
#elif defined(KB_BUILD_DLL)
#define KB_API __attribute__((visibility("default")))
#else
#define KB_API
#endif

typedef struct kb_client kb_client;

/* 主控台回呼：有主控台的播放器把用戶端的錯誤印一份（例：伺服器驗證失敗的原因）。從背景執行緒呼叫。 */
typedef void (*kb_console_fn)(void *ctx, const char *message);

typedef struct kb_options {
    /* 必填：hello.player（小寫英數字與 -，32 位元組以內；fb2k、aimp、winamp、vlc） */
    const char *player;
    const char *player_version;  /* 選填 */
    const char *adapter_version; /* 選填 */
    kb_console_fn console;       /* 選填 */
    void *console_ctx;
    /* 以下只給測試用：0＝預設。正式的外掛一律留 0（通道的名稱照使用者與工作階段算） */
    const char *pipe_name;
    unsigned retry_ms;        /* 一般斷線後再試（預設 1000） */
    unsigned reject_retry_ms; /* 被拒或伺服器驗證失敗後再試（預設 60000） */
    unsigned write_ms;        /* 一次寫入的期限（預設 1000） */
    unsigned ping_ms;         /* 多久沒送就送 ping（預設 2000） */
} kb_options;

/* 開始在背景連線；參數不合法或資源不足回 NULL。 */
KB_API kb_client *kb_open(const kb_options *options);

/* 送 bye、取消進行中的 I/O、最多等約 300 ms。回 1＝已乾淨地結束並釋放；回 0＝背景執行緒沒在時間內結束：
 * 刻意不釋放那塊記憶體、並把這個模組釘住（不會被卸載），寧可少量洩漏也不碰已釋放的記憶體。之後不可以再用 c。 */
KB_API int kb_close(kb_client *c);

typedef struct kb_track {
    const char *path;  /* 絕對路徑或網址；不合規（超過 32 KiB、有控制字元、不是絕對路徑或網址）就不送 */
    long long subsong; /* CUE 等分軌的序號；< 0＝沒有 */
    const char *title, *artist, *album; /* 各 1 KiB，超過的在字的邊界截斷 */
    long long duration_ms;              /* < 0＝不知道 */
    /* 標籤：tags[2i] 是鍵、tags[2i+1] 是值；最多 32 項（鍵 64 位元組、值 1 KiB、合計 16 KiB），超過的不送 */
    const char *const *tags;
    int tag_count;
} kb_track;

/* 換曲（或網路電台換曲名）。整則超過 64 KiB 時依序拿掉 tags、album、artist、title，還不夠就不送 path。 */
KB_API void kb_now_playing(kb_client *c, const kb_track *track);
/* state："play"、"pause"、"stop"（其他值不送）。時刻是呼叫的這一刻。 */
KB_API void kb_state(kb_client *c, const char *state);
KB_API void kb_seek(kb_client *c, long long pos_ms);
/* 位置：只保留最新的一則（佇列裡還沒送的舊位置被取代）。 */
KB_API void kb_position(kb_client *c, long long pos_ms);
/* 同上，但時刻由呼叫端給（只會一段一段更新位置的播放器，以值改變的那一刻當時刻；plugin-ipc §3）。 */
KB_API void kb_position_at(kb_client *c, long long pos_ms, double mono_ms);
/* 同上，再帶播放器的速率（1.0＝原速）。rate 不是 0.1～10 的有限值時不帶（和 kb_position_at 相同）。
 * 速率改變時立刻送一則，之後每則照常帶著。 */
KB_API void kb_position_rate(kb_client *c, long long pos_ms, double mono_ms, double rate);
/* 送一則記錄給桌面歌詞。level："error"、"warn"、"info"；code：小寫英數字與 ._，64 位元組以內；
 * message 1 KiB 以內（超過的截斷）。不合規的不送。 */
KB_API void kb_log(kb_client *c, const char *level, const char *code, const char *message);

enum kb_status {
    KB_DISCONNECTED = 0,   /* 沒連著（還沒有伺服器，或斷線後在等下次重試） */
    KB_CONNECTED = 1,      /* 連著，還沒讀到 welcome（舊版伺服器不送：當作已接受） */
    KB_ACCEPTED = 2,       /* 連著，讀到 welcome{accepted:true} */
    KB_REJECTED_VERSION = 3, /* welcome{accepted:false}：版本；等 60 秒再試 */
    KB_REJECTED_BUSY = 4,    /* 同上：連線數滿了 */
    KB_REJECTED_USER = 5,    /* 同上：伺服器認為不是同一個使用者 */
    KB_REJECTED_OTHER = 6,   /* 同上：不認得的原因 */
    KB_UNTRUSTED = 7         /* 伺服器的使用者或完整性等級不符；什麼都沒送，等 60 秒再試 */
};
KB_API int kb_status(kb_client *c);

/* 測試與記錄用的計數。 */
typedef struct kb_stats {
    unsigned connects;     /* 連上幾次 */
    unsigned lines_sent;   /* 送出幾則 */
    unsigned dropped;      /* 佇列滿而丟掉的訊息 */
    unsigned write_timeouts; /* 寫入逾時（取消後當作斷線）的次數 */
} kb_stats;
KB_API void kb_get_stats(kb_client *c, kb_stats *out);

/* 單調時鐘（毫秒；Windows 是 QueryPerformanceCounter、Linux 是 CLOCK_MONOTONIC；同一台機器上各行程一致）。 */
KB_API double kb_mono_ms(void);

/* 伺服器驗證（§3.1）：行程 pid 的使用者是自己（Windows 上完整性等級也不低於自己）才回 1。 */
KB_API int kb_server_trusted(unsigned long pid);

#ifdef __cplusplus
}
#endif

#endif
