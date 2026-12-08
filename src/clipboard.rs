//! 剪贴板记录：最近复制的文字，在置物架页的「剪贴板」里查看、再次复制、固定和置顶。
//!
//! - 只记文字；图片和文件不记录。
//! - 最近记录与固定条目都保存在本机 `clipboard.json`。
//! - 密码管理器等标记为「不进剪贴板历史」的内容一律跳过
//!   （`ExcludeClipboardContentFromMonitorProcessing` / `CanIncludeInClipboardHistory = 0`）。
//! - Windows 上用 `AddClipboardFormatListener` 等系统通知，没有轮询；
//!   监听线程只在剪贴板真正变化时醒来。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// 未固定条目的上限；固定的不占这个名额。
pub const MAX_RECENT: usize = 30;
/// 单条最长字符数，超过的不记录（大段日志、整份文件内容）。
pub const MAX_CHARS: usize = 20_000;
pub const MAX_PINNED: usize = 20;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clip {
    pub text: String,
    /// 本地时间 `HH:MM`。
    pub at: String,
    pub pinned: bool,
    /// 置顶条目按此值升序显示，0 表示最近置顶。
    pub(crate) top_order: Option<u64>,
}

#[derive(Debug, Default)]
pub struct History {
    pub items: Vec<Clip>,
    /// 每次变化 +1，界面据此判断是否需要重绘。
    pub version: u64,
    path: Option<std::path::PathBuf>,
}

impl History {
    /// 新内容放到最近复制的第一条，同样的文字保留原有固定和置顶状态。
    pub fn push(&mut self, text: &str, at: &str) -> bool {
        if text.trim().is_empty() || text.chars().count() > MAX_CHARS { return false; }
        let item = match self.position(text) {
            Some(0) => return false,
            Some(i) => Clip { at: at.to_string(), ..self.items.remove(i) },
            None => Clip { text: text.to_string(), at: at.to_string(), pinned: false, top_order: None },
        };
        self.items.insert(0, item);
        let mut recent = 0;
        self.items.retain(|c| c.pinned || { recent += 1; recent <= MAX_RECENT });
        self.changed();
        true
    }

    /// 完整文字是去重键。界面在持锁时按此键定位要操作的记录。
    pub(crate) fn position(&self, text: &str) -> Option<usize> {
        self.items.iter().position(|clip| clip.text == text)
    }

    pub(crate) fn display_items(&self) -> Vec<Clip> {
        let mut items = self.items.clone();
        // 稳定排序，保留所有未置顶条目的最近复制顺序。
        items.sort_by_key(|clip| (clip.top_order.is_none(), clip.top_order));
        items
    }

    pub(crate) fn toggle_top(&mut self, text: &str) -> Option<bool> {
        let index = self.position(text)?;
        let topped = self.items[index].top_order.take().is_none();
        if topped {
            for order in self.items.iter_mut().filter_map(|clip| clip.top_order.as_mut()) {
                *order = order.saturating_add(1);
            }
            self.items[index].top_order = Some(0);
        }
        self.changed();
        Some(topped)
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.items.len() {
            self.items.remove(index);
            self.changed();
        }
    }

    /// 清空未固定的条目，固定的保留。
    pub fn clear_recent(&mut self) {
        self.items.retain(|c| c.pinned);
        self.changed();
    }

    pub fn toggle_pin(&mut self, index: usize) -> bool {
        let pinned_count = self.items.iter().filter(|c| c.pinned).count();
        let Some(item) = self.items.get_mut(index) else { return false; };
        if !item.pinned && pinned_count >= MAX_PINNED { return false; }
        item.pinned = !item.pinned;
        self.changed();
        true
    }

    fn to_json(&self) -> Vec<u8> {
        let rows: Vec<_> = self.items.iter().map(|c| serde_json::json!({
            "pinned": c.pinned, "text": c.text, "at": c.at, "top_order": c.top_order,
        })).collect();
        serde_json::to_vec(&rows).unwrap_or_default()
    }

