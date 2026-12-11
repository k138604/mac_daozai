//! macOS 外壳适配层。
//!
//! 这个文件只在 macOS 目标编译，把原型 `tools/macos-shell-proto` 中验证过的
//! 窗口层级、刘海定位、菜单栏图标、单实例和 LaunchAgent 能力接进正式程序。
//! Windows 侧继续走 `native.rs` / `tray.rs`，两边互不干扰。
//!
//! 设计要点：
//! 1. eframe/winit 只负责创建透明无边框窗口与事件循环；原生窗口属性由 AppKit 设置。
//! 2. 岛体绘制仍由 `daozai::app::App` 完成，这里只改窗口在屏幕上的位置。
//! 3. macOS 的透明窗口仍会吞掉空白区域的点击，所以按岛体命中区动态切换
//!    `NSWindow.ignoresMouseEvents`：鼠标不在岛体上时整窗穿透，进入岛体时恢复交互。
//! 4. 单实例用数据目录文件锁；第二个实例写「激活请求」文件，由第一个实例下一帧读取。

#![cfg(target_os = "macos")]

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::{Arc, OnceLock};

use block2::RcBlock;
use eframe::egui::{self, Rect};
use eframe::Frame;
use fs2::FileExt;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSApplicationActivationPolicy, NSMainMenuWindowLevel, NSScreenSaverWindowLevel,
    NSEvent, NSScreen, NSView, NSWindow, NSWindowCollectionBehavior, NSWorkspace,
    NSWorkspaceDidWakeNotification, NSWorkspaceScreensDidWakeNotification,
};
use objc2_foundation::{
    NSNotification, NSNotificationName, NSObjectProtocol, NSPoint, NSRect, NSSize,
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

use daozai::model::{AutostartState, Dock};

/// 菜单栏菜单项标识。只处理这些 id，避免误收其它托盘组件的事件。
const TRAY_SETTINGS_ID: &str = "daozai.settings";
const TRAY_AUTOSTART_ID: &str = "daozai.autostart";
const TRAY_QUIT_ID: &str = "daozai.quit";
/// LaunchAgent 的 Label，同时也是 plist 文件名（不含扩展名）。
const LAUNCH_AGENT_LABEL: &str = "com.daozai.macos";
/// 底部停靠时与 Dock 上沿留出的空隙（逻辑点）。
const BOTTOM_MARGIN: f64 = 6.0;
/// 窗口距屏幕顶部的层级。3 是 winit 的 floating，压不住菜单栏；24 与菜单栏同级。
const WINDOW_LEVEL: isize = NSMainMenuWindowLevel;
/// 开启「全屏时显示」时使用的层级：高于浏览器全屏窗口，低于屏幕保护/系统遮挡层。
const FULLSCREEN_WINDOW_LEVEL: isize = NSScreenSaverWindowLevel + 1;

/// 是否需要把新的勾选状态写回原生菜单项。
///
/// 首次同步（尚无缓存值）或状态确实变化时返回 true；状态没变时跳过，避免每帧
/// 触发原生菜单更新。抽成纯函数便于在单测中覆盖，不依赖 AppKit。
fn should_update_checkbox(previous: Option<bool>, current: bool) -> bool {
    previous != Some(current)
}

/// 菜单栏点击后交给 `Shell` 处理的动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    /// 打开设置页。
    OpenSettings,
    /// 切换开机自启。
    SetAutostart(bool),
    /// 退出程序。
    Quit,
}

/// 单实例锁在进程内只获取一次。
///
/// `run()` 先获取并判断，正式的 `MacShell` 再复用同一把锁；用 `OnceLock` 避免
/// 渲染兜底重启 `run_native` 时重复获取导致自己把自己挡住。
static INSTANCE_LOCK: OnceLock<Option<Arc<File>>> = OnceLock::new();

