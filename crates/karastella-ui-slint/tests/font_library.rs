//! 字型管理庫（src/fontlibrary.rs、src/fontlibrary_dialog.rs；docs/design/font-library.md §3）：載入、停用、改用、額外資料夾、
//! 加入字型，執行中就生效。管理庫是整個行程共用的，所以只有一個測試。
#![cfg(windows)]
#![allow(clippy::disallowed_methods, clippy::unwrap_used)]

use std::path::Path;

use karastella_core::sandbox::ConfigDir;
use karastella_core::settings::{Layer, store};
use karastella_ui_slint::{fontlibrary, fontlibrary_dialog, installed_families};

/// 最小的 TrueType 字型（只有一個空的字；家族名稱＝`family`）。
fn font(family: &str) -> Vec<u8> {
    fn be(v: &[u16]) -> Vec<u8> {
        v.iter().flat_map(|x| x.to_be_bytes()).collect()
    }
    let mut head = be(&[1, 0, 1, 0, 0, 0, 0x5F0F, 0x3CF5, 0, 1000]);
    head.resize(54, 0);
    let mut hhea = be(&[1, 0, 800, 0xFF38, 0, 1000]);
    hhea.resize(34, 0);
    hhea.extend(be(&[1]));
    let cmap = be(&[
        0, 1, 3, 1, 0, 12, 4, 24, 0, 2, 2, 0, 0, 0xFFFF, 0, 0xFFFF, 1, 0,
    ]);
    let text = be(&family.encode_utf16().collect::<Vec<_>>());
    let mut name = be(&[
        0,
        1,
        18,
        3,
        1,
        0x409,
        1,
        u16::try_from(text.len()).unwrap(),
        0,
    ]);
    name.extend(text);
    let tables = [
        (b"cmap", cmap),
        (b"head", head),
        (b"hhea", hhea),
        (b"maxp", be(&[0, 0x5000, 1])),
        (b"name", name),
    ];
    let mut out = be(&[1, 0, 5, 0, 0, 0]);
    let mut at = 12 + 16 * tables.len();
    let mut body = Vec::new();
    for (tag, data) in tables {
        out.extend(tag);
        out.extend([0; 4]);
        out.extend(u32::try_from(at).unwrap().to_be_bytes());
        out.extend(u32::try_from(data.len()).unwrap().to_be_bytes());
        at += data.len().next_multiple_of(4);
        body.extend(&data);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    out.extend(body);
    out
}

#[test]
fn choices_take_effect_while_running() {
    i_slint_backend_testing::init_no_event_loop();
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("font-library");
    let _ = std::fs::remove_dir_all(&root);
    let (config, program, extra) = (root.join("config"), root.join("program"), root.join("more"));
    for d in [&config.join("fonts"), &program, &extra] {
        std::fs::create_dir_all(d).unwrap();
    }
    let (a, b, c) = ("KT Test Alpha", "KT Test Beta", "KT Test Gamma");
    std::fs::write(config.join("fonts/a.ttf"), font(a)).unwrap();
    std::fs::write(program.join("a.ttf"), font(a)).unwrap();
    std::fs::write(program.join("b.ttf"), font(b)).unwrap();
    std::fs::write(extra.join("c.ttf"), font(c)).unwrap();
    std::fs::write(extra.join("bad.ttf"), b"junk").unwrap();
    let cfg = ConfigDir::open(&config, true).unwrap();
    let has = |f: &str| installed_families().contains(f);

    // 使用者的先載入；程式附的只載入字型包裡的，其他的列在管理庫、選到才載入
    let got = fontlibrary::start(Some(&config), Some(program), None);
    assert_eq!(got, [a]);
    assert!(has(a) && !has(b));

    // 系統字型平常在背景讀；測試沒有事件迴圈，先讀好
    fontlibrary::read_system()();
    let dir = config.clone();
    let d = fontlibrary_dialog::new(fontlibrary_dialog::Host {
        dir: config.clone(),
        layer: Box::new(Layer::default),
        changed: Box::new(|| {}),
    })
    .unwrap();
    d.dlg.set_query("kt test".into());
    d.fill();
    let row = |f: &str, s: &str, st: &str| (f.to_string(), s.to_string(), st.to_string());
    assert_eq!(
        d.listed(),
        [
            row(a, "user", ""),
            row(a, "program", "已被「您的資料夾」覆蓋"),
            row(b, "program", ""),
        ]
    );
    assert!(d.select(b, "program") && has(b), "預覽選到的才載入");

    // 改用程式附的那一份
    assert!(d.select(a, "program") && d.dlg.get_can_prefer());
    d.prefer();
    assert_eq!(d.listed()[0], row(a, "user", "已被「程式附的」覆蓋"));
    let saved = || String::from_utf8(cfg.read("karastella.toml", 1 << 20).unwrap()).unwrap();
    assert!(saved().contains("program"), "{}", saved());

    // 停用：選單與字型表都不再有它；再按一次恢復
    assert!(d.select(a, "program"));
    d.toggle();
    assert!(!has(a));
    assert!(d.listed()[..2].iter().all(|r| r.2 == "已停用"));
    d.toggle();
    assert!(has(a) && !store::load(&cfg).layer.values.is_empty());

    // 額外資料夾：馬上載入；壞檔列出來、不影響別的；移除之後就沒有了（檔案不動）
    d.add_dir(&extra);
    assert!(has(c));
    d.dlg.set_query("".into());
    d.fill();
    assert!(
        d.listed()
            .contains(&row("bad.ttf", "extra", "無法讀取（略過）"))
    );
    d.remove_dir();
    assert!(!has(c) && extra.join("c.ttf").is_file());

    // 目前樣式包附的也列（來源寫「樣式包」）；換掉之後就不列
    let of_skin = |d: &fontlibrary_dialog::Dialog| d.listed().iter().any(|r| r.1 == "skin");
    assert!(!of_skin(&d));
    fontlibrary::set_skin(vec!["KT Test Skin".into()]);
    d.refresh();
    assert!(d.listed().contains(&row("KT Test Skin", "skin", "")));
    fontlibrary::set_skin(Vec::new());
    d.refresh();
    assert!(!of_skin(&d));

    // 和系統同名的：改用系統的那一份之後，畫得出來的是系統的（不是空殼）
    let sys = "Arial";
    if has(sys) {
        let glyphs = || {
            let mut c = slint::fontique_012::shared_collection();
            let f = c.family_by_name(sys).unwrap();
            f.fonts().len()
        };
        let before = glyphs();
        std::fs::write(config.join("fonts/sys.ttf"), font(sys)).unwrap();
        fontlibrary::start(Some(&config), Some(root.join("program")), None);
        assert_eq!(glyphs(), 1);
        d.refresh();
        assert!(d.select(sys, "system") && d.dlg.get_can_prefer());
        d.prefer();
        assert!(has(sys) && glyphs() >= before, "{} < {before}", glyphs());
        std::fs::remove_file(config.join("fonts/sys.ttf")).unwrap();
    }

    // 加入字型：複製進使用者字型資料夾；不是字型的不收、說原因
    d.add_files(&[extra.join("c.ttf"), extra.join("bad.ttf")]);
    assert!(dir.join("fonts/c.ttf").is_file() && !dir.join("fonts/bad.ttf").exists());
    let note = d.dlg.get_note();
    assert!(note.contains("bad.ttf") && note.contains('1'), "{note}");

    // 畫面換了執行緒（Android 關掉 App 再打開：行程還在、字型集合是新的）：全部重新登記，不能以為登記過了
    let program = root.join("program");
    let (got, found) = std::thread::spawn(move || {
        i_slint_backend_testing::init_no_event_loop();
        let got = fontlibrary::start(Some(&config), Some(program), None);
        let mut set = slint::fontique_012::shared_collection();
        (got, set.family_by_name("KT Test Alpha").is_some())
    })
    .join()
    .unwrap();
    assert!(found && got.iter().any(|f| f == a), "{got:?}");
}
