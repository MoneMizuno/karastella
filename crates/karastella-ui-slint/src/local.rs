//! 執行緒專用的變數（`thread_local!`）在 Android 上共用一個位子。
//!
//! Rust 在 Android 上替每一個 `thread_local!` 變數各要一個 pthread key，第一次用到時要、之後不還；
//! 一個行程最多 128 個，系統的程式庫也用同一份。介面套件的變數有一百多個，用過的功能夠多就會要不到，
//! 整個 App 當場結束（`out of TLS keys`）。所以 Android 上把同名的巨集換掉：全部的變數放在同一張表裡，只占一個。
//! 用法和標準程式庫的相同，寫 `thread_local!` 的地方不必改；其他平台的上限高很多或沒有，照用標準程式庫的。

use std::any::Any;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;
use std::thread::LocalKey;

type Slots = RefCell<BTreeMap<usize, Rc<dyn Any>>>;

std::thread_local! {
    static SLOTS: Slots = const { RefCell::new(BTreeMap::new()) };
}

/// 一個變數（`static`）：怎麼做出第一個值。值放在 [`SLOTS`]，用這個 `static` 的位址找。
pub(crate) struct Local<T: 'static> {
    first: fn() -> T,
}

impl<T: 'static> Local<T> {
    pub(crate) const fn new(first: fn() -> T) -> Local<T> {
        Local { first }
    }

    /// 同 [`LocalKey::with`]。`f` 裡可以再用別的變數，也可以再用同一個。
    pub(crate) fn with<R>(&'static self, f: impl FnOnce(&T) -> R) -> R {
        match self.slot(&SLOTS) {
            Some(v) => match v.downcast_ref::<T>() {
                Some(v) => f(v),
                None => f(&(self.first)()),
            },
            // 執行緒正在結束、表已經收掉了：當成還沒用過
            None => f(&(self.first)()),
        }
    }

    fn slot(&'static self, slots: &'static LocalKey<Slots>) -> Option<Rc<dyn Any>> {
        let at = std::ptr::from_ref(self) as usize;
        if let Some(v) = slots.try_with(|s| s.borrow().get(&at).cloned()).ok()? {
            return Some(v);
        }
        // 做第一個值的時候可能用到別的變數，不能借著表
        let v: Rc<dyn Any> = Rc::new((self.first)());
        // 做的時候又用到同一個，表裡就已經有了：用那一個。多做的 `v` 等放開表才丟（丟的時候也可能用到別的變數）
        slots
            .try_with(|s| Rc::clone(s.borrow_mut().entry(at).or_insert_with(|| Rc::clone(&v))))
            .ok()
    }
}