/// 获取单实例锁。返回 `None` 表示已有实例持有锁。
pub fn acquire_instance_lock() -> Option<Arc<File>> {
    INSTANCE_LOCK
        .get_or_init(|| {
            let dir = daozai::model::config_dir();
            if std::fs::create_dir_all(&dir).is_err() {
                return None;
            }
            let path = dir.join("instance.lock");
            let Ok(file) = OpenOptions::new().create(true).write(true).open(path) else {
                return None;
            };
            // 文件锁随进程退出由系统释放，不需要手动删除锁文件。
            file.try_lock_exclusive().ok()?;
            Some(Arc::new(file))
        })
        .clone()
}

/// 取回已经持有的单实例锁，供 `MacShell` 保活。
pub fn instance_lock() -> Option<Arc<File>> {
    INSTANCE_LOCK.get().and_then(|lock| lock.clone())
}

/// 第二个实例写激活请求；第一个实例每帧轮询该文件。
pub fn request_activation(calendar: bool) {
    let path = daozai::model::config_dir().join("activate.request");
    let content = if calendar { "calendar" } else { "settings" };
    let _ = std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")));
    let _ = std::fs::write(path, content);
}

/// 取走并删除激活请求，返回是否要打开日历页。
pub fn take_activation_request() -> Option<bool> {
    let path = daozai::model::config_dir().join("activate.request");
    let content = std::fs::read_to_string(&path).ok()?;
    let _ = std::fs::remove_file(&path);
    Some(content.trim() == "calendar")
}

/// 把 XML 里的特殊字符转义，避免安装路径含 `&` 时 plist 失效。
fn xml_escape(input: &str) -> String {
    input
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// 生成 LaunchAgent plist。只指向当前可执行文件；正式打包成 .app 后路径仍是包内二进制。
fn launch_agent_plist(executable: &Path) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <plist version=\"1.0\"><dict>\n\
         <key>Label</key><string>{label}</string>\n\
         <key>ProgramArguments</key><array><string>{exe}</string></array>\n\
         <key>RunAtLoad</key><true/>\n\
         <key>KeepAlive</key><false/>\n\
         </dict></plist>\n",
        label = LAUNCH_AGENT_LABEL,
        exe = xml_escape(&executable.display().to_string()),
    )
}

/// LaunchAgent plist 的安装位置。
fn launch_agent_path() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join("Library/LaunchAgents")
        .join(format!("{LAUNCH_AGENT_LABEL}.plist"))
}

/// 读取开机自启状态：plist 存在即视为已启用。
pub fn autostart_status() -> AutostartState {
    if launch_agent_path().exists() {
        AutostartState::On
    } else {
        AutostartState::Off
    }
}

/// 安装或卸载 LaunchAgent。
pub fn set_autostart(on: bool) -> Result<(), String> {
    let path = launch_agent_path();
    if !on {
        let _ = std::process::Command::new("launchctl")
            .arg("unload")
            .arg(&path)
            .status();
        return std::fs::remove_file(&path).map_err(|e| e.to_string());
    }
    let executable = std::env::current_exe().map_err(|e| e.to_string())?;
    let parent = path.parent().ok_or_else(|| "无法确定 LaunchAgents 目录".to_owned())?;
    std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    std::fs::write(&path, launch_agent_plist(&executable)).map_err(|e| e.to_string())?;
    // 已经加载时 launchctl 会报错，忽略即可；plist 才是状态的唯一来源。
    let _ = std::process::Command::new("launchctl")
        .arg("load")
        .arg("-w")
        .arg(&path)
        .status();
    Ok(())
}

/// 用 AppKit 的 NSEvent 读取全局鼠标位置，并换算到 egui 使用的左上角坐标系。
///
/// `NSEvent::mouseLocation()` 给的是 AppKit 左下原点的全局坐标：屏幕顶部 y≈屏高，
/// 屏幕底部 y≈0。而 `logical_origin()` 和 egui 命中区都用左上角原点（顶部 y≈0）。
/// 因此必须按屏高翻转 y，否则鼠标停在顶部岛体上会得到 y≈1440 落在命中区外，
/// 只有移到底部时 y≈0 才误命中——这正是「移到岛上没反应、移到底部才有反应」的根因。
/// x 方向两者同向，直接取全局 x 即可，与 `logical_origin().x` 相减得到窗口内坐标。
pub fn desktop_cursor() -> Option<(i32, i32)> {
    let mtm = MainThreadMarker::new()?;
    let screen = NSScreen::mainScreen(mtm)?;
    let point = NSEvent::mouseLocation();
    let frame = screen.frame();
    Some((
        point.x.round() as i32,
        (frame.origin.y + frame.size.height - point.y).round() as i32,
    ))
}