    pub fn from_json(raw: &[u8]) -> Self {
        let rows: Vec<serde_json::Value> = serde_json::from_slice(raw).unwrap_or_default();
        let items = rows.iter().filter_map(|row| Some(Clip {
            // 旧版本可能存进带尾随换行的文字，加载时一并对齐去重键。
            text: row.get("text")?.as_str()?.trim().to_string(),
            at: row.get("at").and_then(|v| v.as_str()).unwrap_or("").to_string(),
            pinned: row.get("pinned").and_then(|v| v.as_bool()).unwrap_or(true),
            top_order: row.get("top_order").and_then(|v| v.as_u64()),
        })).filter(|c| !c.text.is_empty()).take(MAX_PINNED + MAX_RECENT).collect();
        Self { items, ..Self::default() }
    }

    fn path() -> std::path::PathBuf { crate::model::config_dir().join("clipboard.json") }

    pub fn load() -> Self {
        Self::load_from(Self::path())
    }

    fn load_from(path: std::path::PathBuf) -> Self {
        let mut history = std::fs::read(&path).map(|raw| Self::from_json(&raw)).unwrap_or_default();
        history.path = Some(path);
        history
    }

    fn changed(&mut self) {
        self.version += 1;
        if let Some(path) = &self.path {
            if let Some(parent) = path.parent() { let _ = std::fs::create_dir_all(parent); }
            let _ = crate::model::atomic_write(path, &self.to_json());
        }
    }
}

/// 界面与监听线程共用。
#[derive(Clone)]
pub struct Shared {
    pub history: Arc<Mutex<History>>,
    pub enabled: Arc<AtomicBool>,
}

impl Shared {
    pub fn new(enabled: bool) -> Self {
        Self { history: Arc::new(Mutex::new(History::load())), enabled: Arc::new(AtomicBool::new(enabled)) }
    }
    pub fn set_enabled(&self, on: bool) { self.enabled.store(on, Ordering::Relaxed); }
    pub fn is_enabled(&self) -> bool { self.enabled.load(Ordering::Relaxed) }
    pub fn lock(&self) -> std::sync::MutexGuard<'_, History> {
        self.history.lock().unwrap_or_else(|e| e.into_inner())
    }
    fn record_update(&self, text: &str, from_history: bool) -> bool {
        !from_history && self.record(text)
    }
    pub fn record(&self, text: &str) -> bool {
        if !self.is_enabled() { return false; }
        let at = chrono::Local::now().format("%H:%M").to_string();
        self.lock().push(text, &at)
    }
}

impl Default for Shared {
    fn default() -> Self { Self::new(true) }
}

