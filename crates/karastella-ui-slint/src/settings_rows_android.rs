//! Android 才有的設定頁與列（tablet-adaptation §2.1）：和 PC 同一份欄位表，拿掉用不到的、加上 Android 才有的。
//! 畫面的包裝在 `settings_host.rs`；這裡只有資料，桌面的單元測試也編（每一列存的值核心都要收）。

use super::{Field, Kind, f, note};
use karastella_core::settings::Value;

type Page = (&'static str, Vec<Field>);

/// 拿掉第一個符合的欄位，緊接著的說明一起拿掉。
fn drop_with_note(v: &mut Vec<Field>, hit: impl Fn(&Field) -> bool) {
    if let Some(i) = v.iter().position(hit) {
        v.remove(i);
        if v.get(i).is_some_and(|x| matches!(x.kind, Kind::Note)) {
            v.remove(i);
        }
    }
}

fn drop_label(v: &mut Vec<Field>, label: &str) {
    v.retain(|x| x.label != label);
}

/// 播放控制（design/player §5.8；藍圖 bp-settings-media-focus）：Android 才有的一頁，排在「行為」後面。
/// 每種情境一個下拉，選項只放那個情境開放的；存的值與預設見 `media_focus::cfg_of`（`[player] android_*`，每首歌開始時讀）。
fn playback_page() -> Page {
    let sv = |v: &str| Value::Str(v.to_string());
    let pick =
        |path: &'static [&'static str], label: &'static str, opts: Vec<(&str, &'static str)>| {
            let default = sv(opts[0].0);
            f(
                path,
                label,
                Kind::Enum(opts.into_iter().map(|(v, l)| (sv(v), l)).collect()),
                default,
            )
        };
    (
        "播放",
        vec![
            note(
                "其他 App 或系統需要發出聲音時，{app} 的處理方式。僅在因該情況而暫停時才會自動恢復；若是您自行按下暫停，之後不會自動播放。",
            ),
            pick(
                &["player", "android_focus_loss"],
                "其他 App 開始播放時（音樂、影片）：",
                vec![
                    ("pause", "暫停"),
                    ("pause_resume", "暫停，對方結束後恢復"),
                    ("ignore", "不處理（同時發出聲音）"),
                ],
            ),
            pick(
                &["player", "android_focus_transient"],
                "短暫插播（導航語音、語音助理）：",
                vec![
                    ("pause_resume", "暫停，結束後恢復"),
                    ("pause", "暫停"),
                    ("ignore", "不處理（同時發出聲音）"),
                ],
            ),
            pick(
                &["player", "android_focus_duck"],
                "可以壓低音量的插播（通知音）：",
                vec![
                    ("duck", "壓低音量，結束後恢復"),
                    ("pause_resume", "暫停，結束後恢復"),
                    ("ignore", "不理會"),
                ],
            ),
            pick(
                &["player", "android_call"],
                "來電、通話中：",
                vec![
                    ("pause", "暫停（掛掉後自己按播放）"),
                    ("pause_resume", "暫停，掛掉後恢復"),
                    ("ignore", "不暫停（繼續播放）"),
                ],
            ),
            pick(
                &["player", "android_alarm"],
                "鬧鐘響起：",
                vec![("transient", "同「短暫插播」"), ("pause", "暫停")],
            ),
            pick(
                &["player", "android_unplug_wired"],
                "拔除有線耳機時：",
                vec![
                    ("pause", "暫停"),
                    ("warn", "不暫停，改從喇叭播（先警告）"),
                    ("ignore", "不暫停也不警告"),
                ],
            ),
            pick(
                &["player", "android_unplug_bt"],
                "藍牙耳機或喇叭斷線：",
                vec![
                    ("pause", "暫停"),
                    ("warn", "不暫停，改從喇叭播（先警告）"),
                    ("ignore", "不暫停也不警告"),
                ],
            ),
            pick(
                &["player", "android_replug"],
                "接回耳機或藍牙：",
                vec![("stay", "不動"), ("resume", "自動繼續（因斷線而暫停時）")],
            ),
            note(
                "恢復時先等待約 1 秒，音量由小漸大，避免插播結束時突然變大聲。選擇「不暫停」時，聲音會從喇叭播出。變更自下一首起生效。",
            ),
            // 電視的安全邊界（design/player §6.4；PV-433）
            note(
                "部分電視會裁切畫面邊緣。留邊時，播放器的選單列與控制列將向內縮（左右 48、上下 27 dp）。",
            ),
            pick(
                &["player", "safe_area"],
                "畫面留邊：",
                vec![
                    ("auto", "依裝置（電視保留，其他不保留）"),
                    ("on", "留邊"),
                    ("off", "不留"),
                ],
            ),
            // 讀取中的圖案（藍圖 bp-loading-spinner：三種都有，預設第一種；PV-493）。非官方建置預設是掃光條
            pick(&["player", "loading_style"], "讀取中的圖案：", {
                let mut styles = vec![
                    ("star", "掃光的星"),
                    ("sparkles", "閃爍的星點"),
                    ("bar", "掃光條"),
                ];
                if !karastella_core::brand::official() {
                    styles.rotate_right(1);
                }
                styles
            }),
            note("選歌清單讀取資料夾、計算歌曲數時顯示。系統關閉動畫時，改為顯示靜止的圖案。"),
        ],
    )
}

