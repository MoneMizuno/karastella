//! 僅讀取標籤找歌詞：FLAC、Ogg、MP4 的歌詞標籤；樣本是合成的靜音（tests/fixtures/audio/README.md）。
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]

use karastella_audio::tags::lyric_tags;

fn tags(name: &str) -> Vec<karastella_audio::tags::LyricTag> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/audio")
        .join(name);
    let f = std::fs::File::open(p).expect("打開樣本");
    lyric_tags(Box::new(f), name.rsplit('.').next(), 1 << 20)
}

#[test]
fn flac_ogg_and_mp4_lyrics_are_standard_tags() {
    for (name, key) in [
        ("lyrics-tag.flac", "LYRICS"),
        ("lyrics-tag.ogg", "UNSYNCEDLYRICS"),
        ("lyrics-tag.m4a", "©lyr"),
    ] {
        let got = tags(name);
        let lyr: Vec<_> = got.iter().filter(|t| t.std_lyrics).collect();
        assert_eq!(lyr.len(), 1, "{name}: {got:?}");
        assert_eq!(
            (lyr[0].key.as_str(), lyr[0].text.as_str()),
            (key, "[00:01.00]synthetic line"),
            "{name}"
        );
    }
}

#[test]
fn garbage_is_empty_not_a_panic() {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/audio/README.md");
    let f = std::fs::File::open(p).expect("打開");
    assert!(lyric_tags(Box::new(f), Some("flac"), 1 << 20).is_empty());
}

#[test]
fn song_info_reads_format_parameters_without_decoding() {
    use karastella_audio::tags::song_info;
    for (name, codec) in [
        ("lyrics-tag.flac", "flac"),
        ("lyrics-tag.ogg", "vorbis"),
        ("lyrics-txxx.mp3", "mp3"),
    ] {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../tests/fixtures/audio")
            .join(name);
        let f = std::fs::File::open(p).expect("打開樣本");
        let i = song_info(Box::new(f), name.rsplit('.').next(), 1 << 20);
        assert_eq!(i.codec.as_deref(), Some(codec), "{name}: {i:?}");
        assert_eq!(
            (i.sample_rate, i.channels),
            (Some(8_000), Some(1)),
            "{name}"
        );
        assert!(i.container.is_some(), "{name}");
        // 合成樣本的標籤只有歌詞與編碼器：曲名、演出者是空的（不猜）
        assert!(i.title.is_empty() && i.artist.is_empty(), "{name}: {i:?}");
    }
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/audio/README.md");
    let f = std::fs::File::open(p).expect("打開");
    assert_eq!(
        song_info(Box::new(f), Some("flac"), 1 << 20),
        karastella_audio::tags::SongInfo::default()
    );
}

/// FLAC 的 PICTURE 區塊（類型 6）：圖的用途、媒體類型、資料。
fn picture_block(kind: u32, mime: &str, data: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend(kind.to_be_bytes());
    body.extend(u32::try_from(mime.len()).expect("長度").to_be_bytes());
    body.extend(mime.as_bytes());
    body.extend(0u32.to_be_bytes()); // 說明：空的
    for _ in 0..4 {
        body.extend(0u32.to_be_bytes()); // 寬、高、色深、色數：不知道
    }
    body.extend(u32::try_from(data.len()).expect("長度").to_be_bytes());
    body.extend(data);
    let n = u32::try_from(body.len()).expect("長度");
    let mut out = vec![6u8];
    out.extend(&n.to_be_bytes()[1..]);
    out.extend(body);
    out
}

