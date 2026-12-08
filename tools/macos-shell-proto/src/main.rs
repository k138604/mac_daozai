//! M1 原型：在 M0 验证过的窗口外壳上，继续验证 macOS 正式版需要的五项基础能力。
//!
//! 1. 注册系统中文字体，解决 egui 默认字体「中文全是方框」的问题；
//! 2. 用 NSStatusItem 创建菜单栏图标和「打开设置 / 退出」菜单；
//! 3. 用数据目录里的文件锁做单实例，不让第二个进程重复启动；
//! 4. 计算 macOS 数据目录（~/Library/Application Support/<app>）；
//! 5. 生成 LaunchAgent plist，为开机自启做准备（探针只生成不安装）。
//!
//! 窗口层级、穿透与刘海定位的验证逻辑保留自 M0。
//! 操作：L 切层级，P 切鼠标穿透，S 切对齐方式，Q 或菜单栏「退出」关闭。
//! `--probe` 跑完所有断言后自动退出，输出 PROBE_OK / PROBE_FAIL。

#[cfg(not(target_os = "macos"))]
compile_error!("这个原型只允许在 macOS 上编译");

use std::fs::{File, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, Vec2};
use fs2::FileExt;
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSFloatingWindowLevel, NSMainMenuWindowLevel, NSStatusWindowLevel, NSView,
    NSWindow, NSWindowLevel,
};
use objc2_app_kit::NSScreen;
use objc2_foundation::{NSPoint, NSRect, NSSize};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

/// 中文字体是否注册成功。eframe 的创建回调拿不到 App 实例，用静态标记传给探针。
static CJK_FONT_READY: AtomicBool = AtomicBool::new(false);

/// 原型使用的应用标识，正式版换成真实 bundle id。
const APP_ID: &str = "com.daozai.macos.proto";
const TRAY_SETTINGS_ID: &str = "daozai.settings";
const TRAY_QUIT_ID: &str = "daozai.quit";

/// 参与实测的窗口层级。数值来自 objc2-app-kit 的常量定义。
const LEVELS: [(&str, NSWindowLevel); 4] = [
    ("floating (3)", NSFloatingWindowLevel),
    ("mainMenu (24)", NSMainMenuWindowLevel),
    ("statusBar (25)", NSStatusWindowLevel),
    ("veryHigh (100)", 100),
];

/// 首版只做顶部和底部；左右停靠需要全局鼠标钩子，见技术方案。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dock {
    Top,
    Bottom,
}

impl Dock {
    fn label(self) -> &'static str {
        match self {
            Dock::Top => "顶部",
            Dock::Bottom => "底部",
        }
    }
}

/// 收起 / 展开时的岛体尺寸（逻辑点）。
const COLLAPSED_SIZE: (f64, f64) = (320.0, 82.0);
const EXPANDED_SIZE: (f64, f64) = (320.0, 210.0);
/// 底部停靠时与 Dock 上沿之间留的空隙。
const BOTTOM_MARGIN: f64 = 6.0;
/// 鼠标移出后延迟收起，避免展开瞬间因尺寸变化误判。
const COLLAPSE_GRACE: Duration = Duration::from_millis(250);

/// macOS 应用数据目录：~/Library/Application Support/<APP_ID>。
fn data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join(APP_ID)
}

/// LaunchAgent plist 的落点。探针只生成内容并打印，不写入用户目录。
fn launch_agent_path() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    home.join("Library/LaunchAgents")
        .join(format!("{APP_ID}.plist"))
}

/// 生成自启动 plist。ProgramArguments 指向当前可执行文件，正式版换成 .app 里的二进制。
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
        label = APP_ID,
        exe = executable.display()
    )
}

/// 在数据目录里拿独占文件锁。锁文件随进程退出由系统释放，无需手动清理。
fn acquire_instance_lock(dir: &Path) -> Option<File> {
    std::fs::create_dir_all(dir).ok()?;
    let path = dir.join("instance.lock");
    let file = OpenOptions::new().create(true).write(true).open(path).ok()?;
    file.try_lock_exclusive().ok()?;
    Some(file)
}

