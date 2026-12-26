#![allow(
    clippy::unwrap_used,
    clippy::disallowed_methods,
    clippy::disallowed_types
)]

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Write as _};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use proptest::prelude::*;
use serde_json::{Value as Json, json};

use super::*;
use crate::project::{autosave, container};
use crate::settings::files::{self, RecordKind};

/// 一個假的 App 資料夾：設定、存好的歌詞、自動存檔…都在裡面（和手機版的排法一樣）。
struct App {
    dir: PathBuf,
    config: ConfigDir,
    files: Sandbox,
    saved: Sandbox,
}

impl App {
    fn new(name: &str) -> App {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/test-backup")
            .join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("saved")).unwrap();
        App {
            config: ConfigDir::open(&dir, false).unwrap(),
            files: Sandbox::open(&dir, &Default::default()).unwrap(),
            saved: Sandbox::open(&dir.join("saved"), &Default::default()).unwrap(),
            dir,
        }
    }

    fn places(&self) -> Places<'_> {
        let at = |dir| {
            Some(Place {
                sandbox: &self.files,
                dir,
            })
        };
        Places {
            config: &self.config,
            lyrics: at("saved"),
            studio: at("saved/autosave"),
            tap: at("autosave"),
            playlists: at("playlists"),
            skins: Some(&self.saved),
        }
    }

    fn put(&self, name: &str, data: impl AsRef<[u8]>) {
        let p = self.dir.join(name);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, data).unwrap();
    }

    fn text(&self, name: &str) -> String {
        std::fs::read_to_string(self.dir.join(name)).unwrap_or_else(|e| panic!("{name}：{e}"))
    }

    /// 全部的檔（鎖檔與還原的紀錄不算）。
    fn snapshot(&self) -> BTreeMap<String, Vec<u8>> {
        fn go(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    go(root, &p, out);
                } else {
                    let rel = p.strip_prefix(root).unwrap().to_string_lossy();
                    let rel = rel.replace('\\', "/");
                    if !rel.ends_with(".lock") && !rel.starts_with("restore/") {
                        out.insert(rel, std::fs::read(&p).unwrap());
                    }
                }
            }
        }
        let mut out = BTreeMap::new();
        go(&self.dir, &self.dir, &mut out);
        out
    }

    fn backup(&self) -> Vec<u8> {
        self.backup_of(&all())
    }

    fn backup_of(&self, select: &BTreeSet<Item>) -> Vec<u8> {
        let c = collect(&self.places(), Vec::new(), &["xyz".into()]);
        let mut out = Cursor::new(Vec::new());
        write(&mut out, &c, select, &app(), day(1), &mut |_, _| true).unwrap();
        out.into_inner()
    }

    fn restore(&self, bytes: &[u8]) -> Result<Restored, Error> {
        self.restore_on(bytes, &app())
    }

    fn restore_on(&self, bytes: &[u8], here: &AppInfo) -> Result<Restored, Error> {
        let mut b = opened(bytes)?;
        on(here, |h| {
            restore(&mut b, &self.places(), h, &all(), day(9), &mut |_, _| true)
        })
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }
}

fn all() -> BTreeSet<Item> {
    Item::ALL.into_iter().collect()
}

fn app() -> AppInfo {
    AppInfo {
        version: "0.1.0".into(),
        platform: "android".into(),
        device: "Tablet A".into(),
    }
}

/// 還原到的這一台（[`app`] 同一台）。
fn on<R>(app: &AppInfo, f: impl FnOnce(&AppInfo) -> R) -> R {
    f(app)
}

/// 2000-01-01 起第幾天。
fn day(n: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(946_684_800 + (n - 1) * 86_400)
}

fn opened(bytes: &[u8]) -> Result<Opened<Cursor<Vec<u8>>>, Error> {
    open(
        Cursor::new(bytes.to_vec()),
        Limits::default(),
        &mut |_, _| true,
    )
}

fn project(id: &str, note: &str) -> Vec<u8> {
    let info = autosave::AutosaveInfo {
        session_id: id.into(),
        origin: autosave::Origin::None,
        saved_at: "2000-01-01T00:00:00Z".into(),
    };
    let c = container::Container {
        project_json: serde_json::to_vec(&json!({
            "format": "karastella-project", "format_version": 1, "note": note,
            "work": { "autosave": info.to_value() },
        }))
        .unwrap(),
        ..Default::default()
    };
    container::write(&c, &container::Limits::default()).unwrap()
}

fn record(sha: &str, used_at: &str, value: &str) -> Json {
    json!({ "key": { "sha256": sha }, "value": { "v": value }, "used_at": used_at })
}

fn records(list: &[Json]) -> String {
    json!({ "records_version": 1, "entries": list }).to_string()
}

fn reading(surface: &str, reading: &str, songs: u32, last: &str) -> Json {
    json!({ "surface": surface, "reading": reading, "how": "added", "songs": songs, "recent": [], "last": last })
}

fn readings(list: &[Json]) -> String {
    json!({ "version": 1, "entries": list }).to_string()
}

fn skin(name: &str) -> String {
    format!("[skin]\nformat = 1\nname = \"{name}\"\n")
}

const TREE: &str =
    "content://com.android.externalstorage.documents/tree/AB12-CD34%3AMusic%2FMy%20Lyrics";