/// 合成的 FLAC 在 STREAMINFO 之後插進幾張圖（原本後面還有區塊，所以 STREAMINFO 不是最後一個）。
fn flac_with(pictures: &[Vec<u8>]) -> std::io::Cursor<Vec<u8>> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/audio/lyrics-tag.flac");
    let src = std::fs::read(p).expect("讀樣本");
    assert_eq!(&src[..4], b"fLaC");
    assert_eq!(src[4] & 0x80, 0, "STREAMINFO 後面要還有區塊");
    let cut = 4 + 4 + 34;
    let mut out = src[..cut].to_vec();
    for b in pictures {
        out.extend(b);
    }
    out.extend(&src[cut..]);
    std::io::Cursor::new(out)
}

#[test]
fn song_info_keeps_one_cover_preferring_the_front() {
    use karastella_audio::tags::{COVER_MAX_BYTES, song_info};
    let read = |pics: &[Vec<u8>]| song_info(Box::new(flac_with(pics)), Some("flac"), 1 << 20);
    // 沒有圖：沒有封面（其他欄位照舊）
    let none = read(&[]);
    assert!(none.cover.is_none() && none.codec.is_some(), "{none:?}");
    // 只有「其他」：用它
    let other = picture_block(0, "image/png", &[1, 2, 3]);
    let c = read(std::slice::from_ref(&other)).cover.expect("有封面");
    assert_eq!(
        (c.media_type.as_deref(), c.data.as_slice()),
        (Some("image/png"), &[1u8, 2, 3][..])
    );
    // 「其他」在前、「封面正面」在後：換成封面正面；之後再來的不換
    let front = picture_block(3, "image/jpeg", &[9, 9]);
    let back = picture_block(4, "image/jpeg", &[7]);
    let c = read(&[other.clone(), front.clone(), back])
        .cover
        .expect("有封面");
    assert_eq!(c.data, vec![9, 9]);
    // 太大的封面正面不用，留下小的那張
    let huge = picture_block(3, "image/jpeg", &vec![0u8; COVER_MAX_BYTES + 1]);
    let c = read(&[huge, other]).cover.expect("有封面");
    assert_eq!(c.data, vec![1, 2, 3]);
}

fn fixture_bytes(name: &str) -> Vec<u8> {
    let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/audio")
        .join(name);
    std::fs::read(p).expect("讀樣本")
}

/// MP3 的 ID3v2：曲名、演出者、專輯與封面都讀得到（Android 平板：程式庫的 ID3v2 讀取器沒開，MP3 一直是空的）。
#[test]
fn song_info_reads_id3v2_of_mp3() {
    use karastella_audio::tags::song_info;
    let src = fixture_bytes("song-info-id3.mp3");
    let i = song_info(Box::new(std::io::Cursor::new(src)), Some("mp3"), 1 << 20);
    assert_eq!(i.title, vec!["Synthetic Title".to_owned()], "{i:?}");
    assert_eq!(i.artist, vec!["Synthetic Artist".to_owned()], "{i:?}");
    assert_eq!(i.album, vec!["Synthetic Album".to_owned()], "{i:?}");
    let c = i.cover.as_ref().expect("有封面");
    assert!(
        c.data.starts_with(b"\x89PNG"),
        "封面是 PNG：{:?}",
        c.media_type
    );
    assert_eq!(i.codec.as_deref(), Some("mp3"));
}

/// ID3v2 壞掉（標籤長度超過檔案）：讀標籤的探測失敗時，照預設的再探一次——格式參數照樣有、標籤是空的，不會整份變空。
#[test]
fn broken_id3v2_still_gives_the_format() {
    use karastella_audio::tags::song_info;
    let mut src = fixture_bytes("song-info-id3.mp3");
    // ID3v2 檔頭第 6～9 位元組是長度（每位元組 7 位元）：改成最大值
    src[6..10].copy_from_slice(&[0x7f, 0x7f, 0x7f, 0x7f]);
    let i = song_info(Box::new(std::io::Cursor::new(src)), Some("mp3"), 1 << 20);
    assert_eq!(i.codec.as_deref(), Some("mp3"), "{i:?}");
    assert_eq!((i.sample_rate, i.channels), (Some(8_000), Some(1)));
}