/// 给 egui 注册中文字体。
///
/// Arial Unicode.ttf 是 macOS 自带的真 TTF（不是 TTC），ab_glyph 能直接解析。
/// 作为 Proportional / Monospace 的**后备**字体追加，保持拉丁字形仍是 egui 默认值。
fn install_cjk_font(ctx: &egui::Context) -> bool {
    let candidates = [
        "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        "/System/Library/Fonts/STHeiti Medium.ttc",
    ];
    for path in candidates {
        let Ok(bytes) = std::fs::read(path) else {
            continue;
        };
        let mut fonts = egui::FontDefinitions::default();
        let data = Arc::new(egui::FontData::from_owned(bytes));
        fonts.font_data.insert("dao-cjk".to_owned(), data);
        for family in [
            egui::FontFamily::Proportional,
            egui::FontFamily::Monospace,
        ] {
            if let Some(names) = fonts.families.get_mut(&family) {
                names.push("dao-cjk".to_owned());
            }
        }
        ctx.set_fonts(fonts);
        CJK_FONT_READY.store(true, Ordering::Relaxed);
        println!("FONT loaded from {path}");
        return true;
    }
    println!("FONT not found");
    false
}

/// 生成一个 16×16 的橙色圆点作为菜单栏图标，避免引入图片资源。
fn tray_icon_bytes() -> Vec<u8> {
    let mut rgba = Vec::with_capacity(16 * 16 * 4);
    for y in 0..16usize {
        for x in 0..16usize {
            let dx = x as f32 - 7.5;
            let dy = y as f32 - 7.5;
            if dx * dx + dy * dy <= 42.0 {
                rgba.extend_from_slice(&[255, 149, 46, 255]);
            } else {
                rgba.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    rgba
}

/// 创建菜单栏图标与菜单。必须在事件循环已经跑起来之后调用。
fn create_tray() -> Result<TrayIcon, Box<dyn std::error::Error>> {
    let icon = Icon::from_rgba(tray_icon_bytes(), 16, 16)?;
    let menu = Menu::new();
    let settings = MenuItem::with_id(TRAY_SETTINGS_ID, "打开设置", true, None);
    let quit = MenuItem::with_id(TRAY_QUIT_ID, "退出", true, None);
    menu.append(&settings)?;
    menu.append(&PredefinedMenuItem::separator())?;
    menu.append(&quit)?;
    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("岛仔 M1 原型")
        .with_icon(icon)
        .build()?;
    Ok(tray)
}

struct Proto {
    /// eframe 启动后拿到的原生窗口；只在第一帧绑定一次。
    window: Option<Retained<NSWindow>>,
    /// 在原型自己改层级之前读到的 winit 初始层级，避免把自设值误当成默认值。
    initial_level: Option<NSWindowLevel>,
    /// AppKit 的主线程标记，NSScreen 的 API 要求在主线程调用。
    mtm: Option<MainThreadMarker>,
    level_index: usize,
    passthrough: bool,
    /// true 时把岛体顶部对齐到刘海安全区下沿，false 时对齐到屏幕物理顶部。
    align_to_safe_area: bool,
    /// 本机是无刘海的 Mac mini，用环境变量注入假安全区高度来验证定位算法。
    fake_safe_top: Option<f64>,
    /// --probe 时跑完断言自动退出，便于命令行复现验证。
    probe: bool,
    probe_done: bool,
    /// 持有菜单栏图标，掉 drop 就会从菜单栏消失。
    tray: Option<TrayIcon>,
    /// 持有文件锁，保证第二个实例无法拿到同一个锁。
    instance_lock: Option<File>,
    data_dir: PathBuf,
    executable: PathBuf,
    /// 顶部 / 底部停靠，按 D 切换。
    dock: Dock,
    /// 鼠标移入展开、移出收起。
    expanded: bool,
    /// 记录指针离开的时刻，用于收起延时。
    pointer_left_at: Option<Instant>,
    info: String,
}

impl Proto {
    fn new() -> Self {
        let fake_safe_top = std::env::var("M0_FAKE_SAFE_TOP")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| *v >= 0.0);
        let probe = std::env::args().any(|arg| arg == "--probe");
        let data_dir = data_dir();
        let instance_lock = acquire_instance_lock(&data_dir);
        let executable = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("unknown"));
        if instance_lock.is_none() {
            eprintln!("WARN: 单实例锁获取失败，可能已有实例在运行");
        }
        Self {
            window: None,
            initial_level: None,
            mtm: MainThreadMarker::new(),
            level_index: 1,
            passthrough: false,
            align_to_safe_area: false,
            fake_safe_top,
            probe,
            probe_done: false,
            tray: None,
            instance_lock,
            data_dir,
            executable,
            dock: Dock::Top,
            expanded: false,
            pointer_left_at: None,
            info: "等待窗口就绪".into(),
        }
    }

    /// 当前停靠形态下的岛体尺寸（逻辑点）。
    fn island_size(&self) -> (f64, f64) {
        if self.expanded {
            EXPANDED_SIZE
        } else {
            COLLAPSED_SIZE
        }
    }

    /// 从 egui 给的原生句柄回溯到 NSWindow。
    ///
    /// raw-window-handle 的 AppKit 句柄给的是 NSView 而不是 NSWindow，
    /// 所以要先在 Objective-C 侧取 view.window。
    fn bind_window(&mut self, frame: &mut eframe::Frame) {
        if self.window.is_some() {
            return;
        }
        let Ok(handle) = frame.window_handle() else {
            return;
        };
        let RawWindowHandle::AppKit(appkit) = handle.as_raw() else {
            return;
        };
        let view: &NSView = unsafe { &*(appkit.ns_view.as_ptr() as *const NSView) };
        let Some(window) = view.window() else {
            return;
        };
        // 必须先记下 winit 设的层级，下面的 apply_window_state() 会立刻覆盖它。
        self.initial_level = Some(window.level());
        self.window = Some(window);
        // 命令行二进制没有 Info.plist，窗口默认不会真正上屏；显式激活一次。
        // 正式版打包成 .app 后不需要这一步。
        if let Some(mtm) = self.mtm {
            NSApplication::sharedApplication(mtm).activate();
        }
        self.apply_window_state();

        // 事件循环已运行，此时创建菜单栏图标最稳妥。
        match create_tray() {
            Ok(tray) => {
                println!("TRAY created");
                self.tray = Some(tray);
            }
            Err(err) => println!("TRAY failed: {err}"),
        }
    }

    /// 把当前参数一次性应用到原生窗口。每次切换选项后重新调用。
    fn apply_window_state(&mut self) {
        let Some(window) = self.window.as_ref() else {
            return;
        };
        let Some(mtm) = self.mtm else {
            return;
        };

        window.setLevel(LEVELS[self.level_index].1);
        window.setIgnoresMouseEvents(self.passthrough);
        window.setHasShadow(false);
        window.setOpaque(false);

        // 岛体尺寸使用点（逻辑像素），Retina 下 AppKit 会自动换算成像素。
        let (width, height) = self.island_size();

        let screen_info: String;
        if let Some(screen) = NSScreen::mainScreen(mtm) {
            let frame = screen.frame();
            let visible = screen.visibleFrame();
            // 有物理刘海时用系统值；Mac mini 上用环境变量注入假值做算法验证。
            let safe_top = self.fake_safe_top.unwrap_or_else(|| screen.safeAreaInsets().top);
            screen_info = format!(
                "主屏 {:.0}×{:.0}，安全区上沿 {:.0}，可见区高 {:.0}",
                frame.size.width,
                frame.size.height,
                safe_top,
                visible.size.height
            );

            // Cocoa 的全局坐标原点在左下角，winit 的窗口坐标是左上角系，
            // 转换全部集中在这里，避免散落算术。
            let x = frame.origin.x + (frame.size.width - width) / 2.0;
            let y = match self.dock {
                Dock::Top => {
                    let top = if self.align_to_safe_area {
                        frame.origin.y + frame.size.height - safe_top
                    } else {
                        frame.origin.y + frame.size.height
                    };
                    top - height
                }
                // visibleFrame 已经扣掉菜单栏和 Dock，底部对齐时再留一点空隙。
                Dock::Bottom => visible.origin.y + BOTTOM_MARGIN,
            };
            // 停靠和展开都会改尺寸，用 setFrame 一次性改好，避免闪一下。
            window.setFrame_display(
                NSRect {
                    origin: NSPoint { x, y },
                    size: NSSize { width, height },
                },
                true,
            );
        } else {
            screen_info = "未取到主屏".into();
            window.setFrame_display(
                NSRect {
                    origin: window.frame().origin,
                    size: NSSize { width, height },
                },
                true,
            );
        }

        self.info = format!(
            "{}\n层级 {} · 穿透 {} · 对齐 {} · 停靠 {} · {}",
            screen_info,
            LEVELS[self.level_index].0,
            if self.passthrough { "开" } else { "关" },
            if self.align_to_safe_area { "安全区" } else { "屏幕顶" },
            self.dock.label(),
            if self.expanded { "展开" } else { "收起" }
        );
    }

    /// 命令行探针：把实机可读的原生状态逐项打印出来，并对关键参数做断言。
    ///
    /// 这台机器是 Mac mini M4 + 5K 外接屏，没有物理刘海；用 M0_FAKE_SAFE_TOP
    /// 注入安全区高度来验证「顶部对齐安全区下沿」这段定位算法。
    fn run_probe(&mut self, ctx: &egui::Context) {
        let mut failures = Vec::new();
        let Some(window) = self.window.clone() else {
            println!("PROBE_FAIL: 没有拿到原生窗口");
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        };

        if let Some(mtm) = self.mtm {
            if let Some(screen) = NSScreen::mainScreen(mtm) {
                let frame = screen.frame();
                let visible = screen.visibleFrame();
                println!(
                    "SCREEN frame={:.0}x{:.0} origin=({:.0},{:.0}) visible_h={:.0} real_safe_top={:.0}",
                    frame.size.width,
                    frame.size.height,
                    frame.origin.x,
                    frame.origin.y,
                    visible.size.height,
                    screen.safeAreaInsets().top
                );
            }
        }

        // 读取绑定窗口时保存的初始层级。这里不能再读 window.level()，
        // 因为 apply_window_state() 已经把它设成 24 了。
        println!(
            "INITIAL level (winit with_always_on_top, before our setLevel) -> {:?}",
            self.initial_level
        );

        // 四个层级逐个设置并读回，确认 AppKit 真的接受这些值。
        for (name, level) in LEVELS {
            window.setLevel(level);
            let actual = window.level();
            println!("LEVEL {} -> {}", name, actual);
            if actual != level {
                failures.push(format!("层级 {} 设置后读回 {}", name, actual));
            }
        }
        self.level_index = 1;
        window.setLevel(LEVELS[1].1);

        window.setIgnoresMouseEvents(true);
        println!("PASSTHROUGH on -> {}", window.ignoresMouseEvents());
        if !window.ignoresMouseEvents() {
            failures.push("鼠标穿透开启失败".into());
        }
        window.setIgnoresMouseEvents(false);
        println!("PASSTHROUGH off -> {}", window.ignoresMouseEvents());
        if window.ignoresMouseEvents() {
            failures.push("鼠标穿透关闭失败".into());
        }
        self.passthrough = false;

        println!(
            "WINDOW opaque={} shadow={}",
            window.isOpaque(),
            window.hasShadow()
        );
        if window.isOpaque() || window.hasShadow() {
            failures.push("透明/无阴影设置失败".into());
        }

        // 分别验证「贴屏幕顶」和「贴刘海下沿」两种定位。
        for fake in [None, Some(47.0_f64)] {
            self.fake_safe_top = fake;
            for align in [false, true] {
                self.align_to_safe_area = align;
                self.apply_window_state();
                let rect = window.frame();
                println!(
                    "POSITION fake_safe={:?} align={} origin=({:.0},{:.0}) size={:.0}x{:.0} info={}",
                    fake,
                    align,
                    rect.origin.x,
                    rect.origin.y,
                    rect.size.width,
                    rect.size.height,
                    self.info.replace('\n', " | ")
                );
                if (rect.size.width - 320.0).abs() > 1.0 || (rect.size.height - 82.0).abs() > 1.0 {
                    failures.push(format!("窗口尺寸异常 {:?}", rect.size));
                }
            }
        }

        // M1 新增：顶部 / 底部停靠与展开 / 收起尺寸。
        for dock in [Dock::Top, Dock::Bottom] {
            self.dock = dock;
            for expanded in [false, true] {
                self.expanded = expanded;
                self.apply_window_state();
                let rect = window.frame();
                println!(
                    "DOCK {} expanded={} origin=({:.0},{:.0}) size={:.0}x{:.0}",
                    dock.label(),
                    expanded,
                    rect.origin.x,
                    rect.origin.y,
                    rect.size.width,
                    rect.size.height
                );
                let expected = self.island_size();
                if (rect.size.width - expected.0).abs() > 1.0
                    || (rect.size.height - expected.1).abs() > 1.0
                {
                    failures.push(format!("停靠 {} 展开={} 尺寸异常", dock.label(), expanded));
                }
            }
        }
        self.dock = Dock::Top;
        self.expanded = false;
        self.apply_window_state();

        // M1 新增能力：字体、托盘、单实例、数据目录、自启动配置。
        let font_ready = CJK_FONT_READY.load(Ordering::Relaxed);
        println!("FONT_READY {font_ready}");
        if !font_ready {
            failures.push("中文字体未注册".into());
        }

        let tray_ready = self.tray.is_some();
        println!("TRAY_READY {tray_ready}");
        if !tray_ready {
            failures.push("菜单栏图标未创建".into());
        }

        let locked = self.instance_lock.is_some();
        println!("SINGLE_INSTANCE locked={locked} dir={}", self.data_dir.display());
        if !locked {
            failures.push("单实例锁获取失败".into());
        }

        let agent_path = launch_agent_path();
        let plist = launch_agent_plist(&self.executable);
        println!("LAUNCH_AGENT path={} bytes={}", agent_path.display(), plist.len());
        if !plist.contains(&format!("<string>{APP_ID}</string>"))
            || !plist.contains(&self.executable.display().to_string())
        {
            failures.push("LaunchAgent plist 内容不完整".into());
        }

        if failures.is_empty() {
            println!("PROBE_OK");
        } else {
            println!("PROBE_FAIL: {}", failures.join("; "));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

impl eframe::App for Proto {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.bind_window(frame);
        ctx.request_repaint_after(Duration::from_secs(1));

        // 菜单栏菜单事件。id 匹配自己的菜单项，避免误处理其它托盘的事件。
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            match event.id.as_ref() {
                TRAY_SETTINGS_ID => self.info.push_str("\n[菜单] 打开设置"),
                TRAY_QUIT_ID => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                _ => {}
            }
        }

        if self.probe && !self.probe_done {
            self.probe_done = true;
            self.run_probe(ctx);
            return;
        }

        // 鼠标移入展开、移出收起。离开时加一点宽限，避免展开瞬间尺寸变化误判。
        let mut shape_changed = false;
        if ctx.is_pointer_over_area() {
            self.pointer_left_at = None;
            if !self.expanded {
                self.expanded = true;
                shape_changed = true;
            }
        } else if self.expanded {
            if self.pointer_left_at.is_none() {
                self.pointer_left_at = Some(Instant::now());
            }
            if self
                .pointer_left_at
                .is_some_and(|left_at| left_at.elapsed() >= COLLAPSE_GRACE)
            {
                self.expanded = false;
                self.pointer_left_at = None;
                shape_changed = true;
            }
        }

        let input = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::L),
                i.key_pressed(egui::Key::P),
                i.key_pressed(egui::Key::S),
                i.key_pressed(egui::Key::D),
                i.key_pressed(egui::Key::Q),
            )
        });
        if input.0 {
            self.level_index = (self.level_index + 1) % LEVELS.len();
            self.apply_window_state();
        }
        if input.1 {
            self.passthrough = !self.passthrough;
            self.apply_window_state();
        }
        if input.2 {
            self.align_to_safe_area = !self.align_to_safe_area;
            self.apply_window_state();
        }
        if input.3 {
            self.dock = match self.dock {
                Dock::Top => Dock::Bottom,
                Dock::Bottom => Dock::Top,
            };
            shape_changed = true;
        }
        if input.4 {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if shape_changed {
            let (width, height) = self.island_size();
            self.apply_window_state();
            // AppKit 已经改过 frame，这里同步 egui 内部的视口尺寸，保持布局一致。
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
                width as f32,
                height as f32,
            )));
        }

        let now = chrono::Local::now().format("%H:%M:%S").to_string();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let rect = ui.max_rect().shrink(2.0);
                ui.painter().rect_filled(
                    rect,
                    egui::CornerRadius::same(24),
                    Color32::from_rgba_premultiplied(18, 18, 22, 245),
                );
                ui.allocate_space(Vec2::new(0.0, 8.0));
                ui.vertical_centered(|ui| {
                    ui.add_space(6.0);
                    ui.label(
                        egui::RichText::new(&now)
                            .size(22.0)
                            .color(Color32::WHITE),
                    );
                    ui.label(
                        egui::RichText::new(&self.info)
                            .size(10.0)
                            .color(Color32::from_gray(190)),
                    );
                    if self.expanded {
                        ui.add_space(2.0);
                        ui.label(
                            egui::RichText::new("鼠标移开收起 · D 切换顶部/底部停靠")
                                .size(10.0)
                                .color(Color32::from_gray(190)),
                        );
                    }
                    ui.add_space(2.0);
                    if ui.small_button("退出").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
    }
}