/// 每一項都有內容的 App。
fn full(name: &str) -> App {
    let a = App::new(name);
    a.put(
        "karastella.toml",
        format!("settings_version = 1\n\n[overlay]\nfont_scale = 120\nandroid_lyrics_tree = [\"{TREE}\"]\n"),
    );
    a.put("state/ui.json", r#"{"ui_version":1,"recent":["x.lrc"]}"#);
    a.put(
        "records/player.json",
        json!({ "items": ["/no/such/one.mp3", "/no/such/two.mp3"], "current": 1, "folders": [TREE] })
            .to_string(),
    );
    a.put("saved/一.lrc", "[00:01.00]一");
    a.put("saved/album/二.lrc", "[00:02.00]二");
    a.put("saved/song.kstproj", project(&"ab".repeat(16), "saved"));
    a.put("saved/song.mp3", "music");
    a.put("saved/plugin.xyz", "外掛的格式");
    a.put("saved/報告.docx", "自己的文件");
    a.put("saved/logs/studio.log", "log");
    a.put(
        &format!("saved/autosave/{}.kstproj", "cd".repeat(16)),
        project(&"cd".repeat(16), "unsaved"),
    );
    a.put("autosave/打點.lrc", "[00:03.00]三");
    a.put(
        "records/lyrics.json",
        records(&[record("aa", "2000-01-01T00:00:00Z", "one")]),
    );
    a.put(
        "records/audio.json",
        json!({ "records_version": 1, "entries": [
            { "key": { "path": "/no/such/one.mp3" }, "value": { "cjk": "ja" }, "used_at": "2000-01-01T00:00:00Z" },
        ] })
        .to_string(),
    );
    a.put("playlists/清單.m3u8", "#EXTM3U\n../music/a.mp3\n");
    a.put(
        "dictionary/readings.json",
        readings(&[reading("今日", "きょう", 2, "2000-01-01T00:00:00Z")]),
    );
    a.put("dictionary/ipadic/big.dat", "bundled");
    a.put("saved/skins/mine/skin.toml", skin("我的"));
    a
}

fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in entries {
        z.start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(data).unwrap();
    }
    z.finish().unwrap().into_inner()
}

/// 自己做一份備份檔：（項目, 名稱, 內容）。
fn made(files: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut items: BTreeMap<&str, Vec<Json>> = BTreeMap::new();
    for (item, name, data) in files {
        items
            .entry(item)
            .or_default()
            .push(json!({ "name": name, "bytes": data.len(), "sha256": sha256(data) }));
    }
    let doc = json!({
        "format": FORMAT, "format_version": 1, "created_at": "2000-01-05T00:00:00Z",
        "app": { "version": "0.1.0", "platform": "android", "device": "Tablet A" },
        "items": items.iter().map(|(id, f)| json!({ "id": id, "files": f })).collect::<Vec<_>>(),
    })
    .to_string();
    let mut list: Vec<(&str, &[u8])> = files.iter().map(|(_, n, d)| (*n, *d)).collect();
    list.push((MANIFEST, doc.as_bytes()));
    zip_of(&list)
}

#[test]
fn everything_comes_back_on_a_fresh_install() {
    let a = full("full");
    let c = collect(&a.places(), Vec::new(), &["xyz".into()]);
    let count = |i| c.counted(i).count;
    assert_eq!(
        Item::ALL.map(count),
        [3, 4, 2, 2, 1, 1, 1, 0],
        "{:?}",
        c.skipped
    );
    // 授權網址只留名稱
    assert_eq!(c.folders, ["My Lyrics"]);
    let bytes = a.backup();
    for part in ["AB12-CD34", "content:"] {
        for i in 0..zip::ZipArchive::new(Cursor::new(&bytes[..])).unwrap().len() {
            let mut z = zip::ZipArchive::new(Cursor::new(&bytes[..])).unwrap();
            let mut text = Vec::new();
            std::io::copy(&mut z.by_index(i).unwrap(), &mut text).unwrap();
            assert!(!String::from_utf8_lossy(&text).contains(part), "{part}");
        }
    }

    let b = App::new("fresh");
    let empty = b.snapshot();
    let done = b.restore(&bytes).unwrap();
    assert_eq!(done.plan.items[&Item::Lyrics].added, 4);
    assert_eq!(done.plan.items[&Item::Records].missing, 1);
    assert_eq!(done.plan.items[&Item::Settings].missing, 2);
    assert_eq!(done.plan.items[&Item::Playlists].missing, 1);
    for same in [
        "saved/一.lrc",
        "saved/album/二.lrc",
        "saved/song.kstproj",
        "autosave/打點.lrc",
        "playlists/清單.m3u8",
        "saved/skins/mine/skin.toml",
    ] {
        assert_eq!(b.snapshot()[same], a.snapshot()[same], "{same}");
    }
    assert!(b.text("karastella.toml").contains("font_scale = 120"));
    assert!(!b.text("karastella.toml").contains("android_lyrics_tree"));
    assert!(b.text("records/player.json").contains("two.mp3"));
    assert!(b.text("state/ui.json").contains("x.lrc"));
    // 音樂、記錄檔、內附的辭典、自己的文件不放
    assert!(!b.dir.join("saved/報告.docx").exists());
    assert!(!b.dir.join("saved/song.mp3").exists());
    assert!(!b.dir.join("saved/logs").exists());
    assert!(!b.dir.join("dictionary/ipadic").exists());

    // 再備份一次：內容相同
    let again = opened(&b.backup()).unwrap();
    let first = opened(&bytes).unwrap();
    let names = |o: &Opened<Cursor<Vec<u8>>>| -> Vec<String> {
        o.manifest
            .items
            .values()
            .flatten()
            .map(|f| f.name.clone())
            .collect()
    };
    assert_eq!(names(&again), names(&first));

    // 再還原一次：沒有東西要放
    assert_eq!(b.restore(&bytes), Err(Error::Nothing));
    // 復原：回到剛安裝好的樣子
    assert_eq!(undo(&b.places()), Ok(0));
    assert_eq!(b.snapshot(), empty);
    // 還原時新建的資料夾也不留（設定資料夾自己的那幾個不算）
    for dir in [
        "saved/album",
        "saved/autosave",
        "saved/skins",
        "autosave",
        "playlists",
    ] {
        assert!(!b.dir.join(dir).exists(), "{dir}");
    }
    assert!(b.dir.join("saved").is_dir());
    assert_eq!(undo(&b.places()), Err(Error::Nothing));
}

