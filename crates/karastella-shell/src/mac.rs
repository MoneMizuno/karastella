//! macOS 的檔案對話框：系統的 `NSOpenPanel`、`NSSavePanel`（design/dialogs §1.1）。
//!
//! - 只在主執行緒叫；強制回應整個程式，開著時別的視窗不能按（Qt 的計時器照常跑）。
//! - 檔案類型有兩種以上時，面板下面放一個下拉清單；換了之後，能選的檔、存檔的副檔名跟著換。
//! - 要不要取代已經存在的檔由系統問，關不掉：`overwrite_prompt` 在這裡沒有作用。
//! - 系統會在這個程式的偏好設定裡記上次的資料夾與面板大小；這是作業系統的行為，在隱私說明揭露。

#![allow(unsafe_code)]

use std::cell::Cell;
use std::path::PathBuf;

use objc2::rc::Retained;
use objc2::runtime::NSObjectProtocol;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{
    NSButton, NSControlStateValueOff, NSControlStateValueOn, NSModalResponseOK, NSOpenPanel,
    NSPopUpButton, NSSavePanel, NSView,
};
use objc2_foundation::{NSArray, NSInteger, NSObject, NSPoint, NSRect, NSSize, NSString, NSURL};

use crate::{
    Common, Filter, OpenOptions, SaveOptions, Saved, ShellError, extensions, without_mnemonic,
};

thread_local! {
    /// 同時只開一個（面板開著時，計時器可能又想開一個）
    static OPEN: Cell<bool> = const { Cell::new(false) };
}

struct OneAtATime;

impl OneAtATime {
    fn take() -> Result<Self, ShellError> {
        if OPEN.replace(true) {
            Err(ShellError::Busy)
        } else {
            Ok(Self)
        }
    }
}

impl Drop for OneAtATime {
    fn drop(&mut self) {
        OPEN.set(false);
    }
}

/// 面板只能在主執行緒開。
fn main_thread() -> Result<MainThreadMarker, ShellError> {
    MainThreadMarker::new().ok_or(ShellError::BadOwner)
}

pub fn open_files(
    _owner: isize,
    options: &OpenOptions,
) -> Result<Option<Vec<PathBuf>>, ShellError> {
    let mtm = main_thread()?;
    let _one = OneAtATime::take()?;
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseFiles(true);
    panel.setCanChooseDirectories(false);
    panel.setAllowsMultipleSelection(options.multi);
    let base = panel.clone().into_super();
    common(&base, &options.common);
    let _extra = Extra::add(
        mtm,
        &base,
        &options.filters,
        options.filter_index,
        None,
        None,
    );
    // 開檔面板預設把下面那一塊收在「選項」裡
    panel.setAccessoryViewDisclosed(true);
    if panel.runModal() != NSModalResponseOK {
        return Ok(None);
    }
    let paths: Vec<PathBuf> = panel.URLs().iter().filter_map(|u| path_of(&u)).collect();
    Ok((!paths.is_empty()).then_some(paths))
}

pub fn save_file(_owner: isize, options: &SaveOptions) -> Result<Option<Saved>, ShellError> {
    let mtm = main_thread()?;
    let _one = OneAtATime::take()?;
    let panel = NSSavePanel::savePanel(mtm);
    panel.setCanCreateDirectories(true);
    // 副檔名一直看得到；打了別的副檔名時，系統會問要留下哪一個
    panel.setCanSelectHiddenExtension(false);
    panel.setExtensionHidden(false);
    panel.setAllowsOtherFileTypes(true);
    common(&panel, &options.common);
    if let Some(name) = &options.file_name {
        panel.setNameFieldStringValue(&NSString::from_str(name));
    }
    let extra = Extra::add(
        mtm,
        &panel,
        &options.filters,
        options.filter_index,
        options.default_extension.as_deref(),
        options.check.as_ref(),
    );
    if panel.runModal() != NSModalResponseOK {
        return Ok(None);
    }
    Ok(panel.URL().and_then(|u| path_of(&u)).map(|path| Saved {
        path,
        filter_index: extra.index(options.filter_index),
        checked: extra.checked(),
    }))
}

pub fn pick_folder(_owner: isize, options: &Common) -> Result<Option<PathBuf>, ShellError> {
    let mtm = main_thread()?;
    let _one = OneAtATime::take()?;
    let panel = NSOpenPanel::openPanel(mtm);
    panel.setCanChooseFiles(false);
    panel.setCanChooseDirectories(true);
    panel.setCanCreateDirectories(true);
    panel.setAllowsMultipleSelection(false);
    common(&panel.clone().into_super(), options);
    if panel.runModal() != NSModalResponseOK {
        return Ok(None);
    }
    Ok(panel.URLs().iter().find_map(|u| path_of(&u)))
}

fn path_of(url: &NSURL) -> Option<PathBuf> {
    url.path().map(|p| PathBuf::from(p.to_string()))
}

fn common(panel: &NSSavePanel, c: &Common) {
    if let Some(t) = &c.title {
        // macOS 11 起面板沒有標題列：同一句寫在面板上方
        let t = NSString::from_str(t);
        panel.setTitle(Some(&t));
        panel.setMessage(Some(&t));
    }
    if let Some(l) = &c.ok_label {
        panel.setPrompt(Some(&NSString::from_str(&without_mnemonic(l))));
    }
    if let Some(id) = c.client_guid {
        // 系統照它分開記上次的資料夾與大小
        panel.setIdentifier(Some(&NSString::from_str(&format!("karastella-{id:032x}"))));
    }
    if let Some(d) = c.folder.as_ref().and_then(|d| d.to_str()) {
        let url = NSURL::fileURLWithPath_isDirectory(&NSString::from_str(d), true);
        panel.setDirectoryURL(Some(&url));
    }
}