/// macOS 外壳的原生状态，挂在 `Shell` 上随主窗口一起存活。
pub struct MacShell {
    /// eframe 启动后绑定的原生窗口；只在第一帧取一次。
    window: Option<Retained<NSWindow>>,
    /// 在正式设置窗口层级前读到的 winit 初始值，用于文档与诊断。
    initial_level: Option<isize>,
    /// AppKit 要求屏幕查询必须在主线程。
    mtm: Option<MainThreadMarker>,
    /// 菜单栏图标；drop 时自动移除。
    tray: Option<TrayIcon>,
    /// 自启动菜单项，切换后需要同步打勾状态。
    autostart_item: Option<CheckMenuItem>,
    /// 菜单栏是否已尝试创建过，失败时不逐帧重试。
    tray_attempted: bool,
    /// 保活单实例锁。
    instance_lock: Option<Arc<File>>,
    /// 无刘海机型上注入假安全区高度，用于复现顶部避让算法。
    fake_safe_top: Option<f64>,
    /// 上次定位参数；相同参数不重复调用 AppKit。
    placed_key: Option<(Dock, bool, f32, f32, f32, i32, i32, f64)>,
    /// 当前窗口是否处于「全屏置顶」层级，避免每帧重复 setLevel。
    fullscreen_level: Option<bool>,
    /// 当前是否已切换到 accessory 策略（隐藏 Dock 图标），避免每帧重复 setActivationPolicy。
    dock_hidden: Option<bool>,
    /// 当前是否允许窗口接收鼠标事件。
    ignores_mouse: bool,
    /// 菜单栏「开机启动」勾选的上次同步值。`set_checked` 会触发原生菜单更新，
    /// `autostart_status()` 每次都要访问磁盘，所以只在状态真变化时才做，避免每帧空转。
    tray_autostart_checked: Option<bool>,
    /// 系统睡眠/唤醒通知的观察者句柄。必须长期持有：一旦 drop，通知中心会自动注销观察，
    /// 之后系统唤醒就再没有外部事件能把停摆的事件循环唤醒。
    wake_observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
}

impl MacShell {
    /// 创建外壳状态。单实例锁由 `run()` 提前获取，这里只复用。
    pub fn new() -> Self {
        let fake_safe_top = std::env::var("M0_FAKE_SAFE_TOP")
            .ok()
            .and_then(|value| value.parse::<f64>().ok())
            .filter(|value| *value >= 0.0);
        Self {
            window: None,
            initial_level: None,
            mtm: MainThreadMarker::new(),
            tray: None,
            autostart_item: None,
            tray_attempted: false,
            instance_lock: instance_lock(),
            fake_safe_top,
            placed_key: None,
            fullscreen_level: None,
            dock_hidden: None,
            ignores_mouse: false,
            tray_autostart_checked: None,
            wake_observers: Vec::new(),
        }
    }

    /// 是否成功持有单实例锁（诊断用）。
    pub fn has_instance_lock(&self) -> bool {
        self.instance_lock.is_some()
    }