#[allow(dead_code)] // 不是每一種都用到
impl<T: 'static> Local<Cell<T>> {
    pub(crate) fn set(&'static self, v: T) {
        self.with(|c| c.set(v));
    }

    pub(crate) fn get(&'static self) -> T
    where
        T: Copy,
    {
        self.with(Cell::get)
    }

    pub(crate) fn take(&'static self) -> T
    where
        T: Default,
    {
        self.with(Cell::take)
    }

    pub(crate) fn replace(&'static self, v: T) -> T {
        self.with(|c| c.replace(v))
    }
}

/// 執行緒要結束時收掉（放在那條執行緒的函式最前面）：一個一個丟，丟的時候還可以用別的變數；
/// 等系統來收的話，表已經拿不到了。
pub(crate) struct End;

impl Drop for End {
    fn drop(&mut self) {
        // 丟的時候又用到的會再放回來：最多繞這麼多次，剩下的交給系統
        for _ in 0..10_000 {
            let Ok(Some(one)) = SLOTS.try_with(|s| s.borrow_mut().pop_first()) else {
                return;
            };
            drop(one);
        }
    }
}

macro_rules! local_statics {
    () => {};
    ($(#[$a:meta])* $v:vis static $n:ident: $t:ty = const $first:block $(; $($rest:tt)*)?) => {
        $(#[$a])* $v static $n: $crate::local::Local<$t> = $crate::local::Local::new(|| $first);
        $(local_statics! { $($rest)* })?
    };
    ($(#[$a:meta])* $v:vis static $n:ident: $t:ty = $first:expr $(; $($rest:tt)*)?) => {
        $(#[$a])* $v static $n: $crate::local::Local<$t> = $crate::local::Local::new(|| $first);
        $(local_statics! { $($rest)* })?
    };
}

/// 之後的模組寫的 `thread_local!` 都是這一個（lib.rs 裡這個模組要排在最前面）。
#[cfg(target_os = "android")]
macro_rules! thread_local {
    ($($t:tt)*) => { local_statics! { $($t)* } };
}

#[cfg(test)]
mod tests {
    use super::*;

    local_statics! {
        /// 說明文字也可以寫
        static A: Cell<i32> = const { Cell::new(3) };
        static B: Cell<i32> = Cell::new(A.get() + 1);
        pub(super) static LIST: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) }
    }
    local_statics!(static WORD: RefCell<Option<&'static str>> = const { RefCell::new(None) });

    #[test]
    fn it_works_like_the_standard_one() {
        // 第一次用到才做，做的時候可以用到別的
        assert_eq!((B.get(), A.get()), (4, 3));
        A.set(10);
        assert_eq!((A.replace(11), A.get(), B.get()), (10, 11, 4));
        assert_eq!((A.take(), A.get()), (11, 0));
        // 用著的時候再用同一個、再用別的
        LIST.with(|l| {
            l.borrow_mut().push(A.get());
            LIST.with(|l| l.borrow_mut().push(7));
            WORD.with(|w| *w.borrow_mut() = Some("x"));
        });
        assert_eq!(LIST.with(|l| l.borrow().clone()), [0, 7]);
        assert_eq!(WORD.with(|w| *w.borrow()), Some("x"));
        // 每條執行緒各有一份
        let other = std::thread::spawn(|| {
            A.set(5);
            (A.get(), LIST.with(|l| l.borrow().len()))
        });
        assert_eq!(other.join().ok(), Some((5, 0)));
        assert_eq!(A.get(), 0);
    }

    /// 用標準程式庫的路徑寫、或寫在這個模組之前，Android 上就不會換掉，又各占一個位子。
    #[test]
    #[allow(clippy::disallowed_methods)] // 測試讀自己的原始檔
    fn nobody_goes_around_it() {
        fn files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = e.path();
                // bin/ 是另外的執行檔，不進手機版
                if p.is_dir() && p.file_name().is_some_and(|n| n != "bin") {
                    files(&p, out);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut all = Vec::new();
        files(&src, &mut all);
        assert!(all.len() > 50, "找不到原始碼");
        for p in all.iter().filter(|p| !p.ends_with("local.rs")) {
            let text = std::fs::read_to_string(p).unwrap_or_default();
            for bad in [
                "std::thread_local",
                "thread::LocalKey",
                "thread::local_impl",
            ] {
                assert!(!text.contains(bad), "{}：直接用了 {bad}", p.display());
            }
        }
        let root = std::fs::read_to_string(src.join("lib.rs")).unwrap_or_default();
        let first = root
            .lines()
            .map(|l| {
                l.trim_start_matches("pub(crate) ")
                    .trim_start_matches("pub ")
            })
            .find(|l| l.starts_with("mod ") || l.starts_with("thread_local!"));
        assert_eq!(first, Some("mod local;"), "要排在所有模組前面");
    }

    #[test]
    fn values_are_dropped_with_the_thread_and_may_use_the_others() {
        type Tx = std::sync::mpsc::Sender<i32>;
        /// 丟的時候回報「另一個變數現在是多少」
        struct Tells(Tx, fn() -> i32);
        impl Drop for Tells {
            fn drop(&mut self) {
                let _ = self.0.send((self.1)());
            }
        }
        type Held = (Cell<i32>, RefCell<Option<Tells>>);
        local_statics! {
            static P: Held = const { (Cell::new(3), RefCell::new(None)) };
            static Q: Held = const { (Cell::new(3), RefCell::new(None)) };
        }
        // 自己收：先丟的那一個還看得到另一個的值，後丟的看到的是重新做的。系統來收：兩個都當成還沒用過
        for (end, want) in [(true, [3, 8]), (false, [3, 3])] {
            let (tx, rx) = std::sync::mpsc::channel();
            let t = std::thread::spawn(move || {
                let _end = end.then_some(End);
                for (me, other) in [
                    (&P, (|| Q.with(|q| q.0.get())) as fn() -> i32),
                    (&Q, || P.with(|p| p.0.get())),
                ] {
                    me.with(|v| {
                        v.0.set(8);
                        *v.1.borrow_mut() = Some(Tells(tx.clone(), other));
                    });
                }
            });
            assert!(t.join().is_ok());
            let mut got: Vec<i32> = rx.iter().collect();
            got.sort_unstable();
            assert_eq!(got, want, "各丟一次");
        }
    }

    /// 做第一個值的時候又用到同一個變數：留先放進去的，多做的在放開表之後才丟。
    #[test]
    fn the_first_value_may_use_itself() {
        struct Asks(i32);
        impl Drop for Asks {
            fn drop(&mut self) {
                A.set(A.get() + 100);
            }
        }
        local_statics! {
            static DEPTH: Cell<i32> = const { Cell::new(0) };
            static SELF: Asks = {
                let n = DEPTH.replace(DEPTH.get() + 1);
                if n == 0 { SELF.with(|_| ()); }
                Asks(n)
            };
        }
        let seen = std::thread::spawn(|| (SELF.with(|s| s.0), A.get()));
        assert_eq!(seen.join().ok(), Some((1, 103)));
    }
}
