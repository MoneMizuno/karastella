//! 建置時：
//! 1. 照 `src/tr_keys.rs` 產生 Slint 的字串表 `Tr`（每一句一個 `@tr("情境|註記" => "原文")`）；
//! 2. 把 Qt 版的翻譯 `apps/i18n/ui_{en,ja,ko}.ts` 裡用得到的那幾句轉成 gettext 的 `.po`（放在建置資料夾，不另外提交）；
//! 3. 用 slint-build 編 `ui/lyrics.slint`＋`Tr`，翻譯一起打包進程式（繁中原文是預設語言）；
//! 4. Rust 版桌面歌詞的執行檔加上圖示與版本資源（tools/winres.rs；開始功能表、工作列看得到圖示）。
//!
//! 只在建置時跑：讀工作區裡的 `apps/i18n/`、寫建置資料夾（`OUT_DIR`），不是產品的檔案存取，所以不經沙箱。
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

#[path = "../../tools/winres.rs"]
mod winres;

include!("src/tr_keys.rs");
include!("src/tr_extra.rs");
include!("src/tr_android.rs");

/// Slint 內建文字框的右鍵選單（std-widgets 的 `LineEditBase`、`TextEditBase`；`@tr` 沒寫情境＝元件名稱）：
/// （情境, 原文, 繁中, 英文, 日文, 韓文）。照各語言 Windows 的慣例（Qt 版是 Qt 自己的翻譯）。
/// 繁中介面也選一份翻譯（`zh_TW`，只有這幾句；其他句子的原文本來就是繁中）。
const STD_WIDGET_TR: &[(&str, &str, &str, &str, &str, &str)] = &[
    (
        "LineEditBase",
        "Undo",
        "復原",
        "Undo",
        "元に戻す",
        "실행 취소",
    ),
    (
        "LineEditBase",
        "Redo",
        "重做",
        "Redo",
        "やり直し",
        "다시 실행",
    ),
    ("LineEditBase", "Cut", "剪下", "Cut", "切り取り", "잘라내기"),
    ("LineEditBase", "Copy", "複製", "Copy", "コピー", "복사"),
    (
        "LineEditBase",
        "Paste",
        "貼上",
        "Paste",
        "貼り付け",
        "붙여넣기",
    ),
    (
        "LineEditBase",
        "Select All",
        "全選",
        "Select All",
        "すべて選択",
        "모두 선택",
    ),
    (
        "TextEditBase",
        "Undo",
        "復原",
        "Undo",
        "元に戻す",
        "실행 취소",
    ),
    (
        "TextEditBase",
        "Redo",
        "重做",
        "Redo",
        "やり直し",
        "다시 실행",
    ),
    ("TextEditBase", "Cut", "剪下", "Cut", "切り取り", "잘라내기"),
    ("TextEditBase", "Copy", "複製", "Copy", "コピー", "복사"),
    (
        "TextEditBase",
        "Paste",
        "貼上",
        "Paste",
        "貼り付け",
        "붙여넣기",
    ),
    (
        "TextEditBase",
        "Select All",
        "全選",
        "Select All",
        "すべて選択",
        "모두 선택",
    ),
];

/// Qt 的語言檔 → Slint 的語言資料夾名稱（`slint::select_bundled_translation` 用的）。
const LANGS: &[(&str, &str)] = &[("ui_en.ts", "en"), ("ui_ja.ts", "ja"), ("ui_ko.ts", "ko")];

/// 寫一個產生的檔：內容沒變就不重寫，重寫的把修改時間設成很久以前。
/// Slint 會請 cargo 盯著它讀過的每一個檔，包括這裡剛產生的；每次都是新寫的話，cargo 當成來源變了，
/// 每一個指令都把整個套件重編一次。真正的來源（ui/、src/*_data.rs、翻譯檔、圖示）另外列。
fn write_generated(path: &Path, text: &str) {
    if std::fs::read_to_string(path).is_ok_and(|old| old == text) {
        return;
    }
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(315_532_800);
    std::fs::write(path, text)
        .and_then(|()| std::fs::File::options().write(true).open(path))
        .and_then(|f| f.set_modified(old))
        .unwrap_or_else(|e| panic!("寫不出 {}：{e}", path.display()));
}