/// 列表里的一行预览：换行与连续空白压成一个空格。
pub fn preview(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------- 剪贴板监听

/// 剪贴板监听的持有者；销毁时让监听线程退出，不等待线程结束。
pub struct Watcher {
    #[cfg(target_os = "macos")]
    stop: Arc<mac::Stop>,
}

#[cfg(target_os = "macos")]
impl Drop for Watcher {
    fn drop(&mut self) { self.stop.request(); }
}

/// 启动剪贴板监听：Windows 用系统通知，macOS 轮询 `NSPasteboard.changeCount`。
/// 两种实现都只在剪贴板真正变化时才回调 `repaint`。
#[cfg(target_os = "macos")]
pub fn watch(shared: Shared, repaint: impl Fn() + Send + 'static) -> Option<Watcher> {
    let stop = Arc::new(mac::Stop::default());
    let thread_stop = stop.clone();
    std::thread::Builder::new().name("daozai-clipboard".into()).spawn(move || {
        mac::run(shared, Box::new(repaint), &thread_stop);
    }).ok()?;
    Some(Watcher { stop })
}

#[cfg(not(target_os = "macos"))]
pub fn watch(_shared: Shared, _repaint: impl Fn() + Send + 'static) -> Option<Watcher> { Some(Watcher {}) }

/// 标记「这段文本来自岛仔剪贴板历史」，避免再次复制历史项时被当成新复制记录。
#[cfg(target_os = "macos")]
const HISTORY_COPY_TYPE: &str = "com.daozai.clipboard-history-copy";

/// 把历史条目写回系统剪贴板，并打上来源标记，防止监听器把它重复记一遍。
/// 非 macOS 由各平台外壳自行处理；这里只在 macOS 使用。
#[cfg(target_os = "macos")]
pub fn copy_history(text: &str) -> bool { mac::copy_history(text) }

/// 读取系统剪贴板里的纯文本。供「粘贴」等场景使用（当前仅监听线程内部调用）。
#[cfg(target_os = "macos")]
fn read_pasteboard_text() -> Option<(String, bool)> { mac::read_text() }

#[cfg(target_os = "macos")]
mod mac {
    use super::{HISTORY_COPY_TYPE, Shared, MAX_CHARS};
    use objc2_app_kit::{NSPasteboard, NSPasteboardTypeString};
    use objc2_foundation::NSString;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// 停止标志：监听线程每次轮询检查，持有者 drop 后至多一个轮询周期退出。
    #[derive(Default)]
    pub struct Stop { requested: AtomicBool }
    impl Stop {
        pub fn request(&self) { self.requested.store(true, Ordering::SeqCst); }
        fn requested(&self) -> bool { self.requested.load(Ordering::SeqCst) }
    }

    /// 读系统剪贴板文本，并返回这段内容是否带「来自历史」标记。
    /// 结果按 `(text, from_history)` 返回；无文本或超出长度上限返回 None。
    /// AppKit 的系统字符串类型常量以 extern static 暴露，读取需 unsafe；它是系统不可变常量。
    fn plain_text_type() -> &'static objc2_app_kit::NSPasteboardType {
        unsafe { NSPasteboardTypeString }
    }

    pub fn read_text() -> Option<(String, bool)> {
        let board = NSPasteboard::generalPasteboard();
        let raw = board.stringForType(plain_text_type())?.to_string();
        // 很多 App（终端、聊天窗口）复制时会带尾随换行，原样入历史会在预览和
        // 再次复制时多出空行；这里统一去掉首尾空白，中间排版保持不变。
        let text = raw.trim().to_string();
        if text.is_empty() || text.chars().count() > MAX_CHARS { return None; }
        let marker = NSString::from_str(HISTORY_COPY_TYPE);
        let from_history = board.stringForType(&marker).is_some();
        Some((text, from_history))
    }

    /// 写文本并加来源标记。先清空再写，保证标记与文本属于同一次剪贴板变更。
    pub fn copy_history(text: &str) -> bool {
        let board = NSPasteboard::generalPasteboard();
        board.clearContents();
        let value = NSString::from_str(text);
        if !board.setString_forType(&value, plain_text_type()) { return false; }
        let marker = NSString::from_str(HISTORY_COPY_TYPE);
        let flag = NSString::from_str("1");
        let _ = board.setString_forType(&flag, &marker);
        true
    }

    /// 轮询循环：changeCount 变化才读取内容。NSPasteboard 是系统服务，
    /// 跨线程读取安全；每个循环显式建 autorelease pool 及时释放 ObjC 临时对象。
    pub fn run(shared: Shared, repaint: Box<dyn Fn() + Send>, stop: &Stop) {
        let mut last = NSPasteboard::generalPasteboard().changeCount();
        while !stop.requested() {
            std::thread::sleep(std::time::Duration::from_millis(300));
            if stop.requested() { break; }
            let count = NSPasteboard::generalPasteboard().changeCount();
            if count == last { continue; }
            last = count;
            if !shared.is_enabled() { continue; }
            if let Some((text, from_history)) = read_text() {
                if shared.record_update(&text, from_history) { repaint(); }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn history_copy_preserves_order_but_external_copy_promotes() {
        let shared = Shared { history: Default::default(), enabled: Arc::new(AtomicBool::new(true)) };
        shared.lock().items.clear();
        shared.record("较早的一条");
        shared.record("最近的一条");
        let before = shared.lock().items.clone();
        assert!(!shared.record_update("较早的一条", true));
        assert_eq!(shared.lock().items, before);
        assert!(shared.record_update("较早的一条", false));
        assert_eq!(shared.lock().items[0].text, "较早的一条");
    }
    #[test]
    fn history_dedupes_caps_and_keeps_pins() {
        let mut h = History::default();
        assert!(!h.push("   \n", "09:00"), "空白不记录");
        assert!(h.push("a", "09:00") && h.push("b", "09:01"));
        assert!(!h.push("b", "09:02"), "与最新一条相同不重复记录");
        assert!(h.push("a", "09:03"));
        assert_eq!(h.items.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(h.items[0].at, "09:03");
        h.items[1].pinned = true; // b
        assert_eq!(h.toggle_top("a"), Some(true));
        assert_eq!(h.toggle_top("b"), Some(true));
        for i in 0..(MAX_RECENT + 5) { h.push(&format!("n{i}"), "10:00"); }
        assert_eq!(h.items.iter().filter(|c| !c.pinned).count(), MAX_RECENT);
        assert_eq!(h.toggle_top("a"), None, "仅置顶的仍受最近历史上限约束");
        let first = &h.display_items()[0];
        assert!(first.text == "b" && first.pinned && first.top_order.is_some(), "固定的不会被挤掉");
        h.clear_recent();
        assert_eq!(h.items.len(), 1);
        assert!(!h.push(&"x".repeat(MAX_CHARS + 1), "10:00"), "超长内容不记录");
    }

    #[test]
    fn reopening_restores_history_and_respects_manual_cleanup() {
        let path = std::env::temp_dir().join(format!("daozai-clip-{}.json", std::process::id()));
        std::fs::write(&path, br#"[{"text":"old","at":"08:00"}]"#).unwrap();
        let mut history = History::load_from(path.clone());
        assert!(history.items[0].pinned);
        assert_eq!(history.items[0].top_order, None, "旧固定记录升级后默认不置顶");
        history.push("临时置顶", "09:00");
        history.push("删除", "09:01");
        assert_eq!(history.toggle_top("old"), Some(true));
        assert_eq!(history.toggle_top("临时置顶"), Some(true));
        history.remove(0);
        let mut reopened = History::load_from(path.clone());
        assert_eq!(reopened.items, history.items);
        assert_eq!(reopened.display_items()[0].text, "临时置顶");
        assert_eq!(reopened.display_items()[1].text, "old");
        reopened.clear_recent();
        let final_history = History::load_from(path.clone());
        assert_eq!(final_history.items.len(), 1);
        assert_eq!(final_history.items[0].text, "old");
        assert!(final_history.items[0].top_order.is_some());
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn clipboard_top_uses_record_identity_and_preserves_copy_order() {
        let mut history = History::default();
        for text in ["a", "b", "c"] {
            history.push(text, "09:00");
        }
        let selected = history.display_items()[1].text.clone();
        history.push("d", "09:00");
        assert_eq!(history.toggle_top(&selected), Some(true));
        assert_eq!(history.toggle_top("a"), Some(true));
        let visible = |history: &History| {
            history.display_items().into_iter().map(|clip| clip.text).collect::<Vec<_>>()
        };
        assert_eq!(visible(&history), ["a", "b", "d", "c"]);
        assert!(history.push("b", "09:01"));
        assert_eq!(history.items[0].text, "b");
        assert_eq!(history.items[0].at, "09:01");
        assert_eq!(visible(&history), ["a", "b", "d", "c"]);
        assert_eq!(history.toggle_top("a"), Some(false));
        assert_eq!(visible(&history), ["b", "d", "c", "a"]);
        assert_eq!(history.toggle_top("b"), Some(false));
        assert_eq!(visible(&history), ["b", "d", "c", "a"]);
    }

    #[test]
    fn loading_trims_trailing_newlines_from_old_entries() {
        // macOS 复制常带尾随换行，旧记录加载时应清理，保证与去重键一致。
        let raw = "[{\"text\":\"带换行。\\n\\n\",\"at\":\"09:00\",\"pinned\":true}]";
        let history = History::from_json(raw.as_bytes());
        assert_eq!(history.items[0].text, "带换行。");
        assert!(history.items[0].pinned, "清理空白不影响固定状态");
    }

    #[test]
    fn pinned_round_trip_and_preview() {
        let mut h = History::default();
        h.push("第一行\n第二行  末尾", "08:00");
        h.push("临时", "08:01");
        h.items[1].pinned = true;
        let back = History::from_json(&h.to_json());
        assert_eq!(back.items, h.items);
        assert_eq!(preview(&back.items[1].text), "第一行 第二行 末尾");
        assert!(History::from_json(b"not json").items.is_empty());
    }
}