    /// 注册系统「睡眠后唤醒」与「屏幕唤醒」通知。
    ///
    /// eframe 的事件循环靠 `ControlFlow::WaitUntil(下一帧时刻)` 驱动，而下一帧时刻
    /// 是在每帧 `update()` 末尾安排的。macOS 睡眠时进程被挂起、定时器冻结；唤醒后
    /// 如果没有任何外部事件，循环就一直停在 WaitUntil 上——表现为时钟不走、CPU 归零、
    /// 鼠标移到岛上也没反应，正是待机恢复后卡死的现象。
    ///
    /// 这里在唤醒时从通知回调里请求一次重绘，把循环推动一帧；之后 `update()` 末尾的
    /// `schedule_repaint` 会重新接过后续帧的调度。egui 的 `Context` 是 `Send + Sync`，
    /// 通知回调可能不在主线程，调用 `request_repaint()` 是线程安全的。
    ///
    /// 观察者必须保存在 `self.wake_observers` 中长期持有，否则 drop 后系统会自动注销。
    pub fn install_wake_observers(&mut self, ctx: &egui::Context) {
        if !self.wake_observers.is_empty() {
            return;
        }
        let Some(_mtm) = self.mtm else {
            return;
        };
        let center = NSWorkspace::sharedWorkspace().notificationCenter();
        // 这两个通知名是 ObjC 导出的 extern static，读取必须放进 unsafe 块。
        let names: [&NSNotificationName; 2] = unsafe {
            [
                NSWorkspaceDidWakeNotification,
                NSWorkspaceScreensDidWakeNotification,
            ]
        };
        for name in names {
            let ctx = ctx.clone();
            // addObserverForName 要求 block 可 Send：捕获的只有线程安全的 egui Context。
            let block = RcBlock::new(move |_: NonNull<NSNotification>| {
                ctx.request_repaint();
            });
            let observer: Retained<ProtocolObject<dyn NSObjectProtocol>> = unsafe {
                center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
            };
            self.wake_observers.push(observer);
        }
    }