/// 用指定渲染后端跑一次。eframe 在上下文创建失败时会返回 Err，调用方据此兜底。
fn run_with(renderer: eframe::Renderer) -> eframe::Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("岛仔 M1 原型")
        .with_inner_size([COLLAPSED_SIZE.0 as f32, COLLAPSED_SIZE.1 as f32])
        .with_decorations(false)
        .with_transparent(true)
        .with_active(false)
        .with_resizable(false)
        .with_taskbar(false)
        .with_always_on_top()
        .with_visible(true);
    let mut options = eframe::NativeOptions {
        viewport,
        vsync: true,
        ..Default::default()
    };
    options.renderer = renderer;
    eframe::run_native(
        "岛仔 M1 原型",
        options,
        Box::new(|cc| {
            // 必须在创建任何文字之前注册字体，否则缓存里已经是旧字形。
            install_cjk_font(&cc.egui_ctx);
            Ok(Box::new(Proto::new()))
        }),
    )
}

fn main() -> eframe::Result<()> {
    // M1_RENDERER=glow / wgpu 可强制指定后端，便于分别验证两个后端。
    // 默认先试 glow（macOS 上 OpenGL 已废弃但可用），失败再退到 wgpu + Metal。
    match std::env::var("M1_RENDERER").ok().as_deref() {
        Some("glow") => {
            println!("RENDERER forced glow");
            run_with(eframe::Renderer::Glow)
        }
        Some("wgpu") => {
            println!("RENDERER forced wgpu");
            run_with(eframe::Renderer::Wgpu)
        }
        _ => {
            println!("RENDERER trying glow first");
            match run_with(eframe::Renderer::Glow) {
                Ok(()) => Ok(()),
                Err(err) => {
                    eprintln!("RENDERER glow failed: {err}; fallback to wgpu");
                    run_with(eframe::Renderer::Wgpu)
                }
            }
        }
    }
}
