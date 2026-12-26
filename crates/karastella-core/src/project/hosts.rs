//! 檔案裡寫的位置，可不可以直接去看（project-format §2「別台主機上的位置」）。
//!
//! 專案檔與自動存檔可能是別人給的，裡面可以寫任何位置。光是看那個檔在不在，Windows 就會連到那台主機，還會送出登入資訊。
//! 所以只有使用者在這台電腦上自己用過的主機（[`crate::settings::files::known_hosts`]）才直接去看；檔案放在哪個資料夾
//! 都不算數——收到的檔案本來就會先存進自己的資料夾再打開。

use std::path::Path;

/// 照字面看，這個位置在哪一台主機上（小寫）：`\\主機\共用\…`、`//主機/共用/…`、`\\?\UNC\主機\共用\…`。
/// 不在別台主機上、看不出是哪一台（裝置命名空間的其他寫法、中間夾了 `..`）時 None。每個系統的答案都一樣。
#[must_use]
pub fn host_of(path: &str) -> Option<String> {
    let p = path.trim_start().replace('/', "\\");
    if super::audio::climbs(&p) {
        return None;
    }
    let long = r"\\?\UNC\";
    let rest = match p.get(..long.len()) {
        Some(head) if head.eq_ignore_ascii_case(long) => &p[long.len()..],
        _ => p.strip_prefix(r"\\")?,
    };
    let host = rest.split('\\').next()?;
    (!matches!(host, "" | "?" | ".")).then(|| host.to_lowercase())
}

/// 檔案 `file` 裡寫的 `path` 可不可以直接去看：不在別台主機上、就在 `file` 自己那一台上，或是 `known` 認得的主機。
/// 看不出是哪一台主機的一律不行。
#[must_use]
pub fn may_look(path: &str, file: Option<&Path>, known: impl FnOnce(&str) -> bool) -> bool {
    if !super::audio::written_elsewhere(path) {
        return true;
    }
    let Some(host) = host_of(path) else {
        return false;
    };
    file.and_then(|f| host_of(&f.to_string_lossy()))
        .is_some_and(|h| h == host)
        || known(&host)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_host_is_read_the_same_way_everywhere() {
        for (p, want) in [
            (r"\\NAS\music\a.flac", Some("nas")),
            ("//nas/music/a.flac", Some("nas")),
            (r"\/nas/music", Some("nas")),
            (r"\\?\UNC\Nas\music\a.flac", Some("nas")),
            (r"\\?\unc\nas\music", Some("nas")),
            (r"  \\nas@SSL\DavWWWRoot\a.flac", Some("nas@ssl")),
            (r"\\192.168.1.5\music", Some("192.168.1.5")),
            (r"\\.\UNC\nas\music", None),
            (r"\\?\GLOBALROOT\Device\Mup\nas\music", None),
            (r"\??\UNC\nas\music", None),
            ("//?/UNC/nas/../other/music", None),
            ("//?/C:/../UNC/nas/music", None),
            (r"\\nas\music\..\a.flac", None),
            (r"\\", None),
            (r"D:\music\a.flac", None),
            (r"\\?\D:\music\a.flac", None),
            ("/music/a.flac", None),
            ("music/a.flac", None),
            ("", None),
        ] {
            assert_eq!(host_of(p).as_deref(), want, "{p}");
        }
    }

    #[test]
    fn only_hosts_the_user_has_used_are_looked_at() {
        let mine = |h: &str| h == "nas";
        let from = Path::new(r"D:\work\p.kstproj");
        for p in [
            r"\\nas\music\a.flac",
            "//NAS/music/a.flac",
            r"\\?\UNC\nas\a.flac",
            r"D:\music\a.flac",
            r"\\?\D:\music\a.flac",
            "/music/a.flac",
        ] {
            assert!(may_look(p, Some(from), mine), "{p}");
        }
        for p in [
            r"\\evil\music\a.flac",
            "//evil/music/a.flac",
            r"\\nas.evil\music\a.flac",
            r"\\nas@8080\music\a.flac",
            r"\\.\UNC\nas\music\a.flac",
            r"\??\UNC\nas\music\a.flac",
            "//?/C:/../UNC/evil/music/a.flac",
            "//?/C:/.. /UNC/evil/music/a.flac",
            "//?/UNC/nas/../evil/music/a.flac",
            "//?/unc/nas/../../UNC/evil/music/a.flac",
        ] {
            assert!(!may_look(p, Some(from), mine), "{p}");
        }
        // 檔案自己就在那一台上：已經連著了
        assert!(may_look(
            r"\\far\music\a.flac",
            Some(Path::new(r"\\?\UNC\FAR\work\p.kstproj")),
            |_| false
        ));
        assert!(!may_look(r"\\far\music\a.flac", None, |_| false));
    }
}