    /// 绑定原生窗口并做一次性初始化：置顶层级、无阴影、激活、创建菜单栏图标。
    pub fn bind_window(&mut self, frame: &mut Frame) {
        if self.window.is_some() {
            return;
        }
        let Ok(handle) = frame.window_handle() else {
            return;
        };
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return;
        };
        // raw-window-handle 给的是 NSView，真正的窗口要从 view.window 取。
        let view: &NSView = unsafe { &*(appkit.ns_view.as_ptr() as *const NSView) };
        let Some(window) = view.window() else {
            return;
        };
        // 必须在覆盖之前记录 winit 的默认值；M0 曾把自设的 24 误当成默认值。
        self.initial_level = Some(window.level());
        self.window = Some(window.clone());
        window.setLevel(WINDOW_LEVEL);
        window.setHasShadow(false);
        window.setOpaque(false);
        // 默认窗口只属于创建时的桌面/Space，切到其他桌面（或全屏 App）就看不到岛仔。
        // CanJoinAllSpaces 让窗口在所有桌面可见；IgnoresCycle 防止 Cmd+Tab 列举它；
        // FullScreenAuxiliary 让它在全屏 Space 上层继续显示。
        // macOS 15 (Sequoia) 起，winit 这类代码创建的窗口仅靠旧的 FullScreenAuxiliary
        // 会在其他 App 进入全屏 Space 时被系统隐藏。Apple 为「浮窗/系统覆盖层」新增了
        // CanJoinAllApplications，允许窗口加入其它 App 的全屏 Space。它与 Auxiliary、
        // Primary 互斥，所以这里只选它一个。是否真正盖在全屏窗口之上由层级决定：
        // 加入 Space 但不抬高层级 = 全屏时藏在后面（对应开关关闭）。
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces
                | NSWindowCollectionBehavior::Stationary
                | NSWindowCollectionBehavior::IgnoresCycle
                | NSWindowCollectionBehavior::FullScreenAuxiliary
                | NSWindowCollectionBehavior::CanJoinAllApplications,
        );

        // 命令行二进制没有 Info.plist，显式激活一次窗口才会真正上屏。
        if let Some(mtm) = self.mtm {
            NSApplication::sharedApplication(mtm).activate();
        }
        self.create_tray();
    }

    /// 创建菜单栏图标。必须在事件循环已经跑起来之后调用。
    fn create_tray(&mut self) {
        if self.tray_attempted {
            return;
        }
        self.tray_attempted = true;
        let icon_data = daozai::theme::app_icon();
        let Ok(icon) = Icon::from_rgba(
            (*icon_data).rgba.clone(),
            icon_data.width,
            icon_data.height,
        ) else {
            eprintln!("WARN: 无法创建菜单栏图标");
            return;
        };
        let menu = Menu::new();
        let settings = MenuItem::with_id(TRAY_SETTINGS_ID, "打开设置", true, None);
        let autostart = CheckMenuItem::with_id(
            TRAY_AUTOSTART_ID,
            "开机启动",
            true,
            autostart_status() == AutostartState::On,
            None,
        );
        let quit = MenuItem::with_id(TRAY_QUIT_ID, "退出", true, None);
        let item_added = menu.append(&settings)
            .and_then(|_| menu.append(&autostart))
            .and_then(|_| menu.append(&PredefinedMenuItem::separator()))
            .and_then(|_| menu.append(&quit));
        if let Err(error) = item_added {
            eprintln!("WARN: 无法创建菜单栏菜单：{error}");
            return;
        }
        match TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_tooltip("岛仔")
            .with_icon(icon)
            .build()
        {
            Ok(tray) => {
                self.tray = Some(tray);
                self.autostart_item = Some(autostart);
            }
            Err(error) => eprintln!("WARN: 无法创建菜单栏图标：{error}"),
        }
    }

    /// 读取菜单栏事件，同时同步自启动勾选状态。
    ///
    /// 勾选状态只在变化时写回：`autostart_status()` 要访问磁盘，`set_checked()` 会触发
    /// 原生菜单更新。每帧无条件做这两件事，在 60fps 下就是每秒 60 次磁盘查询和菜单重绘，
    /// 是长期运行时确认存在、又完全不必要的开销。
    pub fn poll_tray(&mut self) -> Vec<TrayEvent> {
        let mut events = Vec::new();
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            match event.id.as_ref() {
                TRAY_SETTINGS_ID => events.push(TrayEvent::OpenSettings),
                TRAY_AUTOSTART_ID => {
                    let on = autostart_status() != AutostartState::On;
                    events.push(TrayEvent::SetAutostart(on));
                }
                TRAY_QUIT_ID => events.push(TrayEvent::Quit),
                _ => {}
            }
        }
        let checked = autostart_status() == AutostartState::On;
        if should_update_checkbox(self.tray_autostart_checked, checked) {
            self.tray_autostart_checked = Some(checked);
            if let Some(item) = &self.autostart_item {
                item.set_checked(checked);
            }
        }
        events
    }

    /// 按 dock 设置把窗口放到屏幕上。
    ///
    /// `island_width` 是岛体有效宽度（egui 逻辑点），`window_width` / `window_height`
    /// 是含通知余量的完整画布尺寸；`scale` 是 `eframe::root_viewport_scale()`，
    /// `offset` 是 -1..=1 的沿边位置。AppKit 的 frame 单位是原生点，而 egui 的逻辑点
    /// 在开启主窗口缩放后会被 `scale` 除一次，所以这里必须把三者都乘回去。
    /// 按「全屏时显示」开关切换窗口层级。
    /// 开启时用高于浏览器全屏窗口的层级，关闭时回到菜单栏层级。
    /// 只在状态变化时调用 setLevel，避免每帧触发 AppKit 重排。
    fn apply_fullscreen_level(&mut self, show_on_fullscreen: bool) {
        if self.fullscreen_level == Some(show_on_fullscreen) {
            return;
        }
        let level = if show_on_fullscreen {
            FULLSCREEN_WINDOW_LEVEL
        } else {
            WINDOW_LEVEL
        };
        // 借用限定在块内：setLevel 完成后再改状态字段，避开借用冲突。
        if self.window.is_none() {
            return;
        }
        self.window.as_ref().expect("window checked above").setLevel(level);
        self.fullscreen_level = Some(show_on_fullscreen);
    }

    /// 按「隐藏 Dock 图标」开关切换 NSApplication 的激活策略。
    ///
    /// `accessory`（LSUIElement）让 App 不出现在 Dock 和 Cmd+Tab，只保留菜单栏图标；
    /// 同时这是 macOS 15+ 上让窗口稳定浮在浏览器全屏窗口之上的关键——普通 regular
    /// App 的全屏 Space 会隐藏第三方窗口，accessory App 的窗口则被保留。
    /// 只在状态变化时调用，避免每帧触发 AppKit 重排。
    fn apply_dock_policy(&mut self, hide_dock: bool) {
        if self.dock_hidden == Some(hide_dock) {
            return;
        }
        let Some(mtm) = self.mtm else {
            return;
        };
        let app = NSApplication::sharedApplication(mtm);
        let policy = if hide_dock {
            NSApplicationActivationPolicy::Accessory
        } else {
            NSApplicationActivationPolicy::Regular
        };
        // 已经是目标策略时只更新缓存，不重复调用 AppKit（setActivationPolicy 对
        // 相同策略也可能返回 false，避免误报警告与每帧的窗口重排）。
        if app.activationPolicy() == policy {
            self.dock_hidden = Some(hide_dock);
            return;
        }
        let ok = app.setActivationPolicy(policy);
        if ok {
            self.dock_hidden = Some(hide_dock);
            // 策略切换后窗口可能被移到后面，重新激活一次保证岛仔仍在最上层。
            if let Some(window) = self.window.as_ref() {
                window.makeKeyAndOrderFront(None);
            }
            app.activate();
        } else {
            eprintln!("WARN: 无法切换 Dock 显示策略（hide={hide_dock}）");
        }
    }

    /// 顶部按刘海安全区避让，底部按 visibleFrame 避开 Dock。
    pub fn place(
        &mut self,
        dock: Dock,
        avoid_top_bar: bool,
        island_width: f32,
        window_width: f32,
        window_height: f32,
        scale: f32,
        offset: f32,
        show_on_fullscreen: bool,
        hide_dock: bool,
    ) -> bool {
        // 层级与激活策略切换独立于定位缓存：即使位置参数没变，改开关也要立即生效。
        // 必须在下面借用 self.window 之前调用，避免借用冲突。
        self.apply_fullscreen_level(show_on_fullscreen);
        self.apply_dock_policy(hide_dock);
        let (Some(window), Some(mtm)) = (self.window.as_ref(), self.mtm) else {
            return false;
        };
        let Some(screen) = NSScreen::mainScreen(mtm) else {
            return false;
        };
        let frame = screen.frame();
        let visible = screen.visibleFrame();
        let safe_top = self.fake_safe_top.unwrap_or_else(|| screen.safeAreaInsets().top);
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let offset = if offset.is_finite() { offset.clamp(-1.0, 1.0) } else { 0.0 };
        let width = window_width * scale;
        let height = window_height * scale;
        let key = (
            dock,
            avoid_top_bar,
            island_width,
            window_width,
            window_height,
            (scale * 10000.0).round() as i32,
            (offset * 10000.0).round() as i32,
            safe_top + frame.size.width + frame.size.height + visible.origin.y,
        );
        if self.placed_key == Some(key) {
            return true;
        }
        self.placed_key = Some(key);

        // 岛体中心在完整画布中点是 island_width/2；缩放后换成 AppKit 点要乘 scale。
        let island_half = island_width as f64 * scale as f64 / 2.0;
        // 与 Windows 的 island_travel 同口径：展开面板完整留在屏幕内所需的最大位移。
        let travel = (frame.size.width / 2.0
            - daozai::display_layout::ISLAND_HALF_EXTENT as f64 * scale as f64)
            .max(0.0);
        let shift = travel * offset as f64;
        // 岛体绘制在画布左侧 WIN_W 的中点，不是整个透明画布的中点。
        let x = frame.origin.x + (frame.size.width / 2.0 - island_half + shift);
        let y = match dock {
            Dock::Top => {
                let top = if avoid_top_bar {
                    frame.origin.y + frame.size.height - safe_top
                } else {
                    frame.origin.y + frame.size.height
                };
                top - height as f64
            }
            // 岛体在窗口底部；visibleFrame 已经扣掉菜单栏与 Dock。
            // 左右停靠首版不支持，先复用顶部逻辑，避免窗口跑到屏幕外。
            Dock::Bottom => visible.origin.y + BOTTOM_MARGIN,
            Dock::Left | Dock::Right => frame.origin.y + frame.size.height - height as f64,
        };
        window.setFrame_display(
            NSRect {
                origin: NSPoint { x, y },
                size: NSSize { width: width as f64, height: height as f64 },
            },
            true,
        );
        true
    }

    /// 窗口原点换算到 egui 使用的左上角坐标系（逻辑点）。
    pub fn logical_origin(&self) -> Option<egui::Pos2> {
        let window = self.window.as_ref()?;
        let mtm = self.mtm?;
        let screen = NSScreen::mainScreen(mtm)?;
        let frame = window.frame();
        let screen_frame = screen.frame();
        Some(egui::pos2(
            frame.origin.x as f32,
            (screen_frame.origin.y + screen_frame.size.height
                - frame.origin.y
                - frame.size.height) as f32,
        ))
    }

    /// 当前屏幕在窗口坐标系中的矩形，供界面浮层避开屏幕边缘。
    pub fn screen_rect(&self) -> Option<Rect> {
        let origin = self.logical_origin()?;
        let mtm = self.mtm?;
        let screen = NSScreen::mainScreen(mtm)?;
        let frame = screen.frame();
        Some(Rect::from_min_size(
            egui::pos2(
                frame.origin.x as f32 - origin.x,
                (frame.origin.y + frame.size.height) as f32 - origin.y - frame.size.height as f32,
            ),
            egui::vec2(frame.size.width as f32, frame.size.height as f32),
        ))
    }

    /// 根据岛体命中区和全局鼠标位置切换窗口穿透。
    ///
    /// 透明窗口的空白区域默认会吞掉点击；鼠标不在岛体上时整窗穿透，
    /// 进入岛体后恢复交互，这样 960×394 的透明画布不会挡住桌面。
    pub fn update_mouse_passthrough(&mut self, hit: Option<Rect>, cursor: Option<(i32, i32)>) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let origin = self.logical_origin();
        let scale = eframe::root_viewport_scale();
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        let empty = hit
            .zip(cursor)
            .zip(origin)
            .is_none_or(|((rect, (x, y)), origin)| {
                !rect.contains(egui::pos2(
                    (x as f32 - origin.x) / scale,
                    (y as f32 - origin.y) / scale,
                ))
            });
        // 只在显式开启诊断时输出，便于在实机上核对悬停命中区的坐标换算。
        if std::env::var_os("DAOZAI_MAC_DEBUG").is_some() {
            eprintln!("MAC hit={hit:?} cursor={cursor:?} origin={origin:?} ignores={empty}");
        }
        if empty == self.ignores_mouse {
            return;
        }
        self.ignores_mouse = empty;
        window.setIgnoresMouseEvents(empty);
    }

    /// 激活已有窗口（第二个实例的激活请求由 `Shell` 收到后调用）。
    pub fn activate(&self) {
        if let Some(window) = self.window.as_ref() {
            window.makeKeyAndOrderFront(None);
        }
        if let Some(mtm) = self.mtm {
            NSApplication::sharedApplication(mtm).activate();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checkbox_written_only_on_first_sync_or_state_change() {
        // 首帧必须同步一次，让菜单反映真实状态。
        assert!(should_update_checkbox(None, false));
        assert!(should_update_checkbox(None, true));
        // 状态没变：每帧都在跑的轮询不应重复写回原生菜单。
        assert!(!should_update_checkbox(Some(false), false));
        assert!(!should_update_checkbox(Some(true), true));
        // 状态翻转：立即写回。
        assert!(should_update_checkbox(Some(false), true));
        assert!(should_update_checkbox(Some(true), false));
    }

    #[test]
    fn launch_agent_plist_uses_current_executable_and_escapes_path() {
        let path = Path::new("/tmp/Daozai & Friends/岛仔");
        let plist = launch_agent_plist(path);
        assert!(plist.contains(LAUNCH_AGENT_LABEL));
        assert!(plist.contains("Daozai &amp; Friends"));
        assert!(plist.contains("<key>RunAtLoad</key><true/>"));
        assert!(!plist.contains("<key>KeepAlive</key><true/>"));
    }

    #[test]
    fn activation_request_round_trip() {
        let path = daozai::model::config_dir().join("activate.request");
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        let _ = std::fs::remove_file(&path);
        assert_eq!(take_activation_request(), None);
        request_activation(true);
        assert_eq!(take_activation_request(), Some(true));
        request_activation(false);
        assert_eq!(take_activation_request(), Some(false));
    }
}