#[test]
fn nothing_that_is_already_there_is_lost() {
    let a = full("src");
    let bytes = a.backup();
    let b = App::new("dst");
    b.put(
        "karastella.toml",
        "settings_version = 1\n\n[overlay]\nandroid_lyrics_tree = [\"content://here\"]\n",
    );
    b.put("saved/一.lrc", "[00:09.00]別的");
    b.put("saved/album/二.lrc", "[00:02.00]二");
    b.put(
        &format!("saved/autosave/{}.kstproj", "cd".repeat(16)),
        project(&"cd".repeat(16), "other"),
    );
    b.put("playlists/清單.m3u8", "#EXTM3U\n");
    b.put("saved/skins/mine/skin.toml", skin("別的"));
    b.put(
        "records/lyrics.json",
        records(&[
            record("aa", "2000-01-02T00:00:00Z", "newer"),
            record("bb", "2000-01-01T00:00:00Z", "mine"),
        ]),
    );
    b.put(
        "records/player.json",
        json!({ "items": ["/mine.mp3"], "folders": ["content://mine"] }).to_string(),
    );
    b.put(
        "dictionary/readings.json",
        readings(&[
            reading("今日", "きょう", 1, "2000-01-03T00:00:00Z"),
            reading("明日", "あした", 1, "2000-01-01T00:00:00Z"),
        ]),
    );
    let before = b.snapshot();
    let mut o = opened(&bytes).unwrap();
    let p = on(&app(), |h| {
        plan(&mut o, &b.places(), h, &all(), &mut |_, _| true)
    })
    .unwrap();
    assert_eq!(b.snapshot(), before, "看會怎麼做時不寫檔");
    let lyrics = p.items[&Item::Lyrics];
    assert_eq!((lyrics.added, lyrics.same, lyrics.renamed), (3, 1, 1));
    assert_eq!(p.items[&Item::Unsaved].renamed, 1);
    assert_eq!(p.items[&Item::Skins].renamed, 1);

    assert_eq!(b.restore(&bytes).unwrap().plan, p);
    assert_eq!(b.text("saved/一.lrc"), "[00:09.00]別的");
    assert_eq!(b.text("saved/一 (2000-01-01).lrc"), "[00:01.00]一");
    assert_eq!(b.text("playlists/清單.m3u8"), "#EXTM3U\n");
    assert!(b.dir.join("playlists/清單 (2000-01-01).m3u8").is_file());
    assert!(
        b.text("saved/skins/mine (2000-01-01)/skin.toml")
            .contains("我的")
    );
    // 還沒存的專案：換一個代號，檔名和內容一致
    let ids: Vec<String> = std::fs::read_dir(b.dir.join("saved/autosave"))
        .unwrap()
        .flatten()
        .map(|e| {
            let bytes = std::fs::read(e.path()).unwrap();
            let id = autosave::peek(&bytes, &container::Limits::default())
                .unwrap()
                .unwrap()
                .session_id;
            assert_eq!(e.file_name().to_string_lossy(), autosave::file_name(&id));
            id
        })
        .collect();
    assert_eq!(ids.len(), 2);
    // 記住的設定：同一筆留較新的，各自有的都在
    let r = files::load_records(&b.config, RecordKind::Lyrics);
    let v = |k: &str| {
        let key = json!({ "sha256": k }).as_object().unwrap().clone();
        r.get(&key).unwrap().value["v"].clone()
    };
    assert_eq!((v("aa"), v("bb")), (json!("newer"), json!("mine")));
    // 讀音：用在較多首的那一筆，最後一次取較新的
    let t = crate::autoread::table::load(&b.config);
    let e = t.lookup("今日")[0];
    assert_eq!((e.songs, e.last.as_str()), (2, "2000-01-03T00:00:00Z"));
    assert_eq!(t.entries.len(), 2);
    // 正在聽的清單留著；這台裝置上的授權留著
    assert!(b.text("records/player.json").contains("/mine.mp3"));
    assert!(b.text("karastella.toml").contains("content://here"));
    assert!(b.text("karastella.toml").contains("font_scale = 120"));

    assert_eq!(undo(&b.places()), Ok(0));
    assert_eq!(b.snapshot(), before);
}

#[test]
fn undo_keeps_files_changed_since() {
    let a = full("undo-src");
    let b = App::new("undo-dst");
    b.restore(&a.backup()).unwrap();
    b.put("saved/一.lrc", "[00:01.00]改過");
    b.put("saved/skins/mine/LICENSE.txt", "加的");
    assert_eq!(undo(&b.places()), Ok(2));
    assert_eq!(b.text("saved/一.lrc"), "[00:01.00]改過");
    assert!(b.dir.join("saved/skins/mine/skin.toml").is_file());
    assert!(!b.dir.join("saved/album/二.lrc").exists());
}