fn main() {
    winres::embed(&[winres::Bin {
        bin: "lyrics-demo",
        official: "Karastella Lyrics (Rust)",
        unofficial: "Desktop Lyrics (Rust, Unofficial build)",
        file: ("Karastella Lyrics (Rust)", "Desktop Lyrics (Rust)"),
        icons: &["apps/karastella_qt/icons/lyrics.ico"],
    }]);
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out = PathBuf::from(std::env::var("OUT_DIR").expect("OUT_DIR"));
    let i18n = manifest.join("../../apps/i18n");
    println!("cargo:rerun-if-changed=src/tr_keys.rs");
    println!("cargo:rerun-if-changed=src/tr_extra.rs");
    println!("cargo:rerun-if-changed=src/tr_android.rs");
    println!("cargo:rerun-if-changed=src/studio_menus_data.rs");
    println!("cargo:rerun-if-changed=src/studio_shortcuts_data.rs");
    println!("cargo:rerun-if-changed=ui");
    for (ts, _) in LANGS {
        println!("cargo:rerun-if-changed={}", i18n.join(ts).display());
    }
    // 代碼的句子（src/codes.rs 用；繁中也是查表）
    println!("cargo:rerun-if-changed=src/codes_data.rs");
    let code_langs = [
        "codes_zh_TW.ts",
        "codes_ja.ts",
        "codes_en.ts",
        "codes_ko.ts",
    ];
    for ts in code_langs {
        println!("cargo:rerun-if-changed={}", i18n.join(ts).display());
    }
    write_generated(&out.join("codes_tr.rs"), &codes_tr(&i18n, &code_langs));

    // 1. 字串表
    // 一張陣列（不用一長串 if：句子多時 Slint 編譯器遞迴太深、建置程式堆疊溢位）
    let mut tr = String::from(
        "// build.rs 產生（src/tr_keys.rs、src/tr_extra.rs、src/tr_android.rs）；別手改。\nexport global Tr {\n    out property <[string]> table: [\n",
    );
    // TR_KEYS（翻譯在 Qt 版）之後接 TR_EXTRA、TR_ANDROID（Rust 版專用；沒有區分註記），最後是選單的字（Menu 情境、註記＝指令 ID；
    // Rust 端用 MENU_KEYS 查位置，指令名字在 Rust 端也翻得到）
    let menu = command_strings();
    let menu_keys: String = menu
        .iter()
        .map(|(_, id, text)| format!("    ({id:?}, {text:?}),\n"))
        .collect();
    write_generated(
        &out.join("menu_keys.rs"),
        &format!(
            "// build.rs 產生（選單列的指令）；別手改。\npub const MENU_KEYS: &[(&str, &str)] = &[\n{menu_keys}];\n"
        ),
    );
    let all = TR_KEYS
        .iter()
        .copied()
        .chain(
            TR_EXTRA
                .iter()
                .chain(TR_ANDROID)
                .map(|(c, s, ..)| (*c, "", *s)),
        )
        .chain(menu.iter().copied());
    for (ctx, comment, src) in all {
        // 參數 {0}、{1}…原樣留著（Rust 端再換）；空的 {}（Slint 直接 @tr 的位置參數，例：player.slint 的
        // 「關於 {}」帶產品名稱）在字串表裡也原樣留著
        let args: String = (0..10)
            .take_while(|n| src.contains(&format!("{{{n}}}")))
            .map(|n| format!(", \"{{{n}}}\""))
            .chain(std::iter::repeat_n(
                ", \"{}\"".to_string(),
                src.matches("{}").count(),
            ))
            .collect();
        writeln!(
            tr,
            "        @tr(\"{}\" => \"{}\"{args}),",
            esc(&context(ctx, comment)),
            esc(&tr_braces(src))
        )
        .expect("寫得進字串");
    }
    tr.push_str("    ];\n");
    // 複數句（原文有 %n）的單數形：照 TR_KEYS 裡 %n 句子的順序（Rust 端的 tn 數量是 1 時用）
    tr.push_str("    out property <[string]> one: [\n");
    for (ctx, comment, src) in TR_KEYS.iter().filter(|k| k.2.contains("%n")) {
        // 複數句也可能另有 {0}…（例「已另存 %n 個檔到「{0}」。」）：參數照樣留著
        let args: String = (0..10)
            .take_while(|n| src.contains(&format!("{{{n}}}")))
            .map(|n| format!(", \"{{{n}}}\""))
            .collect();
        writeln!(
            tr,
            "        @tr(\"{}\" => \"{}\"{args}),",
            esc(&format!("{}|one", context(ctx, comment))),
            esc(&tr_braces(src))
        )
        .expect("寫得進字串");
    }
    // Slint 內建文字框右鍵選單的字（出圖時逐語言查一次，確認有翻到）
    tr.push_str("    ];\n    out property <[string]> std-widgets: [\n");
    for (ctx, src, ..) in STD_WIDGET_TR {
        writeln!(tr, "        @tr(\"{ctx}\" => \"{src}\"),").expect("寫得進字串");
    }
    tr.push_str(
        "    ];\n    public pure function get(i: int) -> string {\n        return i >= 0 && i < self.table.length ? self.table[i] : \"\";\n    }\n    public pure function get-one(i: int) -> string {\n        return i >= 0 && i < self.one.length ? self.one[i] : \"\";\n    }\n}\n",
    );
    write_generated(&out.join("tr.slint"), &tr);
    let ui_path = |f: &str| manifest.join(f).display().to_string().replace('\\', "/");
    let main = format!(
        "import {{ LyricsView }} from \"{}\";\nimport {{ ControlPanel, Notice, ChooseLyrics, LyricsWelcome, LyricsAboutWindow, WelcomePlayer, WelcomePlatform }} from \"{}\";\nimport {{ SettingsWindow }} from \"{}\";\nimport {{ FontLibraryDialog, FontLibRow, FontLibText }} from \"{}\";\nimport {{ StudioWindow, StudioCommands, DynItem, StudioTable, StudioRow, StudioUnit, StudioTransport, StudioQuick, TapCtx, StudioTimeline, StudioBlock, StudioSpan, StudioTick, StudioContext, StudioCtxAt, StudioProps, PropSinger, StudioSourceView, SourceMark, TextOps }} from \"studio.slint\";\nimport {{ StudioExportDialog, ExportExtra }} from \"{}\";\nimport {{ StudioCalibrationDialog }} from \"{}\";\nimport {{ StudioImpactDialog, ImpactRow }} from \"{}\";\nimport {{ StudioSplitDialog, SplitGap }} from \"{}\";\nimport {{ StudioTransformDialog, TransformPart }} from \"{}\";\nimport {{ StudioFindDialog, StudioGotoDialog }} from \"{}\";\nimport {{ StudioOptionsDialog, OptionField, OptionsText }} from \"{}\";\nimport {{ StudioTextPanel, StudioTextTab, TextSpace }} from \"{}\";\nimport {{ StudioShortcutsDialog, ShortcutRow, ShortcutsText }} from \"{}\";\nimport {{ StudioSourceAsk }} from \"{}\";\nimport {{ StudioOffsetDialog, OffsetText }} from \"{}\";\nimport {{ StudioValidationPanel, StudioValidationTab, ValidationRow }} from \"{}\";\nimport {{ StudioTrackDialog, TrackText, StudioTrackDeleteDialog, TrackDeleteText, StudioPairDialog, PairText }} from \"{}\";\nimport {{ StudioPairTab, PairPanelRow, PairPanelText }} from \"{}\";\nimport {{ StudioBatchDialog, BatchRow }} from \"{}\";\nimport {{ StudioAlignDialog, AlignGroupRow, AlignTableRow }} from \"{}\";\nimport {{ StudioKanaLineDialog, KanaLineText }} from \"{}\";\nimport {{ StudioRubyDialog, RubyText, RubySeg }} from \"{}\";\nimport {{ StudioHelpWindow, StudioLicensesWindow, StudioAboutWindow, HelpRow }} from \"{}\";\nimport {{ StudioSpeedDialog }} from \"{}\";\nimport {{ StudioLinksDialog, LinkRow }} from \"{}\";\nimport {{ StudioReadingTableDialog, StudioReadingPairDialog, ReadingTableRow, ReadingTableText }} from \"{}\";\nimport {{ StudioReopenDialog, ReopenRow }} from \"{}\";\nimport {{ StudioWorkspaceManage, StudioNameDialog }} from \"{}\";\nimport {{ StudioCrossReadingDialog, CrossReadingText, StudioPasteTimesDialog, StudioPasteNoMatch }} from \"{}\";\nimport {{ StudioSingersDialog, SingersText, SingerRow, StudioSingerEditDialog, SingerEditText }} from \"{}\";\nimport {{ StudioReadingTab }} from \"{}\";\nimport {{ StudioMetaDialog, MetaText, CreditRow }} from \"{}\";\nimport {{ StudioRecogDialog, RecogText, RecogRow, StudioRolesDialog, RolesText, RolesRow }} from \"{}\";\nimport {{ StudioPluginsDialog, PluginsText, PluginRow }} from \"{}\";\nimport {{ StudioRecoveryDialog, RecoveryRow, RecoveryText }} from \"{}\";\nimport {{ StudioProfilesDialog, ProfilesText }} from \"{}\";\nimport {{ StudioMessage }} from \"{}\";\nimport {{ StudioAutofillIntro, AutofillText }} from \"{}\";\nimport {{ StudioBackupDialog, BackupRow, StudioStartCard }} from \"{}\";\nimport {{ BpStudioMain, BpRow, BpUnit, BpBlock, BpErgoSettings, BpPasteTimes, BpPasteTimes65, BpChoice, BpNoMatch, BpLinks, BpLinkRow }} from \"{}\";\nimport {{ BpTabLyrics, BpSongBrowser, BpSourceBrowser, BpPermissionCard, BpMessage, BpQuickTap, TLyric, TSong, TStation }} from \"{}\";\nimport {{ BpFontLibrary, BpFontRow, BpReadingTable, BpReadingRow, BpCreditPlates, BpCredit, BpCreditPlates, BpCredit }} from \"{}\";\nimport {{ BpStampStudio, BpStampStates, BpTouchSelect, BpTouchTimeline }} from \"{}\";\nimport {{ Player, PSong }} from \"{}\";\nimport {{ Kit, KStack }} from \"{}\";\nimport {{ Tr }} from \"tr.slint\";\nexport {{ LyricsView, ControlPanel, Notice, ChooseLyrics, LyricsWelcome, LyricsAboutWindow, WelcomePlayer, WelcomePlatform, SettingsWindow, FontLibraryDialog, FontLibRow, FontLibText, StudioWindow, StudioCommands, DynItem, StudioTable, StudioRow, StudioUnit, StudioTransport, StudioQuick, TapCtx, StudioTimeline, StudioBlock, StudioSpan, StudioTick, StudioContext, StudioCtxAt, StudioProps, PropSinger, StudioSourceView, SourceMark, TextOps, StudioExportDialog, ExportExtra, StudioCalibrationDialog, StudioImpactDialog, ImpactRow, StudioSplitDialog, SplitGap, StudioTransformDialog, TransformPart, StudioFindDialog, StudioGotoDialog, StudioOptionsDialog, OptionField, OptionsText, StudioTextPanel, StudioTextTab, TextSpace, StudioShortcutsDialog, ShortcutRow, ShortcutsText, StudioSourceAsk, StudioOffsetDialog, OffsetText, StudioValidationPanel, StudioValidationTab, ValidationRow, StudioTrackDialog, TrackText, StudioTrackDeleteDialog, TrackDeleteText, StudioPairDialog, PairText, StudioPairTab, PairPanelRow, PairPanelText, StudioBatchDialog, BatchRow, StudioAlignDialog, AlignGroupRow, AlignTableRow, StudioKanaLineDialog, KanaLineText, StudioRubyDialog, RubyText, RubySeg, StudioHelpWindow, StudioLicensesWindow, StudioAboutWindow, HelpRow, StudioSpeedDialog, StudioLinksDialog, LinkRow, StudioReadingTableDialog, StudioReadingPairDialog, ReadingTableRow, ReadingTableText, StudioReopenDialog, ReopenRow, StudioWorkspaceManage, StudioNameDialog, StudioCrossReadingDialog, CrossReadingText, StudioPasteTimesDialog, StudioPasteNoMatch, StudioSingersDialog, SingersText, SingerRow, StudioSingerEditDialog, SingerEditText, StudioReadingTab, StudioMetaDialog, MetaText, CreditRow, StudioRecogDialog, RecogText, RecogRow, StudioRolesDialog, RolesText, RolesRow, StudioPluginsDialog, PluginsText, PluginRow, StudioRecoveryDialog, RecoveryRow, RecoveryText, StudioProfilesDialog, ProfilesText, StudioMessage, StudioAutofillIntro, AutofillText, StudioBackupDialog, BackupRow, StudioStartCard, BpStudioMain, BpRow, BpUnit, BpBlock, BpErgoSettings, BpPasteTimes, BpPasteTimes65, BpChoice, BpNoMatch, BpLinks, BpLinkRow, BpTabLyrics, BpSongBrowser, BpSourceBrowser, BpPermissionCard, BpMessage, BpQuickTap, TLyric, TSong, TStation, BpStampStudio, BpStampStates, BpTouchSelect, BpTouchTimeline, BpFontLibrary, BpFontRow, BpReadingTable, BpReadingRow, BpCreditPlates, BpCredit, Player, PSong, Kit, KStack, Tr }}\n",
        ui_path("ui/lyrics.slint"),
        ui_path("ui/panel.slint"),
        ui_path("ui/settings.slint"),
        ui_path("ui/fontlibrary.slint"),
        ui_path("ui/export.slint"),
        ui_path("ui/calibration.slint"),
        ui_path("ui/impact.slint"),
        ui_path("ui/split.slint"),
        ui_path("ui/transform.slint"),
        ui_path("ui/find.slint"),
        ui_path("ui/options.slint"),
        ui_path("ui/textpanel.slint"),
        ui_path("ui/shortcuts.slint"),
        ui_path("ui/source.slint"),
        ui_path("ui/offset.slint"),
        ui_path("ui/validation.slint"),
        ui_path("ui/track.slint"),
        ui_path("ui/pairpanel.slint"),
        ui_path("ui/batch.slint"),
        ui_path("ui/align.slint"),
        ui_path("ui/kanaline.slint"),
        ui_path("ui/ruby.slint"),
        ui_path("ui/help.slint"),
        ui_path("ui/speed.slint"),
        ui_path("ui/links.slint"),
        ui_path("ui/readingtable.slint"),
        ui_path("ui/reopen.slint"),
        ui_path("ui/workspace.slint"),
        ui_path("ui/crossreading.slint"),
        ui_path("ui/singers.slint"),
        ui_path("ui/readingpanel.slint"),
        ui_path("ui/meta.slint"),
        ui_path("ui/recog.slint"),
        ui_path("ui/plugins.slint"),
        ui_path("ui/recovery.slint"),
        ui_path("ui/profiles.slint"),
        ui_path("ui/message.slint"),
        ui_path("ui/autofill.slint"),
        ui_path("ui/backup.slint"),
        ui_path("ui/blueprint/studio_main_bp.slint"),
        ui_path("ui/blueprint/tablet_bp.slint"),
        ui_path("ui/blueprint/fonts_bp.slint"),
        ui_path("ui/blueprint/touch_studio_bp.slint"),
        ui_path("ui/player.slint"),
        ui_path("ui/kit.slint")
    );
    // Android：精簡的 main.slint（只放 Android 用得到的；整份在 Android 發行建置讓 rustc 高峰超過測試環境的 8 GB）。PC 不受影響
    let android = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android");
    // Studio 的畫面與模組：桌面看 `studio` 功能（預設開），Android 看 `android-studio`。
    // `kt_studio_ui`＝main.slint 有 Studio 的元件；`kt_studio`＝Studio 的 Rust 模組也編（Windows 與 Android 的 Studio；Linux、macOS 只編畫面）
    let windows = std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows");
    let studio_feat = std::env::var_os("CARGO_FEATURE_STUDIO").is_some();
    let android_studio = std::env::var_os("CARGO_FEATURE_ANDROID_STUDIO").is_some();
    // 擴充外掛的執行環境（src/ext.rs）：Wasmtime 不支援 32 位元的 arm，那一種 Android 不帶（和 Cargo.toml 的條件相同）
    println!("cargo:rustc-check-cfg=cfg(kt_plugins)");
    if !(android && std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("arm")) {
        println!("cargo:rustc-cfg=kt_plugins");
    }
    // Slint 的 Android 後端有沒有「最後按下的手指在哪裡」（src/touch_down.rs；android/build.sh 套上改過的後端時才有）
    println!("cargo:rustc-check-cfg=cfg(kt_touch_down)");
    println!("cargo:rerun-if-env-changed=KARASTELLA_SLINT_ANDROID_PATCH");
    if android && std::env::var("KARASTELLA_SLINT_ANDROID_PATCH").is_ok_and(|p| !p.is_empty()) {
        println!("cargo:rustc-cfg=kt_touch_down");
    } else if android {
        println!(
            "cargo:warning=沒有經過 android/build.sh：用的是沒有修改過的 Slint 後端，手把、兩手打點與螢幕鍵盤的「完成」不完整"
        );
    }
    println!("cargo:rustc-check-cfg=cfg(kt_studio)");
    println!("cargo:rustc-check-cfg=cfg(kt_studio_ui)");
    if (android && android_studio) || (!android && studio_feat) {
        println!("cargo:rustc-cfg=kt_studio_ui");
    }
    if (android && android_studio) || (windows && studio_feat) {
        println!("cargo:rustc-cfg=kt_studio");
    }
    // Android 的 Studio（tablet-adaptation §9 A-2）：完整的 main.slint，拿掉出圖專用的藍圖（Bp*、TLyric、TSong、TStation），
    // 加上 Android 設定頁用的元件
    // 出圖專用的藍圖（Bp*、TLyric、TSong、TStation）：只在 `blueprint` 功能（ui-shots、藍圖試玩）時編進去
    // （Slint 產生的程式約 9% 是藍圖，一般建置不編）
    println!("cargo:rerun-if-env-changed=CARGO_FEATURE_BLUEPRINT");
    let strip_bp = |main: &str| -> String {
        let mut m: String = main
            .lines()
            .filter(|l| !(l.starts_with("import { Bp")))
            .map(|l| format!("{l}\n"))
            .collect();
        for gone in [
            " BpStudioMain, BpRow, BpUnit, BpBlock, BpErgoSettings, BpPasteTimes, BpPasteTimes65, BpChoice, BpNoMatch, BpLinks, BpLinkRow,",
            " BpTabLyrics, BpSongBrowser, BpSourceBrowser, BpPermissionCard, BpMessage, BpQuickTap, TLyric, TSong, TStation,",
            " BpFontLibrary, BpFontRow, BpReadingTable, BpReadingRow, BpCreditPlates, BpCredit,",
            " BpStampStudio, BpStampStates, BpTouchSelect, BpTouchTimeline,",
        ] {
            assert!(m.contains(gone), "完整的 main.slint 少了 {gone}");
            m = m.replace(gone, "");
        }
        m
    };
    let blueprint = std::env::var_os("CARGO_FEATURE_BLUEPRINT").is_some();
    let main = if android && std::env::var_os("CARGO_FEATURE_ANDROID_STUDIO").is_some() {
        strip_bp(&main).replace(
            "import { Tr } from \"tr.slint\";\n",
            &format!(
                "import {{ SettingsHost }} from \"{}\";\nimport {{ SettingsText, SRow, SField, SFolder, SSinger, STRow, SMenu, SMenus }} from \"{}\";\nimport {{ Tr }} from \"tr.slint\";\n",
                ui_path("ui/settings_host.slint"),
                ui_path("ui/settings.slint")
            ),
        )
        .replace(" Player, PSong, Kit, KStack, Tr }", " Player, PSong, Kit, KStack, SettingsHost, SettingsText, SRow, SField, SFolder, SSinger, STRow, SMenu, SMenus, Tr }")
    } else if android {
        format!(
            "import {{ LyricsView }} from \"{}\";
import {{ Player, PSong }} from \"{}\";
import {{ Kit, KStack }} from \"{}\";
import {{ StudioCalibrationDialog }} from \"{}\";
import {{ SettingsHost }} from \"{}\";
import {{ SettingsText, SRow, SField, SFolder, SSinger, STRow, SMenu, SMenus }} from \"{}\";
import {{ StudioRow, StudioUnit }} from \"studio.slint\";
import {{ Tr }} from \"tr.slint\";
export {{ LyricsView, Player, PSong, Kit, KStack, StudioCalibrationDialog, SettingsHost, SettingsText, SRow, SField, SFolder, SSinger, STRow, SMenu, SMenus, StudioRow, StudioUnit, Tr }}
",
            ui_path("ui/lyrics.slint"),
            ui_path("ui/player.slint"),
            ui_path("ui/kit.slint"),
            ui_path("ui/calibration.slint"),
            ui_path("ui/settings_host.slint"),
            ui_path("ui/settings.slint")
        )
    } else if !studio_feat {
        // 桌面歌詞單獨建置（`--no-default-features`）：拿掉 Studio 的元件，其餘照完整的那份（藍圖要 Studio，`blueprint` 功能一定帶 `studio`）
        desktop_without_studio(&strip_bp(&main))
    } else if blueprint {
        main
    } else {
        strip_bp(&main)
    };
    // 桌面帶 `app-next`（播放器畫面的測試）：嵌在主畫面裡的設定頁也要從 Rust 操作得到
    let main = if !android && std::env::var_os("CARGO_FEATURE_APP_NEXT").is_some() {
        let old = " Player, PSong, Kit, KStack, Tr }";
        assert!(main.contains(old), "main.slint 少了 {old}");
        main.replace(
            "import { Tr } from \"tr.slint\";\n",
            &format!(
                "import {{ SettingsHost }} from \"{}\";\nimport {{ Tr }} from \"tr.slint\";\n",
                ui_path("ui/settings_host.slint")
            ),
        )
        .replace(old, " Player, PSong, Kit, KStack, SettingsHost, Tr }")
    } else {
        main
    };
    write_generated(&out.join("main.slint"), &main);
    // Studio Rust 版的主視窗：選單列照指令表產生，嵌進 ui/studio.slint 的標記處
    let (menubar, ids) = studio_menubar();
    let studio =
        std::fs::read_to_string(manifest.join("ui/studio.slint")).expect("讀得到 ui/studio.slint");
    let mark = "    // @@選單列@@\n";
    // 右鍵選單（studio_context_data.rs，S1～S27）：每一區一個 ContextMenuArea 元件，嵌在「@@右鍵選單@@」標記
    println!("cargo:rerun-if-changed=src/studio_context_data.rs");
    let ctx_mark = "// @@右鍵選單@@\n";
    assert_eq!(
        studio.matches(mark).count(),
        1,
        "ui/studio.slint 要有一個選單列的標記"
    );
    write_generated(
        &out.join("studio.slint"),
        &studio
            .replace(mark, &menubar)
            .replace(ctx_mark, &studio_context_menus())
            // 自己的元件（kit.slint）也換成絕對路徑：產生到建置目錄後相對路徑找不到
            .replace(
                "from \"kit.slint\"",
                &format!(
                    "from \"{}\"",
                    manifest
                        .join("ui/kit.slint")
                        .to_string_lossy()
                        .replace('\\', "/")
                ),
            )
            // 預覽用桌面歌詞的 LyricsPane
            .replace(
                "from \"lyrics.slint\"",
                &format!(
                    "from \"{}\"",
                    manifest
                        .join("ui/lyrics.slint")
                        .to_string_lossy()
                        .replace('\\', "/")
                ),
            )
            // 右欄的驗證分頁
            .replace(
                "from \"validation.slint\"",
                &format!(
                    "from \"{}\"",
                    manifest
                        .join("ui/validation.slint")
                        .to_string_lossy()
                        .replace('\\', "/")
                ),
            )
            // 右欄的翻譯分頁
            .replace(
                "from \"pairpanel.slint\"",
                &format!(
                    "from \"{}\"",
                    manifest
                        .join("ui/pairpanel.slint")
                        .to_string_lossy()
                        .replace('\\', "/")
                ),
            )
            // 原始碼模式的編輯區
            .replace(
                "from \"sourceedit.slint\"",
                &format!(
                    "from \"{}\"",
                    manifest
                        .join("ui/sourceedit.slint")
                        .to_string_lossy()
                        .replace('\\', "/")
                ),
            )
            // 右欄的屬性分頁
            .replace(
                "from \"propspanel.slint\"",
                &format!(
                    "from \"{}\"",
                    manifest
                        .join("ui/propspanel.slint")
                        .to_string_lossy()
                        .replace('\\', "/")
                ),
            )
            // 右欄的讀音分頁
            .replace(
                "from \"readingpanel.slint\"",
                &format!(
                    "from \"{}\"",
                    manifest
                        .join("ui/readingpanel.slint")
                        .to_string_lossy()
                        .replace('\\', "/")
                ),
            )
            // 快速打點的畫面
            .replace(
                "from \"tapping.slint\"",
                &format!(
                    "from \"{}\"",
                    manifest
                        .join("ui/tapping.slint")
                        .to_string_lossy()
                        .replace('\\', "/")
                ),
            )
            // 觸控打點區與打點鈕
            .replace(
                "from \"stamp.slint\"",
                &format!(
                    "from \"{}\"",
                    manifest
                        .join("ui/stamp.slint")
                        .to_string_lossy()
                        .replace('\\', "/")
                ),
            )
            // 共用的文字框
            .replace(
                "from \"plainedit.slint\"",
                &format!(
                    "from \"{}\"",
                    manifest
                        .join("ui/plainedit.slint")
                        .to_string_lossy()
                        .replace('\\', "/")
                ),
            )
            // 右欄上半部的文字面板
            .replace(
                "from \"textpanel.slint\"",
                &format!(
                    "from \"{}\"",
                    manifest
                        .join("ui/textpanel.slint")
                        .to_string_lossy()
                        .replace('\\', "/")
                ),
            ),
    );
    write_generated(&out.join("studio_ids.rs"), &ids);

    // 2. 翻譯檔
    let tdir = out.join("translations");
    for (ts, lang) in LANGS {
        let path = i18n.join(ts);
        let text = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("讀不到翻譯檔 {}：{e}", path.display()));
        let found = parse_ts(&text);
        let mut po = String::from(
            "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"Plural-Forms: nplurals=1; plural=0;\\n\"\n\n",
        );
        // 選單列的指令（Studio Rust 版）跟在 TR_KEYS 後面；已經在 TR_KEYS 的不重複寫
        let studio = command_strings();
        let extra = studio.iter().filter(|k| !TR_KEYS.contains(k));
        for (ctx, comment, src) in TR_KEYS.iter().chain(extra) {
            let msg = found
                .iter()
                .find(|m| m.ctx == *ctx && m.comment == *comment && m.source == *src);
            if src.contains("%n")
                && let Some(one) = msg.and_then(|m| m.forms.first())
            {
                writeln!(
                    po,
                    "msgctxt \"{}\"\nmsgid \"{}\"\nmsgstr \"{}\"\n",
                    esc(&format!("{}|one", context(ctx, comment))),
                    esc(&tr_braces(src)),
                    esc(&tr_braces(one))
                )
                .expect("寫得進字串");
            }
            let Some(t) = msg.and_then(|m| m.translation.as_deref()) else {
                continue;
            };
            writeln!(
                po,
                "msgctxt \"{}\"\nmsgid \"{}\"\nmsgstr \"{}\"\n",
                esc(&context(ctx, comment)),
                esc(&tr_braces(src)),
                esc(&tr_braces(t))
            )
            .expect("寫得進字串");
            // Android 選單列的字（沒有助記符的那一份）
            if plain_menu() && (*ctx == "Menu" || (*ctx, *src) == CLEAR_RECENT) {
                let (c, title) = menu_title(ctx, comment, src);
                writeln!(
                    po,
                    "msgctxt \"{}\"\nmsgid \"{}\"\nmsgstr \"{}\"\n",
                    esc(&c),
                    esc(&tr_braces(&title)),
                    esc(&tr_braces(&menu_title(ctx, comment, t).1))
                )
                .expect("寫得進字串");
            }
        }
        let col = match *lang {
            "en" => 0,
            "ja" => 1,
            _ => 2,
        };
        for (ctx, src, en, ja, ko) in TR_EXTRA.iter().chain(TR_ANDROID) {
            let t = [en, ja, ko][col];
            writeln!(
                po,
                "msgctxt \"{}\"\nmsgid \"{}\"\nmsgstr \"{}\"\n",
                esc(ctx),
                esc(&tr_braces(src)),
                esc(&tr_braces(t))
            )
            .expect("寫得進字串");
            // 這兩張表裡的選單項目，Android 也要沒有助記符的那一份（少了就一直是繁中）
            if plain_menu()
                && let Some(id) = ctx.strip_prefix("Menu|")
            {
                let (c, title) = menu_title("Menu", id, src);
                writeln!(
                    po,
                    "msgctxt \"{}\"\nmsgid \"{}\"\nmsgstr \"{}\"\n",
                    esc(&c),
                    esc(&tr_braces(&title)),
                    esc(&tr_braces(&menu_title("Menu", id, t).1))
                )
                .expect("寫得進字串");
            }
        }
        for (ctx, src, _zh, en, ja, ko) in STD_WIDGET_TR {
            let t = [en, ja, ko][col];
            writeln!(po, "msgctxt \"{ctx}\"\nmsgid \"{src}\"\nmsgstr \"{t}\"\n")
                .expect("寫得進字串");
        }
        let dir = tdir.join(lang).join("LC_MESSAGES");
        std::fs::create_dir_all(&dir).expect("建得出翻譯資料夾");
        write_generated(&dir.join("karastella-ui-slint.po"), &po);
    }
    // 繁中：只有 Slint 內建元件的字（其他句子的原文就是繁中）
    {
        let mut po = String::from(
            "msgid \"\"\nmsgstr \"\"\n\"Content-Type: text/plain; charset=UTF-8\\n\"\n\"Language: zh_TW\\n\"\n\n",
        );
        for (ctx, src, zh, ..) in STD_WIDGET_TR {
            writeln!(po, "msgctxt \"{ctx}\"\nmsgid \"{src}\"\nmsgstr \"{zh}\"\n")
                .expect("寫得進字串");
        }
        let dir = tdir.join("zh_TW").join("LC_MESSAGES");
        std::fs::create_dir_all(&dir).expect("建得出翻譯資料夾");
        write_generated(&dir.join("karastella-ui-slint.po"), &po);
    }

    // 3. 編畫面
    // 元件外觀：Slint 內建的 Fluent（控制面板與之後的設定畫面）
    // 除錯版（含測試）多帶元素的識別資訊，畫面測試才找得到元件（測試後端的 ElementHandle 要它）；
    // 發行版（release）不帶
    let debug = std::env::var("PROFILE").as_deref() == Ok("debug");
    // 畫面檔裡的圖示只寫檔名（`@image-url("studio-small.svg")`），由這裡指定用哪一套（官方建置才是正式的圖示）
    let icons = manifest.join("../../assets/icons").join(winres::icon_set());
    println!("cargo:rerun-if-changed={}", icons.display());
    let config = slint_build::CompilerConfiguration::new()
        .with_include_paths(vec![icons])
        .with_style("fluent".into())
        // 語言版本 1.19：版面的固定尺寸、捲動區併入重複的版面、狀態保留預設值、綁定循環算錯誤。
        .with_edition((1, 19))
        .with_bundled_translations(&tdir)
        .with_debug_info(debug);
    slint_build::compile_with_config(out.join("main.slint"), config).expect("Slint 畫面編得過");
}

