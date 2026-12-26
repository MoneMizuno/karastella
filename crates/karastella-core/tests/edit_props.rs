//! 復原與重做的性質：隨機的時間動作序列做完 → 全部復原 → 全部重做，每一步的文件都逐位元相同；
//! 全部復原後不算未存變更。文件是合成的（不是歌詞），含主軌、翻譯軌與同時歌詞軌。
#![allow(clippy::unwrap_used)]

use karastella_core::edit::actions::TimeAction;
use karastella_core::edit::open::{OpenRequest, open_lyrics};
use karastella_core::edit::selection::{Selection, Station};
use karastella_core::edit::session::Session;
use karastella_core::ir::Document;
use karastella_core::plugins::host::{Host, NoCalls};
use karastella_core::settings::Settings;
use proptest::prelude::*;

fn session() -> Session {
    let bytes = include_bytes!("../../../tests/fixtures/recognize/simple/001-translation.lrc");
    let calls = NoCalls;
    let host = Host::new(std::iter::empty(), &calls);
    let o = open_lyrics(
        &host,
        &Settings::default(),
        &OpenRequest {
            bytes: bytes.to_vec(),
            ext: "lrc".into(),
            ..OpenRequest::default()
        },
    )
    .unwrap();
    Session::from_opened(o, bytes.to_vec())
}

#[derive(Clone, Debug)]
enum Op {
    Set(usize, u8, i64),
    Clear(usize, u8),
    Nudge(usize, u8, i64),
}

fn station(k: u8) -> Station {
    match k % 4 {
        0 => Station::Head,
        1 => Station::End,
        2 => Station::Unit(0),
        _ => Station::Unit(1),
    }
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        (0usize..20, any::<u8>(), 0i64..20_000).prop_map(|(r, s, v)| Op::Set(r, s, v)),
        (0usize..20, any::<u8>()).prop_map(|(r, s)| Op::Clear(r, s)),
        (0usize..20, any::<u8>(), -50i64..50).prop_map(|(r, s, d)| Op::Nudge(r, s, d)),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 300, ..ProptestConfig::default() })]

    #[test]
    fn undo_and_redo_restore_every_step(ops in prop::collection::vec(op(), 1..40)) {
        let mut s = session();
        let mut states: Vec<Document> = vec![s.document().clone()];
        for o in ops {
            let (row, k) = match o {
                Op::Set(r, k, _) | Op::Clear(r, k) | Op::Nudge(r, k, _) => (r, k),
            };
            let Some(v) = s.row_view(row % s.row_count()) else { continue };
            let st = station(k);
            s.select(Selection::at(v.track, v.line, st));
            let a = match o {
                Op::Set(_, _, eff) => TimeAction::Set { station: st, eff },
                Op::Clear(..) => TimeAction::Clear { station: st },
                Op::Nudge(_, _, delta) => TimeAction::Nudge { station: st, delta },
            };
            if s.apply_time(a).is_ok() {
                states.push(s.document().clone());
            }
        }
        // 全部復原：每一步都回到之前的樣子
        for want in states.iter().rev().skip(1) {
            s.undo().unwrap();
            prop_assert_eq!(s.document(), want);
        }
        prop_assert!(s.undo().is_none());
        prop_assert!(!s.dirty());
        // 全部重做
        for want in states.iter().skip(1) {
            s.redo().unwrap();
            prop_assert_eq!(s.document(), want);
        }
        prop_assert!(s.redo().is_none());
    }
}