/// 一種檔案類型能選的副檔名；不限時 None。
type Types = Option<Retained<NSArray<NSString>>>;

fn types_of(filter: &Filter, default: Option<&str>) -> Types {
    let v = extensions(filter).or_else(|| default.map(|d| vec![d.to_owned()]))?;
    let v: Vec<Retained<NSString>> = v.iter().map(|x| NSString::from_str(x)).collect();
    Some(NSArray::from_retained_slice(&v))
}

/// 面板能選哪些副檔名。新的介面（`allowedContentTypes`）要另一個程式庫，這一個照副檔名就夠，現在的系統都還認得。
#[allow(deprecated)]
fn allow(panel: &NSSavePanel, types: &Types) {
    panel.setAllowedFileTypes(types.as_deref());
}

struct SwitchIvars {
    panel: Retained<NSSavePanel>,
    types: Vec<Types>,
}

define_class!(
    // SAFETY: NSObject 對子類別沒有額外的規則；這個類別沒有實作 Drop
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[ivars = SwitchIvars]
    struct Switch;

    impl Switch {
        /// 下拉清單換了一種檔案類型。
        #[unsafe(method(changed:))]
        fn changed(&self, from: &NSPopUpButton) {
            let k = usize::try_from(from.indexOfSelectedItem()).unwrap_or(0);
            if let Some(t) = self.ivars().types.get(k) {
                allow(&self.ivars().panel, t);
            }
        }
    }

    // SAFETY: NSObjectProtocol 沒有額外的規則
    unsafe impl NSObjectProtocol for Switch {}
);

impl Switch {
    fn new(
        mtm: MainThreadMarker,
        panel: Retained<NSSavePanel>,
        types: Vec<Types>,
    ) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(SwitchIvars { panel, types });
        // SAFETY: NSObject 的 init 沒有參數，回傳自己
        unsafe { msg_send![super(this), init] }
    }
}

/// 面板下面的一塊：檔案類型的下拉清單、核取方塊。下拉清單只弱參照 `Switch`，面板開著時由這裡留住。
struct Extra {
    popup: Option<Retained<NSPopUpButton>>,
    check: Option<Retained<NSButton>>,
    _switch: Option<Retained<Switch>>,
}

const WIDTH: f64 = 380.0;
const ROW: f64 = 30.0;

impl Extra {
    fn add(
        mtm: MainThreadMarker,
        panel: &Retained<NSSavePanel>,
        filters: &[Filter],
        index: usize,
        default: Option<&str>,
        check: Option<&(String, bool)>,
    ) -> Extra {
        let types: Vec<Types> = filters.iter().map(|f| types_of(f, default)).collect();
        let index = index.min(filters.len().saturating_sub(1));
        if let Some(t) = types.get(index) {
            allow(panel, t);
        }
        let mut out = Extra {
            popup: None,
            check: None,
            _switch: None,
        };
        let rows = u32::from(filters.len() > 1) + u32::from(check.is_some());
        if rows == 0 {
            return out;
        }
        let size = NSSize::new(WIDTH, f64::from(rows) * ROW + 10.0);
        let view = NSView::initWithFrame(
            NSView::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), size),
        );
        // 座標從左下角起算：下拉清單在上、核取方塊在下
        let at = |row: u32| {
            NSRect::new(
                NSPoint::new(10.0, 5.0 + f64::from(row) * ROW),
                NSSize::new(WIDTH - 20.0, ROW - 4.0),
            )
        };
        if let Some((text, on)) = check {
            let title = NSString::from_str(&without_mnemonic(text));
            // SAFETY: 不接目標與動作，只在關掉之後讀狀態
            let b = unsafe { NSButton::checkboxWithTitle_target_action(&title, None, None, mtm) };
            b.setFrame(at(0));
            b.setState(if *on {
                NSControlStateValueOn
            } else {
                NSControlStateValueOff
            });
            view.addSubview(&b);
            out.check = Some(b);
        }
        if filters.len() > 1 {
            let popup = NSPopUpButton::initWithFrame_pullsDown(
                NSPopUpButton::alloc(mtm),
                at(rows - 1),
                false,
            );
            for f in filters {
                popup.addItemWithTitle(&NSString::from_str(&f.name));
            }
            popup.selectItemAtIndex(NSInteger::try_from(index).unwrap_or(0));
            let switch = Switch::new(mtm, panel.clone(), types);
            // SAFETY: `changed:` 收一個下拉清單，正是送出動作的那一個；`switch` 由 Extra 留到面板關掉之後
            unsafe {
                popup.setTarget(Some(&switch));
                popup.setAction(Some(sel!(changed:)));
            }
            view.addSubview(&popup);
            out.popup = Some(popup);
            out._switch = Some(switch);
        }
        panel.setAccessoryView(Some(&view));
        out
    }

    /// 最後選的檔案類型；沒有下拉清單時是一開始那一種。
    fn index(&self, first: usize) -> usize {
        self.popup.as_ref().map_or(first, |p| {
            usize::try_from(p.indexOfSelectedItem()).unwrap_or(first)
        })
    }

    fn checked(&self) -> bool {
        self.check
            .as_ref()
            .is_some_and(|c| c.state() == NSControlStateValueOn)
    }
}