/// Studio Rust 版的指令表（src/studio_menus.rs 的型別；資料由 tools/gen_studio_menus.py 產生）。
#[allow(dead_code)]
mod studio_menus {
    #[derive(Clone, Copy)]
    pub enum Node {
        Item(&'static str, &'static str),
        Menu(Menu),
        Separator,
    }
    #[derive(Clone, Copy)]
    pub struct Menu {
        pub id: &'static str,
        pub text: &'static str,
        pub dynamic: bool,
        pub children: &'static [Node],
    }
    include!("src/studio_menus_data.rs");
    // 可勾選的指令（CHECKABLE）在快捷鍵表那個檔（由 apps/tests/test_rust_shortcuts.py 從 Qt 主視窗產生）
    #[derive(Clone, Copy)]
    pub enum Scope {
        Global,
        Surface,
        Text,
    }
    include!("src/studio_shortcuts_data.rs");
}

/// Rust 版選單上和 Qt 版不同的字（目錄 studio_menus_data.rs 和 Qt 版同源產生，不改它；譯文在 TR_EXTRA，情境「Menu|<ID>」）。
fn rust_label(id: &str, text: &'static str) -> &'static str {
    match id {
        "help.aboutQt" => "關於 Slint(&Q)",
        // Android 上是浮動歌詞（譯文在 TR_ANDROID）
        "tools.launchLyrics" if plain_menu() => "開啟浮動歌詞(&D)",
        // Android 打不開 App 的資料夾，改成分享
        "help.logs" if plain_menu() => "分享記錄檔…(&L)",
        _ => text,
    }
}

/// 選單列裡的指令（選單與項目，走訪順序），後面接只在右鍵出現的：（情境, 區分註記＝ID, 原文），翻譯和 TR_KEYS 同一套。
fn studio_strings() -> Vec<(&'static str, &'static str, &'static str)> {
    fn walk(
        nodes: &[studio_menus::Node],
        out: &mut Vec<(&'static str, &'static str, &'static str)>,
    ) {
        for n in nodes {
            match n {
                studio_menus::Node::Item(id, text) => out.push(("Menu", id, rust_label(id, text))),
                studio_menus::Node::Menu(m) => {
                    out.push(("Menu", m.id, m.text));
                    walk(m.children, out);
                }
                studio_menus::Node::Separator => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(studio_menus::MENUBAR, &mut out);
    out.extend(
        studio_menus::CONTEXT_ONLY
            .iter()
            .map(|&(id, text)| ("Menu", id, text)),
    );
    out
}

/// 要翻譯的指令名字：選單列與右鍵的，再接只有快捷鍵的（不在選單上，名字出現在鍵盤快捷鍵與說明的一覽）。
fn command_strings() -> Vec<(&'static str, &'static str, &'static str)> {
    let mut out = studio_strings();
    out.extend(
        studio_menus::KEYBOARD_ONLY
            .iter()
            .map(|&(id, text)| ("Menu", id, text)),
    );
    out
}

/// 動態子選單的 ID（走訪順序＝`StudioCommands.dynamic` 的索引；和 `studio_menus::dynamic_menus` 同一個順序）。
fn dynamic_menus() -> Vec<&'static str> {
    fn walk(nodes: &[studio_menus::Node], out: &mut Vec<&'static str>) {
        for n in nodes {
            if let studio_menus::Node::Menu(m) = n {
                if m.dynamic {
                    out.push(m.id);
                }
                walk(m.children, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(studio_menus::MENUBAR, &mut out);
    out
}

#[allow(dead_code)]
mod studio_context {
    // 和 src/studio_context.rs 的型別同一組（資料檔由 tools/gen_studio_context.py 產生；build 僅讀取結構）
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Cond {
        Always,
        KanaMisaligned,
        SegDiffers,
        Fillable,
        AudioMissing,
        LaneSimultaneous,
        LaneTranslation,
        LaneTrack,
        TrackSimultaneous,
        TrackTranslation,
        FieldWorkdir,
        FieldDevice,
        FieldDiagnostics,
        HasQuickFix,
        Reminder,
        Recognize,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct LocalMenu {
        pub id: &'static str,
        pub ctx: &'static str,
        pub text: &'static str,
        pub items: &'static [&'static str],
        pub dynamic: bool,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct LocalAction {
        pub id: &'static str,
        pub ctx: &'static str,
        pub text: &'static str,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum Item {
        Cmd(&'static str),
        Sub(&'static str),
        Local(LocalMenu),
        Action(LocalAction),
        Separator,
        TextStandard,
        DockToggles,
    }
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Entry(pub Cond, pub Item);
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct Area {
        pub id: &'static str,
        pub place: &'static str,
        pub entries: &'static [Entry],
    }
    include!("src/studio_context_data.rs");
}

/// 右鍵選單的每一區（Slint 元件 `StudioCtxS<n>`，`inherits ContextMenuArea`）：指令與子選單和選單列同一格
/// （同一個 `StudioCommands` 索引、同一段產生程式），區的條件 `StudioContext.cond[<Cond 的序號>]`（Always 不加）；
/// 分隔線照選單列的規則（前後都有出現的才畫）。內建文字選單（TextStandard）只在按在那一區的文字框上時出現
/// （`TextOps.target`；`ui/plainedit.slint`），按下送回那一個框。
fn studio_context_menus() -> String {
    use studio_context::{AREAS, Cond, Item};
    use studio_menus::Node;
    // 指令與子選單在選單列走訪順序裡的索引
    fn index(
        nodes: &[Node],
        next: &mut usize,
        out: &mut std::collections::HashMap<&'static str, (usize, Node)>,
    ) {
        for n in nodes {
            match n {
                Node::Item(id, _) => {
                    out.insert(id, (*next, *n));
                    *next += 1;
                }
                Node::Menu(m) => {
                    out.insert(m.id, (*next, *n));
                    *next += 1;
                    index(m.children, next, out);
                }
                Node::Separator => {}
            }
        }
    }
    let mut at = std::collections::HashMap::new();
    let mut next = 0;
    index(studio_menus::MENUBAR, &mut next, &mut at);
    // 只在右鍵出現的指令接在選單列後面（和 studio_ids 同一個順序）
    for &(id, text) in studio_menus::CONTEXT_ONLY {
        at.insert(id, (next, Node::Item(id, text)));
        next += 1;
    }
    let cond_no = |c: Cond| c as usize;
    let mut out = String::from(
        "// build.rs 照 src/studio_context_data.rs 產生的右鍵選單（S1～S27）；別手改。\n",
    );
    // 一個指令或子選單在右鍵選單裡的那一段（和選單列同一格；`level`＝縮排的層數）：（出現的條件, 產生的 Slint）
    let cell = |id: &str, level: usize| -> Option<(String, String)> {
        let &(i, node) = at.get(id)?;
        let mut probe = i;
        let shown = shown(&node, &mut probe).unwrap_or_else(|| "false".into());
        let mut next = i;
        let mut body = String::new();
        emit(&[node], &mut next, level, &mut body);
        // 右鍵選單的項目不能帶快捷鍵（Slint 1.18 只有選單列可以）：拿掉那一行；
        // 右鍵選單是 Slint 自己畫的、不認「&」助記符：標題經 StudioContext.label 轉成「(A)」
        let body: String = body
            .lines()
            .filter(|l| !l.trim_start().starts_with("shortcut: "))
            .map(|l| {
                let t = l.trim_start();
                if let Some(text) = t.strip_prefix("title: ").filter(|r| r.starts_with("@tr(")) {
                    let pad = &l[..l.len() - t.len()];
                    // 復原、重做的後面還接著要還原的動作：整段包進去
                    let text = text.trim_end_matches(';');
                    format!("{pad}title: StudioContext.label({text});\n")
                } else {
                    format!("{l}\n")
                }
            })
            .collect();
        Some((shown, body))
    };
    for area in AREAS {
        // 每一格：（出現的條件, 產生的 Slint）；分隔線另外算
        let mut cells: Vec<Option<(String, String)>> = Vec::new();
        for e in area.entries {
            let cond = if e.0 == Cond::Always {
                String::new()
            } else {
                format!("StudioContext.cond[{}] && ", cond_no(e.0))
            };
            match e.1 {
                Item::Cmd(id) | Item::Sub(id) => {
                    let Some((shown, body)) = cell(id, 2) else {
                        cells.push(None);
                        continue;
                    };
                    // 最外層的 `if <出現> :` 加上區的條件
                    let body = body.replacen("        if ", &format!("        if {cond}"), 1);
                    cells.push(Some((format!("{cond}{shown}"), body)));
                }
                // 只在右鍵出現、項目固定的子選單（例：S12 的「微調 ▸」）：裡面的項目和選單列同一格；
                // 任一項出現才出現。程式填內容的（dynamic）還沒做
                Item::Local(m) if !m.dynamic && !m.items.is_empty() => {
                    let kids: Vec<(String, String)> =
                        m.items.iter().filter_map(|id| cell(id, 3)).collect();
                    if kids.is_empty() {
                        cells.push(None);
                        continue;
                    }
                    let shown = kids
                        .iter()
                        .map(|(s, _)| format!("({s})"))
                        .collect::<Vec<_>>()
                        .join(" || ");
                    let mut body = format!(
                        "        if {cond}({shown}) : Menu {{\n            title: StudioContext.label(@tr(\"{}\" => \"{}\"));\n",
                        m.ctx, m.text
                    );
                    for (_, b) in &kids {
                        body.push_str(b);
                    }
                    body.push_str("        }\n");
                    cells.push(Some((format!("{cond}({shown})"), body)));
                }
                // 程式填內容的本區子選單（例：S14 的「快速修正 ▸」）：項目是 StudioContext.local-items（按右鍵時 Rust 填）；
                // 有項目才出現，按下＝local-item(子選單 ID, 第幾項)
                Item::Local(m) if m.dynamic => {
                    let shown =
                        "(StudioContext.local-items.length > 0 || StudioContext.local-sub-items.length > 0)"
                            .to_string();
                    // 裡面再一層（S14 的「移到軌 ▸」）：local-sub-items 有項目才出現
                    let body = format!(
                        "        if {cond}{shown} : Menu {{\n            title: StudioContext.label(@tr(\"{ctx}\" => \"{text}\"));\n            \
                         for it[i] in StudioContext.local-items : MenuItem {{\n                title: it.title;\n                enabled: it.enabled;\n                \
                         activated => {{ StudioContext.local-item(\"{id}\", i); }}\n            }}\n            \
                         if StudioContext.local-sub-items.length > 0 : Menu {{\n                title: StudioContext.local-sub-title;\n                \
                         for it[i] in StudioContext.local-sub-items : MenuItem {{\n                    title: it.title;\n                    enabled: it.enabled;\n                    \
                         activated => {{ StudioContext.local-sub-item(\"{id}\", i); }}\n                }}\n            }}\n        }}\n",
                        ctx = m.ctx,
                        text = m.text,
                        id = m.id
                    );
                    cells.push(Some((format!("{cond}{shown}"), body)));
                }
                // 只在右鍵出現的一個動作（例：S14 的「複製」）：按下＝local(動作 ID)
                Item::Action(a) => {
                    let body = format!(
                        "        if {cond}true : MenuItem {{\n            title: StudioContext.label(@tr(\"{ctx}\" => \"{text}\"));\n            \
                         activated => {{ StudioContext.local(\"{id}\"); }}\n        }}\n",
                        ctx = a.ctx,
                        text = a.text,
                        id = a.id
                    );
                    cells.push(Some((format!("{cond}true"), body)));
                }
                // 面板的開關（S19、S20；Qt 版 QMainWindow 預設的清單）：「檢視 ▸ 面板」裡的每一項直接排在這一層，
                // 和選單列同一格（勾選照面板開著沒）；任一項出現才出現
                Item::DockToggles => {
                    let mut kids: Vec<(String, String)> = match at.get("menu.view.panel") {
                        Some((_, Node::Menu(m))) => m
                            .children
                            .iter()
                            .filter_map(|n| match n {
                                Node::Item(id, _) => cell(id, 2),
                                _ => None,
                            })
                            .collect(),
                        _ => Vec::new(),
                    };
                    if kids.is_empty() {
                        cells.push(None);
                        continue;
                    }
                    // 傳輸控制列不是停靠面板，選單列沒有它的開關（Qt 預設的清單也是排在面板後面）
                    kids.push((
                        "true".to_string(),
                        "        MenuItem {\n            title: @tr(\"Transport\" => \"傳輸控制列\");\n            checkable: true;\n            \
                         checked: StudioTransport.shown;\n            activated => { StudioTransport.shown = !StudioTransport.shown; }\n        }\n"
                            .to_string(),
                    ));
                    let shown = kids
                        .iter()
                        .map(|(s, _)| format!("({s})"))
                        .collect::<Vec<_>>()
                        .join(" || ");
                    let body: String = kids.iter().map(|(_, b)| b.as_str()).collect();
                    cells.push(Some((shown, body)));
                }
                Item::Separator => cells.push(Some((String::new(), String::new()))),
                // 文字框的「復原、剪下…」（字和 Slint 內建的那一份同一組翻譯）
                Item::TextStandard => {
                    let shown = format!("TextOps.target == \"{}\"", area.id);
                    let mut body = String::new();
                    for (k, (text, enabled)) in [
                        ("Undo", "!TextOps.locked"),
                        ("Redo", "!TextOps.locked"),
                        ("Cut", "TextOps.selected && !TextOps.locked"),
                        ("Copy", "TextOps.selected"),
                        ("Paste", "!TextOps.locked"),
                        ("Select All", "TextOps.filled && !TextOps.locked"),
                    ]
                    .iter()
                    .enumerate()
                    {
                        if k == 2 {
                            writeln!(body, "        if {shown} : MenuSeparator {{}}")
                                .expect("寫得進字串");
                        }
                        writeln!(
                            body,
                            "        if {shown} : MenuItem {{\n            title: @tr(\"TextEditBase\" => \"{text}\");\n            \
                             enabled: {enabled};\n            activated => {{ TextOps.run({k}); }}\n        }}"
                        )
                        .expect("寫得進字串");
                    }
                    cells.push(Some((shown, body)));
                }
                Item::Local(_) => cells.push(None),
            }
        }
        let conds: Vec<Option<String>> = area
            .entries
            .iter()
            .zip(&cells)
            .map(|(e, c)| match (e.1, c) {
                (Item::Separator, _) => None,
                (_, Some((cond, _))) => Some(cond.clone()),
                _ => None,
            })
            .collect();
        writeln!(
            out,
            "// {}：{}\nexport component StudioCtx{} inherits ContextMenuArea {{",
            area.id,
            area.place,
            area.id.replace('-', "_")
        )
        .expect("寫得進字串");
        // 歌詞表的行與單位：觸控時最上面多一項「從這裡開始選」（tablet-adaptation §4；滑鼠照舊拖曳或按著 Shift 點）
        let pick = matches!(area.id, "S1" | "S2" | "S5" | "S23");
        const PICK: &str = "Kit.touch && !StudioTransport.tap-on";
        // 有任何一項出現才打開（全部還沒做或條件都不成立時，按右鍵不跳出空白選單）
        let any: Vec<String> = conds.iter().flatten().map(|c| format!("({c})")).collect();
        let any = if any.is_empty() {
            "false".to_string()
        } else {
            any.join(" || ")
        };
        let any = if pick {
            format!("({PICK}) || {any}")
        } else {
            any
        };
        writeln!(
            out,
            "    out property <bool> has-items: {any};\n    Menu {{"
        )
        .expect("寫得進字串");
        if pick {
            writeln!(
                out,
                "        if {PICK} : MenuItem {{\n            title: @tr(\"Table\" => \"從這裡開始選\");\n            \
                 activated => {{ StudioTable.pick-start(); }}\n        }}\n        if {PICK} : MenuSeparator {{}}"
            )
            .expect("寫得進字串");
        }
        for (k, (e, c)) in area.entries.iter().zip(&cells).enumerate() {
            match (e.1, c) {
                (Item::Separator, _) => {
                    let before: Vec<&String> = conds[..k].iter().flatten().collect();
                    // 下一條分隔線之前的那幾格
                    let next_sep = area.entries[k + 1..]
                        .iter()
                        .position(|x| matches!(x.1, Item::Separator))
                        .map_or(area.entries.len(), |p| k + 1 + p);
                    let after: Vec<&String> =
                        conds[k + 1..next_sep].iter().flatten().collect::<Vec<_>>();
                    if before.is_empty() || after.is_empty() {
                        continue;
                    }
                    let j = |v: Vec<&String>| {
                        v.iter()
                            .map(|s| format!("({s})"))
                            .collect::<Vec<_>>()
                            .join(" || ")
                    };
                    writeln!(
                        out,
                        "        if ({}) && ({}) : MenuSeparator {{}}",
                        j(before),
                        j(after)
                    )
                    .expect("寫得進字串");
                }
                (_, Some((_, body))) => out.push_str(body),
                _ => {}
            }
        }
        out.push_str("    }\n}\n");
    }
    out
}

// 程式填的項目接在第幾個固定項目後面的動態子選單（沒列的在最前面）：工作區＝內建三種之後
const DYNAMIC_AFTER: &[(&str, usize)] = &[("menu.view.workspace", 3)];

/// 選單的內容有多高（觸控的字級：一項 32 px、分隔線 10 px）；照項目最多的時候算。
fn menu_height(nodes: &[studio_menus::Node]) -> usize {
    nodes.iter().map(node_height).sum()
}
fn node_height(n: &studio_menus::Node) -> usize {
    match n {
        studio_menus::Node::Separator => 10,
        _ => 32,
    }
}
/// 上下的邊。
const MENU_EDGE: usize = 12;

/// 介面庫的選單不會捲，比畫面高的那幾項按不到。最矮的畫面（橫放的手機）放不下時，回第幾個起可以收進最後的「更多」；
/// 收不收照畫面：這一份自己的總高比 `StudioCommands.menu-room` 高才收。在分隔線換，前面留得太少時才切在中間。
fn short_split(nodes: &[studio_menus::Node], depth: usize) -> Option<usize> {
    // 最矮的手機橫放 360 px，「更多」自己佔一項
    const ROOM: usize = 350 - MENU_EDGE;
    let height = node_height;
    // 選單列本身（橫的）不算
    if depth <= 2 || menu_height(nodes) <= ROOM {
        return None;
    }
    let mut used = 32;
    let fit = nodes
        .iter()
        .position(|n| {
            used += height(n);
            used > ROOM
        })
        .unwrap_or(nodes.len());
    let line = nodes[..=fit]
        .iter()
        .rposition(|n| matches!(n, studio_menus::Node::Separator))
        .filter(|&k| k >= fit / 2);
    Some(line.unwrap_or(fit))
}

// 一格「出現」的條件：項目＝做好了；子選單＝底下有出現的（動態子選單照它自己的旗標，內容接功能時再加）
fn shown(n: &studio_menus::Node, next: &mut usize) -> Option<String> {
    match n {
        studio_menus::Node::Item(..) => {
            let i = *next;
            *next += 1;
            Some(format!("StudioCommands.shown[{i}]"))
        }
        studio_menus::Node::Menu(m) => {
            let i = *next;
            *next += 1;
            let kids: Vec<String> = m.children.iter().filter_map(|c| shown(c, next)).collect();
            Some(if m.dynamic || kids.is_empty() {
                format!("StudioCommands.shown[{i}]")
            } else {
                format!("({})", kids.join(" || "))
            })
        }
        studio_menus::Node::Separator => None,
    }
}
fn emit(nodes: &[studio_menus::Node], next: &mut usize, depth: usize, out: &mut String) {
    let pad = "    ".repeat(depth);
    let split = short_split(nodes, depth);
    let tall = menu_height(nodes) + MENU_EDGE;
    let mut tail = *next;
    // 先算每一格出現的條件（索引照走訪順序，所以另外數一次）
    let mut probe = *next;
    let conds: Vec<Option<String>> = nodes.iter().map(|n| shown(n, &mut probe)).collect();
    for (k, n) in nodes.iter().enumerate() {
        if split == Some(k) {
            tail = *next;
        }
        // 放不下的畫面上收進「更多」的，這裡不出現
        let g = if split.is_some_and(|x| k >= x) {
            format!("StudioCommands.menu-room >= {tall}px && ")
        } else {
            String::new()
        };
        match n {
            studio_menus::Node::Item(id, text) if studio_menus::CHECKABLE.contains(id) => {
                let i = *next;
                *next += 1;
                writeln!(
                    out,
                    "{pad}if {g}StudioCommands.shown[{i}] : MenuItem {{\n{pad}    title: @tr(\"{}\" => \"{}\");\n{pad}    enabled: StudioCommands.enabled[{i}];\n{pad}    shortcut: StudioCommands.shortcuts[{i}];\n{pad}    checkable: true;\n{pad}    property <bool> want: StudioCommands.checked[{i}];\n{pad}    checked: self.want;\n{pad}    changed want => {{ self.checked = self.want; }}\n{pad}    activated => {{ StudioCommands.activated({i}); self.checked = self.want; }}\n{pad}}}",
                    esc(&menu_title("Menu", id, rust_label(id, text)).0),
                    esc(&tr_braces(&menu_title("Menu", id, rust_label(id, text)).1))
                )
                .expect("寫得進字串");
            }
            studio_menus::Node::Item(id, text) => {
                let i = *next;
                *next += 1;
                // 復原、重做後面接步驟的名稱；字裡的產品名稱執行時才代入（官方與非官方建置不同）
                let tail = match *id {
                    "edit.undo" => " + StudioCommands.undo-name",
                    "edit.redo" => " + StudioCommands.redo-name",
                    _ if text.contains("{studio}") => {
                        ".replace-all(\"{studio}\", StudioCommands.studio-name)"
                    }
                    _ => {
                        assert!(!text.contains('{'), "選單的字有沒處理的佔位：{id}");
                        ""
                    }
                };
                writeln!(
                    out,
                    "{pad}if {g}StudioCommands.shown[{i}] : MenuItem {{\n{pad}    title: @tr(\"{}\" => \"{}\"){tail};\n{pad}    enabled: StudioCommands.enabled[{i}];\n{pad}    shortcut: StudioCommands.shortcuts[{i}];\n{pad}    activated => {{ StudioCommands.activated({i}); }}\n{pad}}}",
                    esc(&menu_title("Menu", id, rust_label(id, text)).0),
                    esc(&tr_braces(&menu_title("Menu", id, rust_label(id, text)).1))
                )
                .expect("寫得進字串");
            }
            studio_menus::Node::Menu(m) => {
                let cond = conds[k].clone().expect("子選單有條件");
                *next += 1;
                writeln!(
                    out,
                    "{pad}if {g}({cond}) : Menu {{\n{pad}    title: @tr(\"{}\" => \"{}\");",
                    esc(&menu_title("Menu", m.id, m.text).0),
                    esc(&tr_braces(&menu_title("Menu", m.id, m.text).1))
                )
                .expect("寫得進字串");
                // 動態子選單：程式填的項目在前（照 StudioCommands.dynamic 的第 d 個），固定項目在後、中間一條分隔線；
                // DYNAMIC_AFTER 的是接在前幾個固定項目後面
                let after = DYNAMIC_AFTER
                    .iter()
                    .find(|x| x.0 == m.id)
                    .map_or(0, |x| x.1);
                emit(&m.children[..after], next, depth + 1, out);
                if m.dynamic {
                    let d = dynamic_menus()
                        .iter()
                        .position(|x| *x == m.id)
                        .expect("動態子選單在清單裡");
                    writeln!(
                        out,
                        "{pad}    for item[j] in StudioCommands.dynamic[{d}] : MenuItem {{\n{pad}        title: item.title;\n{pad}        enabled: item.enabled;\n{pad}        checkable: item.checkable;\n{pad}        property <bool> want: item.checked;\n{pad}        checked: self.want;\n{pad}        changed want => {{ self.checked = self.want; }}\n{pad}        activated => {{ StudioCommands.dynamic-activated({d}, j); self.checked = self.want; }}\n{pad}    }}"
                    )
                    .expect("寫得進字串");
                    // 最近開啟：清單之後是「清除清單」（送第「清單長度」項；studio_recent::Recent::pick）
                    if m.id == "menu.file.recent" {
                        let (c, title) = menu_title(CLEAR_RECENT.0, "", CLEAR_RECENT.1);
                        writeln!(
                            out,
                            "{pad}    MenuSeparator {{}}\n{pad}    MenuItem {{\n{pad}        title: @tr(\"{c}\" => \"{title}\");\n{pad}        enabled: StudioCommands.dynamic[{d}].length > 0 && StudioCommands.dynamic[{d}][0].enabled;\n{pad}        activated => {{ StudioCommands.dynamic-activated({d}, StudioCommands.dynamic[{d}].length); }}\n{pad}    }}"
                        )
                        .expect("寫得進字串");
                    }
                    let mut probe = *next;
                    let fixed: Vec<String> = m.children[after..]
                        .iter()
                        .filter_map(|c| shown(c, &mut probe))
                        .collect();
                    if after > 0 {
                        // 前面已經有固定項目：分隔線照後面有沒有東西
                        writeln!(
                            out,
                            "{pad}    if {} : MenuSeparator {{}}",
                            fixed.join(" || ")
                        )
                        .expect("寫得進字串");
                    } else if !fixed.is_empty() {
                        writeln!(
                            out,
                            "{pad}    if StudioCommands.dynamic[{d}].length > 0 && ({}) : MenuSeparator {{}}",
                            fixed.join(" || ")
                        )
                        .expect("寫得進字串");
                    }
                }
                emit(&m.children[after..], next, depth + 1, out);
                writeln!(out, "{pad}}}").expect("寫得進字串");
            }
            studio_menus::Node::Separator => {
                // 前面有出現的、而且到下一條分隔線之前也有出現的，才畫（不會有開頭、結尾或連續兩條）
                let before: Vec<&String> = conds[..k].iter().flatten().collect();
                let after: Vec<&String> = conds[k + 1..]
                    .iter()
                    .take_while(|c| c.is_some())
                    .flatten()
                    .collect();
                if before.is_empty() || after.is_empty() {
                    continue;
                }
                let j = |v: Vec<&String>| {
                    v.iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(" || ")
                };
                writeln!(
                    out,
                    "{pad}if {g}({}) && ({}) : MenuSeparator {{}}",
                    j(before),
                    j(after)
                )
                .expect("寫得進字串");
            }
        }
    }
    if let Some(x) = split {
        let any: Vec<&str> = conds[x..].iter().flatten().map(String::as_str).collect();
        writeln!(
            out,
            "{pad}if StudioCommands.menu-room < {tall}px && ({}) : Menu {{\n{pad}    title: @tr(\"Tapping\" => \"更多\");",
            any.join(" || ")
        )
        .expect("寫得進字串");
        // 同一批指令再寫一次：索引從後半段的第一個起算，寫完要停在同一個地方
        emit(&nodes[x..], &mut tail, depth + 1, out);
        assert_eq!(tail, *next, "「更多」裡的指令和原本的對得上");
        writeln!(out, "{pad}}}").expect("寫得進字串");
    }
}

/// 最近開啟的「清除清單」（選單列裡唯一不在指令表的字）。
const CLEAR_RECENT: (&str, &str) = ("Recent", "清除清單(&C)");

/// Android 的選單列由 Slint 自己畫：助記符會照原樣寫成「檔案(&F)」，也沒有 Alt 可按，所以拿掉。Windows 由系統畫，照留。
fn plain_menu() -> bool {
    std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("android")
}

/// 選單列一格的（翻譯情境, 字）。拿掉助記符時（「檔案(&F)」→「檔案」、「&File」→「File」；「&&」是一個「&」）用另一個情境：
/// Rust 端查的字串表照舊用有助記符的那一份。
fn menu_title(ctx: &str, id: &str, s: &str) -> (String, String) {
    if !plain_menu() {
        return (context(ctx, id), s.to_string());
    }
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while let Some(&c) = cs.get(i) {
        match cs[i..] {
            ['(', '&', _, ')', ..] => i += 4,
            // 「&J  First Line」：字母另外寫在最前面（英文的字裡找不到不重複的字母時）
            ['&', _, ' ', ' ', ..] if i == 0 => i += 4,
            ['&', '&', ..] => {
                out.push('&');
                i += 2;
            }
            ['&', ..] => i += 1,
            _ => {
                out.push(c);
                i += 1;
            }
        }
    }
    (context(&format!("{ctx}Bar"), id), out)
}

/// Studio 的選單列（Slint）與 ID 表（Rust）。索引照 [`studio_strings`] 的順序。
fn studio_menubar() -> (String, String) {
    // 快速打點蓋住整個畫面時收起來
    let mut slint = String::from("    MenuBar {\n        visible: !StudioQuick.on;\n");
    let mut next = 0;
    emit(studio_menus::MENUBAR, &mut next, 2, &mut slint);
    slint.push_str("    }\n");
    let mut ids = String::from(
        "// build.rs 照指令表產生；別手改。\n/// 選單列裡的指令 ID，後面接只在右鍵出現的（順序＝`StudioCommands` 的索引）。\npub const STUDIO_IDS: &[&str] = &[\n",
    );
    for (_, id, _) in studio_strings() {
        writeln!(ids, "    \"{}\",", esc(id)).expect("寫得進字串");
    }
    ids.push_str("];\n");
    assert_eq!(
        next + studio_menus::CONTEXT_ONLY.len(),
        studio_strings().len(),
        "索引數和指令數一致"
    );
    (slint, ids)
}

/// Slint 的翻譯情境：Qt 的情境，有區分註記時接在「|」後面（同一句在同一個情境有不同翻譯時分得開）。
fn context(ctx: &str, comment: &str) -> String {
    if comment.is_empty() {
        ctx.to_string()
    } else {
        format!("{ctx}|{comment}")
    }
}

/// Slint 字串與 gettext 共用的跳脫。
/// Slint 的 `@tr` 是格式字串：只有 `{}`、`{0}`…是參數，其他的大括號（例「{title}」）要寫成 `{{`、`}}`，
/// 畫面上才會照原樣顯示；原文與譯文都要照這個規則（gettext 的 msgid 就是格式字串本身）。
fn tr_braces(s: &str) -> String {
    let cs: Vec<char> = s.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < cs.len() {
        match cs[i] {
            '{' => {
                // 數字參數（或空的 {}）照留
                let end = cs[i + 1..]
                    .iter()
                    .position(|c| *c == '}')
                    .map(|k| i + 1 + k);
                match end {
                    Some(e) if cs[i + 1..e].iter().all(char::is_ascii_digit) => {
                        out.extend(&cs[i..=e]);
                        i = e + 1;
                        continue;
                    }
                    _ => out.push_str("{{"),
                }
            }
            '}' => out.push_str("}}"),
            c => out.push(c),
        }
        i += 1;
    }
    out
}

fn esc(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
}

struct Msg {
    ctx: String,
    comment: String,
    source: String,
    /// None＝沒翻完（`type="unfinished"`、`vanished`、`obsolete`）或空的
    translation: Option<String>,
    /// 複數句的每一形（Qt 的 numerusform；不是複數句時空的）
    forms: Vec<String>,
}

/// 讀 Qt 的 .ts（只取 context／message／source／comment／translation；不用 XML 的套件）。
/// 代碼的句子表：（鍵, [繁中, 日文, 英文, 韓文] 各自的每一形）。鍵照繁中那一份；沒翻的語言是空的。
fn codes_tr(i18n: &std::path::Path, langs: &[&str; 4]) -> String {
    let per: Vec<Vec<Msg>> = langs
        .iter()
        .map(|ts| {
            let path = i18n.join(ts);
            parse_ts(
                &std::fs::read_to_string(&path)
                    .unwrap_or_else(|e| panic!("讀不到 {}：{e}", path.display())),
            )
            .into_iter()
            .filter(|m| m.ctx == "Codes")
            .collect()
        })
        .collect();
    let mut s = String::from(
        "// build.rs 從 apps/i18n/codes_<語言>.ts 產生；別手改。\n#[rustfmt::skip]\nstatic CODES_TR: &[(&str, [&[&str]; 4])] = &[\n",
    );
    for m in &per[0] {
        let forms = |lang: &Vec<Msg>| -> String {
            let found = lang.iter().find(|x| x.source == m.source);
            let list: Vec<String> = match found {
                Some(x) if !x.forms.is_empty() => x.forms.clone(),
                Some(x) => x.translation.clone().into_iter().collect(),
                None => Vec::new(),
            };
            format!(
                "&[{}]",
                list.iter()
                    .map(|f| format!("\"{}\"", esc(f)))
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        };
        writeln!(
            s,
            "    (\"{}\", [{}, {}, {}, {}]),",
            esc(&m.source),
            forms(&per[0]),
            forms(&per[1]),
            forms(&per[2]),
            forms(&per[3])
        )
        .expect("寫得進字串");
    }
    s.push_str("];\n");
    s
}

fn parse_ts(text: &str) -> Vec<Msg> {
    let mut out = Vec::new();
    for ctx_block in text.split("<context>").skip(1) {
        let name = between(ctx_block, "<name>", "</name>")
            .map(unxml)
            .unwrap_or_default();
        for m in ctx_block.split("<message").skip(1) {
            let Some(source) = between(m, "<source>", "</source>").map(unxml) else {
                continue;
            };
            let comment = between(m, "<comment>", "</comment>")
                .map(unxml)
                .unwrap_or_default();
            let translation = m.find("<translation").and_then(|i| {
                let rest = &m[i..];
                let open_end = rest.find('>')?;
                let open = &rest[..open_end];
                if open.ends_with('/')
                    || open.contains("unfinished")
                    || open.contains("vanished")
                    || open.contains("obsolete")
                {
                    return None;
                }
                let body = &rest[open_end + 1..];
                Some(body[..body.find("</translation>")?].to_string())
            });
            // 複數句（numerus="yes"）：每一形一個 <numerusform>
            let forms: Vec<String> = translation
                .as_deref()
                .map(|b| {
                    b.split("<numerusform>")
                        .skip(1)
                        .filter_map(|f| f.find("</numerusform>").map(|j| unxml(&f[..j])))
                        .collect()
                })
                .unwrap_or_default();
            let translation = if forms.is_empty() {
                translation.map(|b| unxml(&b)).filter(|t| !t.is_empty())
            } else {
                forms.last().cloned().filter(|t| !t.is_empty())
            };
            out.push(Msg {
                ctx: name.clone(),
                comment,
                source,
                translation,
                forms,
            });
        }
    }
    out
}

fn between<'a>(s: &'a str, a: &str, b: &str) -> Option<&'a str> {
    let i = s.find(a)? + a.len();
    let j = s[i..].find(b)? + i;
    Some(&s[i..j])
}

fn unxml(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        let Some(j) = tail.find(';') else {
            out.push_str(tail);
            return out;
        };
        let ent = &tail[1..j];
        let ch = match ent {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            _ => ent
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
                .or_else(|| ent.strip_prefix('#').and_then(|d| d.parse().ok()))
                .and_then(char::from_u32),
        };
        match ch {
            Some(c) => out.push(c),
            None => out.push_str(&tail[..=j]),
        }
        rest = &tail[j + 1..];
    }
    out.push_str(rest);
    out
}

/// 桌面歌詞單獨建置用的 main.slint：拿掉 `import { Studio…` 那幾行，`export` 只留剩下的元件。
fn desktop_without_studio(main: &str) -> String {
    let mut kept = Vec::new();
    let mut out = String::new();
    for l in main.lines() {
        if l.starts_with("export {") {
            continue;
        }
        // 留下桌面歌詞也用的：校正對話框（設定頁的延遲校正）與歌詞表的兩個結構（和 Android 精簡版同一組）
        if l.starts_with("import { StudioWindow,") {
            out.push_str("import { StudioRow, StudioUnit } from \"studio.slint\";\n");
            kept.extend(["StudioRow".to_owned(), "StudioUnit".to_owned()]);
            continue;
        }
        // 說明視窗：桌面歌詞「關於」的授權與第三方聲明、隱私說明也用（PV-492）
        if l.starts_with("import { Studio")
            && !l.starts_with("import { StudioCalibrationDialog }")
            && !l.starts_with("import { StudioHelpWindow,")
        {
            continue;
        }
        if let Some(rest) = l.strip_prefix("import { ") {
            let names = rest.split(" }").next().expect("import 的名稱清單");
            kept.extend(names.split(", ").map(str::to_owned));
        }
        out.push_str(l);
        out.push('\n');
    }
    assert!(
        kept.iter().any(|n| n == "LyricsView"),
        "完整的 main.slint 要有 LyricsView"
    );
    let _ = writeln!(out, "export {{ {} }}", kept.join(", "));
    out
}