/// 備份與還原（docs/design/backup-restore.md §2）：Android 才有的一頁，排在最後。
fn backup_page() -> Page {
    let go = |label, id| f(&[], label, Kind::Command(id), Value::Bool(false));
    (
        "備份與還原",
        vec![
            note(
                "移除 App 時，系統會一併刪除 App 內的設定、儲存的歌詞與打點進度。移除之前，請先建立備份。",
            ),
            go("建立備份…", "backup.create"),
            f(
                &[],
                "上次備份：",
                Kind::Info("backup.last"),
                Value::Bool(false),
            ),
            f(&[], "", Kind::Separator, Value::Bool(false)),
            go("從備份還原…", "backup.restore"),
            note("還原之前會先顯示備份的內容，確認之後才開始。目前的資料會先另存一份，可以復原。"),
            go("復原上次的還原", "backup.undo"),
        ],
    )
}

/// PC 的頁 → Android 的頁。
pub(super) fn android_pages(pages: Vec<Page>) -> Vec<Page> {
    let mut out: Vec<Page> = pages
        .into_iter()
        // 熱鍵（Android 沒有全域熱鍵）、播放器（PC 的播放器外掛）整頁不放
        .filter(|(name, _)| !matches!(*name, "熱鍵" | "播放器"))
        .map(|(name, mut v)| match name {
            // 換模式不必重新啟動；浮動歌詞一律在最上層（App 裡的歌詞沒有視窗）
            "顯示" => {
                v.retain(|x| {
                    x.path != ["overlay", "topmost"]
                        && !(matches!(x.kind, Kind::Note) && x.label.contains("變更模式時將重新啟動桌面歌詞"))
                });
                (name, v)
            }
            // 只有一個螢幕；「回到錨點位置」是交給桌面歌詞的指令（Android 沒有）
            "位置與螢幕" => {
                drop_with_note(&mut v, |x| matches!(x.kind, Kind::Monitor));
                drop_with_note(&mut v, |x| matches!(x.kind, Kind::Command(_)));
                v.insert(
                    0,
                    note("此頁的設定適用於 App 內的歌詞。浮動歌詞的位置與寬度，請於互動模式中直接拖曳調整。"),
                );
                v.insert(
                    1,
                    f(
                        &[],
                        "浮動歌詞回到預設的位置與寬度",
                        Kind::Command("android.resetBox"),
                        Value::Bool(false),
                    ),
                );
                ("位置", v)
            }
            // 系統匣（沒有）
            "行為" => {
                v.retain(|x| {
                    !matches!(
                        x.path,
                        ["overlay", "tray_left_click" | "tray_double_click"]
                    )
                });
                // 互動模式的閒置秒數：說明換成觸控的說法（桌面版寫的是 Esc 與選單）
                if let Some(i) = v
                    .iter()
                    .position(|x| x.path == ["overlay", "interactive_timeout_s"])
                    && let Some(x) = v.get_mut(i + 1).filter(|x| matches!(x.kind, Kind::Note))
                {
                    *x = note("互動模式可拖移浮動歌詞；設定秒數時，閒置超過該時間即恢復穿透。設為 0 時不自動結束，請點兩下歌詞或使用通知的按鈕結束。");
                }
                // 滑鼠穿透：浮動歌詞另有自己的開關（下面的「可以點穿過去」）
                drop_with_note(&mut v, |x| x.path == ["overlay", "click_through"]);
                v.retain(|x| !(matches!(x.kind, Kind::Note) && x.label.starts_with("按右鍵一律")));
                let mut a = vec![
                    f(
                        crate::tablet_settings::FLOATING,
                        "浮動歌詞（顯示在其他 App 上面）",
                        Kind::Bool,
                        Value::Bool(false),
                    ),
                    note("初次開啟時，將引導您前往系統設定，允許「顯示在其他應用程式上層」。"),
                    f(
                        &["overlay", "android_passthrough"],
                        "浮動歌詞可以點穿過去",
                        Kind::Bool,
                        Value::Bool(true),
                    ),
                    note(
                        "開啟時可操作後方的 App，不透明度上限為 80%（Android 的規定；以下的設定較高時，仍以 80% 為準）；關閉時歌詞列會阻擋觸控，可完全不透明。",
                    ),
                    // 不透明度（Android 的浮動歌詞可調透明；PV-477）
                    f(
                        &["overlay", "android_opacity"],
                        "浮動歌詞的不透明度：",
                        Kind::Enum(vec![
                            (Value::Int(30), "30%"),
                            (Value::Int(40), "40%"),
                            (Value::Int(50), "50%"),
                            (Value::Int(60), "60%"),
                            (Value::Int(70), "70%"),
                            (Value::Int(80), "80%"),
                            (Value::Int(90), "90%"),
                            (Value::Int(100), "100%"),
                        ]),
                        Value::Int(100),
                    ),
                    // 在 App 裡時（在播放畫面時藏起來、離開就出現，避免兩份歌詞疊在一起；PV-476）
                    f(
                        &["overlay", "android_in_app"],
                        "在 {app} 裡時，浮動歌詞：",
                        Kind::Enum(vec![
                            (Value::Str("player".into()), "在播放與打點畫面藏起來（建議）"),
                            (Value::Str("app".into()), "在 {app} 中隱藏"),
                            (Value::Str("never".into()), "一直顯示"),
                        ]),
                        Value::Str("player".into()),
                    ),
                    // 螢幕常亮（design/player §5.1；藍圖 bp-settings-caffeine；鍵與預設見 keep_awake.rs）
                    f(
                        &["overlay", "android_keep_awake"],
                        "浮動歌詞開著時螢幕保持亮著",
                        Kind::Bool,
                        Value::Bool(true),
                    ),
                    note(
                        "僅在螢幕開啟且未鎖定時有效；鎖定畫面依系統的逾時設定關閉（避免誤觸後螢幕持續亮起）。可從浮動歌詞的通知或快速設定的「{app} 常亮」僅關閉本次。",
                    ),
                    f(
                        &["overlay", "android_keep_awake_pause_min"],
                        "暫停多久後不再保持亮著：",
                        Kind::Enum(vec![
                            (Value::Int(1), "1 分鐘"),
                            (Value::Int(5), "5 分鐘"),
                            (Value::Int(10), "10 分鐘（建議）"),
                            (Value::Int(30), "30 分鐘"),
                            (Value::Int(0), "一直保持"),
                        ]),
                        Value::Int(10),
                    ),
                    f(
                        &["overlay", "android_keep_awake_battery"],
                        "電量低且未充電時，不保持螢幕開啟",
                        Kind::Bool,
                        Value::Bool(false),
                    ),
                    f(
                        &["overlay", "android_keep_awake_battery_pct"],
                        "電量低於：",
                        Kind::Enum(vec![
                            (Value::Int(5), "5%"),
                            (Value::Int(10), "10%"),
                            (Value::Int(15), "15%"),
                            (Value::Int(20), "20%"),
                            (Value::Int(30), "30%"),
                        ]),
                        Value::Int(15),
                    ),
                    f(
                        &["overlay", "android_fps"],
                        "浮動歌詞每秒格數：",
                        Kind::Enum(vec![
                            (Value::Int(30), "30"),
                            (Value::Int(60), "60（建議）"),
                            (Value::Int(120), "120"),
                        ]),
                        Value::Int(60),
                    ),
                    f(
                        crate::tablet_settings::FOLLOW_APPS,
                        "跟隨其他音樂 App 的歌曲",
                        Kind::Bool,
                        Value::Bool(false),
                    ),
                    note("需允許「通知存取」，才能讀取其他 App 正在播放的內容；歌詞依「歌詞探索」頁的設定尋找。"),
                    // 和電腦版「播放器」頁同一個設定，只列手機上有的來源
                    f(
                        &["overlay", "source"],
                        "歌詞跟隨的播放器(&S)：",
                        Kind::Enum(vec![
                            (Value::Str("auto".into()), "自動（最近開始播放或換曲的播放器）"),
                            (Value::Str("karastella".into()), "這個 App"),
                            (Value::Str("android-media".into()), "其他音樂 App"),
                        ]),
                        Value::Str("auto".into()),
                    ),
                    note("選擇「其他音樂 App」時，須先開啟上方的「跟隨其他音樂 App 的歌曲」。"),
                ];
                a.extend(v);
                (name, a)
            }
            "歌詞探索" => {
                drop_label(&mut v, "工作目錄僅搜尋最上層；請在 Studio 變更工作目錄。");
                drop_label(&mut v, "不跟隨捷徑、符號連結與 junction。");
                let at = v
                    .iter()
                    .position(|x| matches!(x.kind, Kind::Order))
                    .map_or(0, |i| i + 1);
                v.splice(
                    at..at,
                    [f(&[], "工作資料夾：", Kind::Info("workdir"), Value::Bool(false))],
                );
                // 「所有檔案存取權」降成進階（android-flows §3.3）：放在這一頁最後、分隔線下面
                v.extend([
                    f(&[], "", Kind::Separator, Value::Bool(false)),
                    note(
                        "進階（多數情況不需要）：以媒體庫或「＋ 加入資料夾…」選歌、以系統的資料夾選取設定歌詞資料夾，均不需要此權限。",
                    ),
                    f(
                        crate::tablet_settings::ALL_FILES,
                        "直接讀音樂與歌詞（所有檔案存取權）",
                        Kind::Bool,
                        Value::Bool(false),
                    ),
                    note(
                        "開啟後將直接讀取 Music 與 karastella_lyrics；寫入一律只寫入工作資料夾。關閉時使用系統的資料夾選取授權，歌詞將複製至 App 資料夾的 lyrics/。",
                    ),
                ]);
                if let Some(i) = v.iter().position(|x| matches!(x.kind, Kind::Folders)) {
                    v.insert(
                        i + 1,
                        note("「新增…」將開啟系統的資料夾選擇畫面；已開啟所有檔案存取權時，將直接使用該資料夾的路徑。"),
                    );
                }
                (name, v)
            }
            // 工作資料夾在「歌詞探索」頁；說明不提 Studio
            "一般" => {
                v.retain(|x| !matches!(x.kind, Kind::Info("workdir")));
                // 記錄檔：打不開資料夾，改成分享（排在「寫記錄檔」與它的說明後面）
                let at = v
                    .iter()
                    .position(|x| x.path == ["logging", "lyrics"])
                    .map_or(0, |i| (i + 2).min(v.len()));
                v.insert(
                    at,
                    f(
                        &[],
                        "分享記錄檔…",
                        Kind::Command("android.shareLogs"),
                        Value::Bool(false),
                    ),
                );
                if let Some(x) = v
                    .iter_mut()
                    .find(|x| matches!(x.kind, Kind::Note) && x.label.starts_with("介面語言、工作目錄、外觀和 Studio 共用"))
                {
                    *x = note("介面語言按「確定」後生效。");
                }
                // 深淺色：播放器和編輯器共用（編輯器的「檢視 ▸ 外觀」）
                v.push(f(
                    &["general", "appearance"],
                    "外觀：",
                    Kind::Enum(vec![
                        (Value::Str("system".into()), "跟隨系統"),
                        (Value::Str("light".into()), "淺色"),
                        (Value::Str("dark".into()), "深色"),
                    ]),
                    Value::Str("system".into()),
                ));
                v.push(note("播放器與編輯器共用，按「確定」後生效。"));
                (name, v)
            }
            _ => (name, v),
        })
        .collect();
    let at = out
        .iter()
        .position(|(n, _)| *n == "行為")
        .map_or(out.len(), |i| i + 1);
    out.insert(at, playback_page());
    if cfg!(any(not(target_os = "android"), kt_studio_ui)) {
        out.push(backup_page());
    }
    out
}