/// 全新安裝：按過「開始使用」、做過備份都不算有內容；那兩個紀錄是這一台自己的，不跟著備份走。
#[test]
fn a_new_install_still_gets_the_interface_state() {
    let a = App::new("ui-src");
    a.put(
        "state/ui.json",
        r#"{"ui_version":1,"recent":["x.lrc"],"started":true,"backup":{"at":1,"bytes":2}}"#,
    );
    let bytes = a.backup();
    let b = App::new("ui-dst");
    b.put(
        "state/ui.json",
        r#"{"ui_version":1,"started":true,"backup":{"at":9,"bytes":9}}"#,
    );
    b.restore(&bytes).unwrap();
    let now: Json = serde_json::from_str(&b.text("state/ui.json")).unwrap();
    assert_eq!(now["recent"], json!(["x.lrc"]));
    assert_eq!(now["backup"]["at"], 9);
    // 開過設定、已經記了別的：這台沒有的還是補上，有的不動
    let d = App::new("ui-some");
    d.put("state/ui.json", r#"{"ui_version":1,"settings_open":["a"]}"#);
    d.restore(&bytes).unwrap();
    let now: Json = serde_json::from_str(&d.text("state/ui.json")).unwrap();
    assert_eq!(
        (&now["recent"], &now["settings_open"]),
        (&json!(["x.lrc"]), &json!(["a"]))
    );
    // 已經有自己的內容就不換
    let c = App::new("ui-own");
    c.put("state/ui.json", r#"{"ui_version":1,"recent":["mine.lrc"]}"#);
    assert_eq!(c.restore(&bytes), Err(Error::Nothing));
}

/// 換裝置：延遲校正留這台的、請使用者重做；換了作業系統時路徑也留這台的。工作資料夾、輸出裝置一律留這台的。
#[test]
fn settings_of_this_device_stay() {
    let a = App::new("device-src");
    let work = a.dir.join("work");
    std::fs::create_dir_all(&work).unwrap();
    let path = work.to_string_lossy().replace('\\', "/");
    a.put(
        "karastella.toml",
        format!(
            "settings_version = 1\n\n[general]\nworkdir = \"{path}\"\nui_language = \"ja\"\n\n[audio]\noutput_device = \"theirs\"\n\n[audio.calibration]\nspeaker = 80\n\n[discovery]\nlyric_folders = [\"/from\"]\n"
        ),
    );
    let bytes = a.backup();
    let mine = "settings_version = 1\n\n[audio.calibration]\nspeaker = 20\n\n[discovery]\nlyric_folders = [\"/mine\"]\n";
    let run = |name: &str, here: &AppInfo| {
        let b = App::new(name);
        b.put("karastella.toml", mine);
        let done = b.restore_on(&bytes, here).unwrap();
        let text = b.text("karastella.toml");
        assert!(text.contains("ja"), "其他設定照備份的：{text}");
        assert!(
            !text.contains("workdir") && !text.contains("theirs"),
            "{text}"
        );
        assert_eq!(done.plan.workdir.as_ref(), Some(&path), "列出來");
        (done.plan.recalibrate, text)
    };
    // 同一台：全部照備份的
    let (again, text) = run("device-same", &app());
    assert!(!again && text.contains("speaker = 80") && text.contains("/from"));
    // 同平台的另一台：校正留著、路徑照備份的
    let other = AppInfo {
        device: "Phone B".into(),
        ..app()
    };
    let (again, text) = run("device-other", &other);
    assert!(
        again
            && text.contains("speaker = 20")
            && !text.contains("speaker = 80")
            && text.contains("/from")
    );
    // 沒寫型號的當作不同
    let unknown = AppInfo {
        device: String::new(),
        ..app()
    };
    assert!(run("device-unknown", &unknown).0);
    // 別的作業系統：路徑也留著
    let pc = AppInfo {
        platform: "windows".into(),
        ..app()
    };
    let (_, text) = run("device-pc", &pc);
    assert!(text.contains("/mine") && !text.contains("/from"));
    // 這台有設定工作資料夾：備份沒有寫、或寫著別的，都留這台的（原本就有的歌詞才看得到）
    for (name, from) in [
        ("device-none", "settings_version = 1\n".to_string()),
        ("device-other-dir", a.text("karastella.toml")),
    ] {
        let src = App::new(&format!("{name}-src"));
        src.put("karastella.toml", from);
        let b = App::new(name);
        b.put(
            "karastella.toml",
            "settings_version = 1\n\n[general]\nworkdir = \"/this/one\"\nui_language = \"en\"\n",
        );
        b.restore(&src.backup()).unwrap();
        assert!(b.text("karastella.toml").contains("/this/one"), "{name}");
    }
}

/// 這台裝置上放不了的檔不會讓找名稱的迴圈停不下來，也不擋住其他的。
#[test]
fn files_that_cannot_be_placed_are_listed() {
    let bytes = made(&[
        ("lyrics", "lyrics/folder/a.lrc", b"a"),
        ("lyrics", "lyrics/folder/deep/b.lrc", b"b"),
        ("lyrics", "lyrics/ok.lrc", b"ok"),
        (
            "records",
            "records/lyrics.json",
            records(&[record("aa", "2000-01-01T00:00:00Z", "one")]).as_bytes(),
        ),
        (
            "records",
            "records/encoding.json",
            records(&[record("aa", "2000-01-01T00:00:00Z", "one")]).as_bytes(),
        ),
        (
            "readings",
            "readings/readings.json",
            readings(&[reading("今日", "きょう", 2, "2000-01-01T00:00:00Z")]).as_bytes(),
        ),
    ]);
    let b = App::new("blocked-places");
    b.put("saved/folder", "這裡是一個檔");
    b.put("records/lyrics.json", "= 毀損");
    b.put(
        "records/encoding.json",
        r#"{"records_version":9,"entries":[]}"#,
    );
    b.put("dictionary/readings.json", "= 毀損");
    let before = b.snapshot();
    let p = b.restore(&bytes).unwrap().plan;
    assert_eq!(
        p.blocked,
        [
            "lyrics/folder/a.lrc",
            "lyrics/folder/deep/b.lrc",
            "records/lyrics.json",
            "records/encoding.json",
            "readings/readings.json"
        ]
    );
    assert_eq!(p.items[&Item::Lyrics].blocked, 2);
    let mut after = b.snapshot();
    assert_eq!(after.remove("saved/ok.lrc").unwrap(), b"ok");
    assert_eq!(after, before, "這台的都沒有動");
}

/// 名稱決定之後才冒出來的同名檔：不蓋掉，退回，也不刪它（就算內容剛好相同）。
#[test]
fn a_file_that_appears_meanwhile_is_not_overwritten() {
    let bytes = full("appear-src").backup();
    for content in ["剛存的", "[00:03.00]三"] {
        let b = App::new("appear");
        let mut o = opened(&bytes).unwrap();
        let r = on(&app(), |h| {
            restore(&mut o, &b.places(), h, &all(), day(9), &mut |done, _| {
                // 已經開始放之後才冒出來
                if done > 0 && !b.dir.join("autosave/打點.lrc").exists() {
                    b.put("autosave/打點.lrc", content);
                }
                true
            })
        });
        assert_eq!(r, Err(Error::Appeared("打點.lrc".into())));
        let left = b.snapshot();
        assert_eq!(left.keys().collect::<Vec<_>>(), ["autosave/打點.lrc"]);
        assert_eq!(left["autosave/打點.lrc"], content.as_bytes());
    }
}

/// 當時的資料夾開不了（記憶卡拔掉了）：設定照樣退回，檔案留著、說有幾個。
#[test]
fn settings_go_back_even_when_a_folder_is_gone() {
    let b = App::new("gone");
    b.put("karastella.toml", "settings_version = 1\n");
    b.restore(&full("gone-src").backup()).unwrap();
    let text = b.text("restore/journal.json");
    b.put(
        "restore/journal.json",
        text.replace("\"done\"", "\"running\""),
    );
    let mut p = b.places();
    p.lyrics = None;
    p.tap = None;
    assert_eq!(recover(&p), Ok(Some(5)));
    assert_eq!(b.text("karastella.toml"), "settings_version = 1\n");
    assert_eq!(recover(&p), Ok(None));
}

#[test]
fn names_that_do_not_work_everywhere_are_changed_and_listed() {
    for (name, safe) in [
        ("歌.lrc", "歌.lrc"),
        ("誰? \"我\".lrc", "誰？ ＂我＂.lrc"),
        ("a:b*c<d>e|f\\g", "a：b＊c＜d＞e｜f＼g"),
        ("CON.lrc", "_CON.lrc"),
        ("a~1.lrc", "a～1.lrc"),
        ("end.", "end._"),
        ("end ", "end _"),
        ("e\u{301}.lrc", "\u{e9}.lrc"),
        ("a\tb", "a_b"),
    ] {
        assert_eq!(safe_name(name), safe);
        assert_eq!(safe_name(safe), safe, "再換一次不變");
    }
    let long = "歌".repeat(200) + ".lrc";
    let s = safe_name(&long);
    assert!(s.len() <= 240 && s.ends_with(".lrc") && safe_name(&s) == s);
    // 別人做的備份檔裡有寫不進去的名稱：還原時換掉，不會整個失敗
    let a = App::new("names");
    let r = a
        .restore(&made(&[("lyrics", "lyrics/b~1.lrc", b"x")]))
        .unwrap();
    assert_eq!(a.text("saved/b～1.lrc"), "x");
    assert_eq!(r.plan.items[&Item::Lyrics].added, 1);
    // 清單記著原本的檔名：還原之後列出來
    let mut o = opened(&made(&[("lyrics", "lyrics/誰？.lrc", b"y")])).unwrap();
    let list = &mut o.items.get_mut(&Item::Lyrics).unwrap().files;
    list[0].original = Some("誰?.lrc".into());
    let p = on(&app(), |h| {
        plan(&mut o, &a.places(), h, &all(), &mut |_, _| true)
    })
    .unwrap();
    assert_eq!(p.names, [("誰?.lrc".to_string(), "誰？.lrc".to_string())]);
}

/// 每一步停下來都要回到原來的樣子；被整個關掉的（來不及退回）由下次啟動退回。
#[test]
fn stopping_anywhere_puts_everything_back() {
    let bytes = full("stop-src").backup();
    let b = App::new("stop-dst");
    b.put("karastella.toml", "settings_version = 1\n");
    b.put("saved/一.lrc", "原本");
    let before = b.snapshot();
    // 最後寫「完成」時失敗：當場退回
    super::restore::FAIL_DONE.with(|f| f.set(true));
    assert_eq!(b.restore(&bytes), Err(Error::Nothing));
    assert_eq!(b.snapshot(), before);
    assert_eq!(journal(&b.config), None);
    for stop in 0.. {
        let mut o = opened(&bytes).unwrap();
        let mut n = 0;
        let r = on(&app(), |h| {
            restore(&mut o, &b.places(), h, &all(), day(9), &mut |_, _| {
                n += 1;
                n <= stop
            })
        });
        if r.is_ok() {
            assert!(stop > 8, "走過很多步：{stop}");
            break;
        }
        assert_eq!(r, Err(Error::Canceled));
        assert_eq!(b.snapshot(), before, "停在第 {stop} 步");
        assert_eq!(journal(&b.config), None);
    }
    // 做完之後把紀錄改回「進行中」＝做到最後一步時被關掉
    let text = b.text("restore/journal.json");
    b.put(
        "restore/journal.json",
        text.replace("\"done\"", "\"running\""),
    );
    // 其中一個還沒放上去
    std::fs::remove_file(b.dir.join("autosave/打點.lrc")).unwrap();
    assert_eq!(recover(&b.places()), Ok(Some(0)));
    assert_eq!(b.snapshot(), before);
    assert_eq!(recover(&b.places()), Ok(None));
}

/// 剛重裝時放播放清單的資料夾還沒有：清單裡 `../` 開頭的歌照樣找得到。
#[test]
fn songs_beside_a_missing_playlist_folder_are_found() {
    let b = App::new("list-fresh");
    b.put("music/a.mp3", "x");
    let list = b"#EXTM3U\n../music/a.mp3\n../music/gone.mp3\n";
    let mut o = opened(&made(&[("playlists", "playlists/p.m3u8", list)])).unwrap();
    let p = on(&app(), |h| {
        plan(&mut o, &b.places(), h, &all(), &mut |_, _| true)
    })
    .unwrap();
    assert_eq!(p.items[&Item::Playlists].missing, 1);
}

/// 復原做到一半被關掉：下次啟動接著做完。
#[test]
fn an_interrupted_undo_is_finished_later() {
    let b = App::new("undo-half");
    b.put("karastella.toml", "settings_version = 1\n");
    let before = b.snapshot();
    b.restore(&full("undo-half-src").backup()).unwrap();
    // 設定的複本讀不到：做到最後才失敗
    let copy = b.dir.join("restore/karastella.toml");
    let kept = std::fs::read(&copy).unwrap();
    std::fs::remove_file(&copy).unwrap();
    assert!(undo(&b.places()).is_err());
    assert!(!journal(&b.config).unwrap().done);
    std::fs::write(&copy, kept).unwrap();
    assert_eq!(recover(&b.places()), Ok(Some(0)));
    assert_eq!(b.snapshot(), before);
}

/// 備份檔可能是別人給的：網路上的路徑連「在不在」都不問，也不換上。
#[test]
fn network_paths_in_a_backup_are_never_touched() {
    for (p, yes) in [
        (r"\\host\share\a.mp3", true),
        ("//host/share/a.mp3", true),
        (r"\/host/share", true),
        (r" \\host\share", true),
        (r"\\?\UNC\host\share", true),
        (r"\\.\pipe\x", true),
        (r"\??\UNC\host\share", true),
        ("/storage/a.mp3", false),
        (r"C:\a.mp3", false),
        ("../a.mp3", false),
    ] {
        assert_eq!(remote(p), yes, "{p}");
    }
    let toml = r#"settings_version = 1

[general]
workdir = '\\host\work'
ui_language = "ja"

[discovery]
lyric_folders = ['\\host\lyrics', '//mine/lyrics', '/near', { path = '\\host\more', recursive = true }, { path = '//mine/too', recursive = false }]

[plugins]
search_paths = ['/theirs/plugins', '\\host\plugins']
"#;
    let audio = json!({ "records_version": 1, "entries": [
        { "key": { "path": r"\\host\music\a.mp3" }, "value": { "cjk": "ja" }, "used_at": "2000-01-01T00:00:00Z" },
        { "key": { "path": "/near/b.mp3" }, "value": { "cjk": "ja" }, "used_at": "2000-01-01T00:00:00Z" },
    ] })
    .to_string();
    let player = json!({ "items": [r"\\?\UNC\host\music\a.mp3", "//host/b.mp3", "/near/c.mp3"] })
        .to_string();
    let list = "#EXTM3U\n\\\\host\\music\\a.mp3\n  //host/b.mp3\nnear/c.mp3\n";
    let bytes = made(&[
        ("settings", "settings/karastella.toml", toml.as_bytes()),
        ("settings", "settings/player.json", player.as_bytes()),
        ("records", "records/audio.json", audio.as_bytes()),
        ("playlists", "playlists/p.m3u8", list.as_bytes()),
    ]);
    let b = App::new("remote");
    b.put(
        "karastella.toml",
        "settings_version = 1\n\n[discovery]\nlyric_folders = ['//mine/lyrics', { path = '//mine/too', recursive = true }]\n\n[plugins]\nsearch_paths = ['/my/plugins']\n",
    );
    let asked = |f: &mut dyn FnMut()| {
        super::restore::ASKED.with(|a| a.borrow_mut().clear());
        f();
        super::restore::ASKED.with(|a| a.borrow().clone())
    };
    let mut p = Plan::default();
    let near = asked(&mut || {
        let mut o = opened(&bytes).unwrap();
        p = on(&app(), |h| {
            plan(&mut o, &b.places(), h, &all(), &mut |_, _| true)
        })
        .unwrap();
    });
    assert_eq!(near.len(), 3, "{near:?}");
    assert!(near.iter().all(|p| p.contains("near")), "{near:?}");
    // 沒問的算「不在這台裝置上」
    assert_eq!(p.items[&Item::Records].missing, 2);
    assert_eq!(p.items[&Item::Settings].missing, 3);
    assert_eq!(p.items[&Item::Playlists].missing, 3);
    assert_eq!(p.folders, [r"\\host\lyrics", r"\\host\more"]);
    assert_eq!(p.workdir.as_deref(), Some(r"\\host\work"));
    let after = asked(&mut || {
        b.restore(&bytes).unwrap();
    });
    assert!(after.iter().all(|p| !p.contains("host")), "{after:?}");
    let text = b.text("karastella.toml");
    assert!(
        !text.contains("host") && !text.contains("workdir"),
        "{text}"
    );
    assert!(text.contains("//mine/lyrics") && text.contains("/near") && text.contains("ja"));
    assert!(text.contains("//mine/too"), "{text}");
    // 找外掛的位置一律留這台的
    assert!(
        text.contains("/my/plugins") && !text.contains("/theirs/plugins"),
        "{text}"
    );

    // 這台現在就設定成同一個網路資料夾：留著，一樣不去問
    b.put(
        "karastella.toml",
        "settings_version = 1\n\n[general]\nworkdir = '\\\\host\\work'\n",
    );
    let after = asked(&mut || {
        b.restore(&bytes).unwrap();
    });
    assert!(after.iter().all(|p| !p.contains("host")), "{after:?}");
    assert!(b.text("karastella.toml").contains("workdir"));
}

/// 系統會特別處理的檔：不放回來，其他照常。
#[test]
fn shortcuts_and_programs_are_not_restored() {
    let names = [
        "lyrics/desktop.ini",
        "lyrics/sub/Desktop.INI",
        "lyrics/autorun.inf",
        "lyrics/a.lnk",
        "lyrics/a.URL",
        "lyrics/a.lrc.scf",
        "lyrics/a.library-ms",
        "lyrics/a.search-ms",
        "lyrics/a.exe",
        "lyrics/a.Ps1",
        "lyrics/plugin/karastella-plugin.wasm",
        "lyrics/x.{00000000-0000-0000-0000-000000000000}/a.lrc",
        "unsaved/tap/a.cmd",
    ];
    let mut files: Vec<(&str, &str, &[u8])> = names
        .iter()
        .map(|n| (n.split('/').next().unwrap(), *n, &b"x"[..]))
        .collect();
    files.push(("lyrics", "lyrics/a.lrc", b"x"));
    files.push(("lyrics", "lyrics/exe", b"x"));
    let bytes = made(&files);
    let o = opened(&bytes).unwrap();
    let bad: Vec<_> = o.items.values().flat_map(|s| s.bad.clone()).collect();
    assert_eq!(bad.len(), names.len(), "{bad:?}");
    assert!(bad.iter().all(|b| b.1 == Problem::Blocked));
    let b = App::new("blocked");
    b.restore(&bytes).unwrap();
    assert_eq!(
        b.snapshot().into_keys().collect::<Vec<_>>(),
        ["saved/a.lrc", "saved/exe"]
    );
}

/// 找到之後、寫進備份之前不見的檔（自動存檔剛好換掉）：列出來，其他照常。
#[test]
fn files_that_vanish_are_listed() {
    let a = full("vanish");
    a.put(
        "records/encoding.json",
        r#"{"records_version":9,"entries":[{}]}"#,
    );
    let c = collect(&a.places(), Vec::new(), &[]);
    std::fs::remove_file(a.dir.join("autosave/打點.lrc")).unwrap();
    let mut out = Cursor::new(Vec::new());
    let w = write(&mut out, &c, &all(), &app(), day(1), &mut |_, _| true).unwrap();
    let names: Vec<&str> = w.skipped.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(names, ["records/encoding.json", "unsaved/tap/打點.lrc"]);
    let o = opened(out.get_ref()).unwrap();
    assert_eq!(o.items[&Item::Unsaved].files.len(), 1);
    assert!(o.items[&Item::Unsaved].bad.is_empty());
    // 選的全部都不見了
    std::fs::remove_dir_all(a.dir.join("playlists")).unwrap();
    let mut out = Cursor::new(Vec::new());
    let only: BTreeSet<Item> = [Item::Playlists].into();
    let r = write(&mut out, &c, &only, &app(), day(1), &mut |_, _| true);
    assert_eq!(r, Err(Error::Nothing));
}

/// 快速打點和編輯器的自動存檔在同一個資料夾：編輯器的那些只放一次。
#[test]
fn a_shared_autosave_folder_is_not_backed_up_twice() {
    let a = App::new("shared");
    let id = "cd".repeat(16);
    a.put(&format!("autosave/{id}.kstproj"), project(&id, "x"));
    a.put("autosave/打點.lrc", "[00:03.00]三");
    let mut p = a.places();
    p.studio = p.tap;
    let c = collect(&p, Vec::new(), &[]);
    assert_eq!(c.counted(Item::Unsaved).count, 2);
}

#[test]
fn a_damaged_file_does_not_stop_the_others() {
    let mut data = made(&[
        ("lyrics", "lyrics/good.lrc", b"[00:01.00]good-good"),
        ("lyrics", "lyrics/evil.lrc", b"[00:01.00]evil-evil"),
        ("settings", "settings/karastella.toml", b"= broken"),
        (
            "records",
            "records/lyrics.json",
            br#"{"records_version":9,"entries":[]}"#,
        ),
        ("fonts", "fonts/a.ttf", b"not a font"),
        ("skins", "skins/x/skin.toml", b"= broken"),
        (
            "unsaved",
            "unsaved/studio/abababababababababababababababab.kstproj",
            b"zip?",
        ),
    ]);
    // 改掉一個檔的內容（stored 時找得到原文；deflate 時改中間一個位元組）
    let mut z = zip::ZipArchive::new(Cursor::new(&data[..])).unwrap();
    let at = usize::try_from(z.by_name("lyrics/evil.lrc").unwrap().data_start().unwrap()).unwrap();
    data[at + 3] ^= 0x55;
    let o = opened(&data).unwrap();
    let bad = |i: Item| o.items[&i].bad.iter().map(|b| b.1).collect::<Vec<_>>();
    assert_eq!(o.items[&Item::Lyrics].files.len(), 1);
    assert_eq!(bad(Item::Lyrics), [Problem::Damaged]);
    assert_eq!(bad(Item::Settings), [Problem::Invalid]);
    assert_eq!(bad(Item::Records), [Problem::Newer]);
    assert_eq!(bad(Item::Fonts), [Problem::Invalid]);
    assert_eq!(bad(Item::Skins), [Problem::Invalid]);
    assert_eq!(bad(Item::Unsaved), [Problem::Invalid]);
    let b = App::new("damaged");
    b.restore(&data).unwrap();
    assert_eq!(
        b.snapshot().into_keys().collect::<Vec<_>>(),
        ["saved/good.lrc"]
    );
}

#[test]
fn files_that_are_not_backups_are_refused() {
    let not = |b: &[u8]| matches!(opened(b), Err(Error::NotBackup(_)));
    assert!(not(b"hello"));
    assert!(not(&zip_of(&[("a.txt", b"x")])));
    assert!(not(&zip_of(&[(MANIFEST, b"{}")])));
    assert!(not(&zip_of(&[(
        MANIFEST,
        br#"{"format":"karastella-project"}"#
    )])));
    let head = |v: i64| {
        json!({ "format": FORMAT, "format_version": v, "created_at": "2000-01-01T00:00:00Z", "items": [] })
            .to_string()
    };
    assert!(matches!(
        opened(&zip_of(&[(MANIFEST, head(2).as_bytes())])),
        Err(Error::Newer(2))
    ));
    assert!(opened(&zip_of(&[(MANIFEST, head(1).as_bytes())])).is_ok());
    // 位置不對、往外走的名稱：整份不收
    for (item, name) in [
        ("lyrics", "lyrics/../../evil.lrc"),
        ("lyrics", "settings/karastella.toml"),
        ("lyrics", "lyrics/autosave/x.lrc"),
        ("lyrics", "lyrics/.hidden"),
        ("settings", "settings/other.toml"),
        ("playlists", "playlists/a.exe"),
        ("playlists", "playlists/sub/a.m3u8"),
        ("unsaved", "unsaved/studio/evil.kstproj"),
        ("fonts", "fonts/a.exe"),
        ("skins", "skins/skin.toml"),
        ("lyrics", "/abs.lrc"),
        ("lyrics", "lyrics/C:evil"),
        ("lyrics", "lyrics/CON.lrc"),
    ] {
        assert!(not(&made(&[(item, name, b"x")])), "{name}");
    }
    // 只差大小寫的兩個名稱
    assert!(not(&made(&[
        ("lyrics", "lyrics/A.lrc", b"x"),
        ("lyrics", "lyrics/a.lrc", b"y"),
    ])));
}

#[test]
fn sizes_are_counted_while_unpacking() {
    // 壓縮比極高：清單寫的大小是對的也不收
    let zeros = vec![0u8; 4_000_000];
    let o = opened(&made(&[("lyrics", "lyrics/bomb.lrc", &zeros)])).unwrap();
    assert!(o.items[&Item::Lyrics].files.is_empty());
    // 自己寫的不會踩到：重複的內容改成不壓縮
    let a = App::new("ratio");
    a.put("saved/zeros.txt", &zeros);
    let o = opened(&a.backup()).unwrap();
    assert_eq!(o.items[&Item::Lyrics].files.len(), 1);
    // 小的不看壓縮比：重複的歌詞本來就壓得很小
    let small = vec![b'x'; 20_000];
    let o = opened(&made(&[("lyrics", "lyrics/same.lrc", &small)])).unwrap();
    assert_eq!(o.items[&Item::Lyrics].files.len(), 1);
    // 清單說很小、實際很大
    let mut m = made(&[("lyrics", "lyrics/a.lrc", b"12345")]);
    let limits = Limits {
        lyrics: 4,
        ..Limits::default()
    };
    let o = open(Cursor::new(m.clone()), limits, &mut |_, _| true).unwrap();
    assert_eq!(
        o.items[&Item::Lyrics].bad,
        [("lyrics/a.lrc".into(), Problem::TooLarge)]
    );
    let limits = Limits {
        entries: 1,
        ..Limits::default()
    };
    assert!(matches!(
        open(Cursor::new(m.clone()), limits, &mut |_, _| true),
        Err(Error::TooLarge("entries"))
    ));
    m.truncate(m.len() / 2);
    assert!(opened(&m).is_err());
}

#[test]
fn only_what_was_chosen_is_written_and_restored() {
    let a = full("choose");
    let only: BTreeSet<Item> = [Item::Lyrics].into();
    let o = opened(&a.backup_of(&only)).unwrap();
    assert_eq!(o.items.keys().collect::<Vec<_>>(), [&Item::Lyrics]);
    let c = collect(&a.places(), Vec::new(), &["xyz".into()]);
    let mut out = Cursor::new(Vec::new());
    let none = write(
        &mut out,
        &c,
        &[Item::Fonts].into(),
        &app(),
        day(1),
        &mut |_, _| true,
    );
    assert_eq!(none, Err(Error::Nothing));
    let stop = write(&mut out, &c, &all(), &app(), day(1), &mut |_, _| false);
    assert_eq!(stop, Err(Error::Canceled));
    let b = App::new("choose-dst");
    let mut o = opened(&a.backup()).unwrap();
    on(&app(), |h| {
        restore(&mut o, &b.places(), h, &only, day(9), &mut |_, _| true)
    })
    .unwrap();
    assert!(b.snapshot().keys().all(|k| k.starts_with("saved/")));
}

#[test]
fn names_of_authorized_folders() {
    for (uri, name) in [
        (TREE, Some("My Lyrics")),
        ("content://x/tree/primary%3AMusic", Some("Music")),
        ("content://x/tree/primary%3A", None),
        ("content://x/tree/AB12-CD34%3A", None),
        (
            "content://x/tree/primary%3A%E6%AD%8C%E8%A9%9E",
            Some("歌詞"),
        ),
        ("", None),
    ] {
        assert_eq!(tree_name(uri).as_deref(), name, "{uri}");
    }
}

#[test]
fn numbered_names_stay_short_enough() {
    use super::restore::numbered;
    assert_eq!(numbered("a/歌.lrc", "(2)"), "a/歌 (2).lrc");
    assert_eq!(numbered("歌", "(2)"), "歌 (2)");
    let long = format!("{}.lrc", "歌".repeat(84));
    let n = numbered(&long, "(2000-01-01)");
    assert!(n.len() <= 255 && n.ends_with(" (2000-01-01).lrc"), "{n}");
}

fn small() -> Vec<u8> {
    made(&[
        ("lyrics", "lyrics/a.lrc", b"[00:01.00]a"),
        ("lyrics", "lyrics/sub/b.lrc", b"[00:01.00]b"),
        (
            "settings",
            "settings/karastella.toml",
            b"settings_version = 1\n",
        ),
        ("playlists", "playlists/p.m3u8", b"#EXTM3U\n"),
    ])
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 96, ..ProptestConfig::default() })]

    /// 隨便改壞幾個位元組、截斷：不當掉；放得回去的一定和清單的雜湊相同、只在該在的地方。
    #[test]
    fn broken_backups_never_do_harm(
        edits in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..6),
        cut in prop::option::of(any::<prop::sample::Index>()),
    ) {
        let mut data = small();
        for (i, b) in edits {
            let n = data.len();
            data[i.index(n)] = b;
        }
        if let Some(c) = cut {
            data.truncate(c.index(data.len()));
        }
        if let Ok(mut o) = opened(&data) {
            let want: BTreeSet<String> = o.items.values().flat_map(|s| s.files.iter().map(|f| f.sha256.clone())).collect();
            let b = App::new("broken");
            let _ = on(&app(), |h| restore(&mut o, &b.places(), h, &all(), day(9), &mut |_, _| true));
            for (name, bytes) in b.snapshot() {
                prop_assert!(name == "karastella.toml" || want.contains(&sha256(&bytes)), "{name}");
                prop_assert!(["saved/", "playlists/", "autosave/", "karastella.toml"].iter().any(|p| name.starts_with(p)), "{name}");
            }
        }
    }

    /// 隨便的現況、隨便的備份：還原之後兩邊的內容都找得到；復原之後和原來一樣。
    #[test]
    fn restoring_then_undoing_changes_nothing(
        here in prop::collection::btree_map(0u8..6, 0u8..3, 0..6),
        there in prop::collection::btree_map(0u8..6, 0u8..3, 1..6),
    ) {
        let name = |k: u8| ["a.lrc", "b.lrc", "sub/a.lrc", "a (2000-01-05).lrc", "b", "sub/c.ass"][usize::from(k)];
        let a = App::new("model");
        for (k, v) in &here {
            a.put(&format!("saved/{}", name(*k)), [b'0' + v]);
        }
        let before = a.snapshot();
        let files: Vec<(&str, String, Vec<u8>)> = there.iter()
            .map(|(k, v)| ("lyrics", format!("lyrics/{}", name(*k)), vec![b'0' + v]))
            .collect();
        let list: Vec<(&str, &str, &[u8])> = files.iter().map(|(i, n, d)| (*i, n.as_str(), d.as_slice())).collect();
        let r = a.restore(&made(&list));
        let after = a.snapshot();
        for (k, v) in &before {
            prop_assert_eq!(after.get(k), Some(v));
        }
        for (k, v) in &there {
            // 同一個資料夾裡有一份內容相同、名稱相同或加了日期的
            let n = name(*k);
            let (dir, stem) = n.rsplit_once('/').map_or(("", n), |(d, f)| (d, f));
            let stem = stem.split('.').next().unwrap();
            let found = after.iter().any(|(p, d)| {
                let p = p.strip_prefix("saved/").unwrap_or(p);
                let (pd, pf) = p.rsplit_once('/').map_or(("", p), |(d, f)| (d, f));
                pd == dir && pf.starts_with(stem) && *d == vec![b'0' + v]
            });
            prop_assert!(found, "{} = {}", n, v);
        }
        match r {
            Ok(_) => prop_assert_eq!(undo(&a.places()), Ok(0)),
            Err(e) => prop_assert_eq!(e, Error::Nothing),
        }
        prop_assert_eq!(a.snapshot(), before);
    }
}
