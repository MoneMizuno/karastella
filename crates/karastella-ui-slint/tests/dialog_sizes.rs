//! 每個對話框在電腦上打開時的大小：要看得到東西、要放得下內容（視窗照 `layout_info` 的建議值開，後端照最小值不讓它更小）。
//! 直接操作元件的測試量不出這件事：沒有自己寫高度的對話框打開只剩一條細縫時，它們照樣會過。
//! 用測試後端，不開視窗。
#![cfg(all(windows, kt_studio))]

use slint::ComponentHandle;
use slint::private_unstable_api::re_exports::{ItemTreeRc, ItemTreeVTable, Orientation, VRc};

/// 打開時的（寬, 高）與內容最少要的（寬, 高）。高度照那個寬量：會換行的字，高和寬有關（後端也是這樣量）。
fn sizes(tree: &ItemTreeRc, win: &slint::Window) -> ((f32, f32), (f32, f32)) {
    let of = |o| VRc::borrow_pin(tree).as_ref().layout_info(o);
    let h = of(Orientation::Horizontal);
    let w = h.preferred_bounded();
    win.set_size(slint::LogicalSize::new(w, 100.0));
    let v = of(Orientation::Vertical);
    ((w, v.preferred_bounded()), (h.min, v.min))
}

macro_rules! dialogs {
    ($($t:ident),* $(,)?) => {
        const NAMES: &[&str] = &[$(stringify!($t)),*];
        fn all() -> Vec<(&'static str, (f32, f32), (f32, f32))> {
            vec![$({
                let d = karastella_ui_slint::$t::new().expect(stringify!($t));
                let rc: VRc<ItemTreeVTable, _> = d.clone_strong().into();
                let (open, least) = sizes(&VRc::into_dyn(rc), d.window());
                (stringify!($t), open, least)
            }),*]
        }
    };
}

dialogs!(
    ChooseLyrics,
    ControlPanel,
    FontLibraryDialog,
    Notice,
    SettingsWindow,
    StudioAboutWindow,
    StudioAlignDialog,
    StudioAutofillIntro,
    StudioBatchDialog,
    StudioCalibrationDialog,
    StudioCrossReadingDialog,
    StudioExportDialog,
    StudioFindDialog,
    StudioGotoDialog,
    StudioHelpWindow,
    StudioImpactDialog,
    StudioKanaLineDialog,
    StudioLicensesWindow,
    StudioLinksDialog,
    StudioMessage,
    StudioMetaDialog,
    StudioNameDialog,
    StudioOffsetDialog,
    StudioOptionsDialog,
    StudioPairDialog,
    StudioPasteNoMatch,
    StudioPasteTimesDialog,
    StudioPluginsDialog,
    StudioProfilesDialog,
    StudioReadingPairDialog,
    StudioReadingTableDialog,
    StudioRecogDialog,
    StudioRecoveryDialog,
    StudioReopenDialog,
    StudioRolesDialog,
    StudioRubyDialog,
    StudioShortcutsDialog,
    StudioSingerEditDialog,
    StudioSingersDialog,
    StudioSourceAsk,
    StudioSpeedDialog,
    StudioSplitDialog,
    StudioTextPanel,
    StudioTrackDeleteDialog,
    StudioTrackDialog,
    StudioTransformDialog,
    StudioValidationPanel,
    StudioWorkspaceManage,
);

/// `ui/` 裡繼承 `KDialog` 的元件都在上面的清單裡：新的對話框忘了列，就不會有人量它。
#[test]
#[allow(clippy::disallowed_methods)] // 測試讀自己的原始檔
fn every_dialog_is_listed() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/ui");
    let mut found = Vec::new();
    for f in std::fs::read_dir(dir).expect("ui 資料夾") {
        let p = f.expect("讀得到").path();
        if p.extension().is_none_or(|e| e != "slint") {
            continue;
        }
        let text = std::fs::read_to_string(&p).expect("讀得到");
        for l in text.lines() {
            if let Some(name) = l
                .strip_prefix("export component ")
                .and_then(|r| r.strip_suffix(" inherits KDialog {"))
            {
                found.push(name.to_string());
            }
        }
    }
    found.sort();
    assert!(found.len() > 40, "{found:?}");
    let missing: Vec<&String> = found
        .iter()
        .filter(|n| !NAMES.contains(&n.as_str()))
        .collect();
    assert!(missing.is_empty(), "沒有量到的對話框：{missing:?}");
}

#[test]
fn every_dialog_opens_large_enough_for_its_content() {
    i_slint_backend_testing::init_no_event_loop();
    let mut bad = Vec::new();
    for (name, (w, h), (nw, nh)) in all() {
        println!("{name}：打開 {w:.0}×{h:.0}，內容至少 {nw:.0}×{nh:.0}");
        if w < 200.0 || h < 60.0 || w + 0.5 < nw || h + 0.5 < nh {
            bad.push(format!(
                "{name}：打開 {w:.0}×{h:.0}，內容至少 {nw:.0}×{nh:.0}"
            ));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
