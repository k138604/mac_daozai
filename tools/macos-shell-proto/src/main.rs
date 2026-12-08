//! M0 原型：在 M4 Mac 上验证「灵动岛」外壳的三件关键事。
//!
//! 1. 无边框透明窗口能否置顶到菜单栏之上；
//! 2. NSScreen.safeAreaInsets 能否识别刘海并把岛体放在正确的位置；
//! 3. 鼠标穿透与窗口层级能否在运行时切换，便于实机对比。
//!
//! 操作：L 切换层级，P 切换鼠标穿透，S 切换对齐方式，Q 或点按钮退出。
//! 这是验证工程，不进入正式产品；结论会写回 docs/macos-port/TECHNICAL_PLAN.md。

#[cfg(not(target_os = "macos"))]
compile_error!("这个原型只允许在 macOS 上编译");

use std::time::Duration;

use eframe::egui::{self, Color32, Vec2};
use objc2::rc::Retained;
use objc2::MainThreadMarker;
use objc2_app_kit::{
    NSApplication, NSFloatingWindowLevel, NSMainMenuWindowLevel, NSStatusWindowLevel, NSView,
    NSWindow, NSWindowLevel,
};
use objc2_app_kit::NSScreen;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

/// 参与实测的窗口层级。数值来自 objc2-app-kit 的常量定义。
const LEVELS: [(&str, NSWindowLevel); 4] = [
    ("floating (3)", NSFloatingWindowLevel),
    ("mainMenu (24)", NSMainMenuWindowLevel),
    ("statusBar (25)", NSStatusWindowLevel),
    ("veryHigh (100)", 100),
];

struct Proto {
    /// eframe 启动后拿到的原生窗口；只在第一帧绑定一次。
    window: Option<Retained<NSWindow>>,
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
    info: String,
}

impl Proto {
    fn new() -> Self {
        let fake_safe_top = std::env::var("M0_FAKE_SAFE_TOP")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| *v >= 0.0);
        let probe = std::env::args().any(|arg| arg == "--probe");
        Self {
            window: None,
            mtm: MainThreadMarker::new(),
            level_index: 1,
            passthrough: false,
            align_to_safe_area: false,
            fake_safe_top,
            probe,
            probe_done: false,
            info: "等待窗口就绪".into(),
        }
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

        // 先看 winit 的 with_always_on_top() 自己设了什么层级，
        // 这决定了正式版是否可以只靠跨平台选项、不写 AppKit 代码。
        println!("INITIAL level (winit with_always_on_top) -> {}", window.level());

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

        if failures.is_empty() {
            println!("PROBE_OK");
        } else {
            println!("PROBE_FAIL: {}", failures.join("; "));
        }
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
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
        self.window = Some(window);
        // 命令行程序没有 Info.plist，窗口默认不会真正上屏；显式激活一次。
        // 正式版打包成 .app 后不需要这一步。
        if let Some(mtm) = self.mtm {
            NSApplication::sharedApplication(mtm).activate();
        }
        self.apply_window_state();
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
        let width = 320.0_f64;
        let height = 82.0_f64;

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
            let top = if self.align_to_safe_area {
                frame.origin.y + frame.size.height - safe_top
            } else {
                frame.origin.y + frame.size.height
            };
            window.setFrameOrigin(objc2_foundation::NSPoint {
                x,
                y: top - height,
            });
        } else {
            screen_info = "未取到主屏".into();
        }

        self.info = format!(
            "{}\n层级 {} · 穿透 {} · 对齐 {}",
            screen_info,
            LEVELS[self.level_index].0,
            if self.passthrough { "开" } else { "关" },
            if self.align_to_safe_area { "安全区" } else { "屏幕顶" }
        );
    }
}

impl eframe::App for Proto {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        Color32::TRANSPARENT.to_normalized_gamma_f32()
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.bind_window(frame);
        ctx.request_repaint_after(Duration::from_secs(1));

        if self.probe && !self.probe_done {
            self.probe_done = true;
            self.run_probe(ctx);
            return;
        }

        let input = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::L),
                i.key_pressed(egui::Key::P),
                i.key_pressed(egui::Key::S),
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
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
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
                    ui.add_space(2.0);
                    if ui.small_button("退出").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
            });
    }
}

fn main() -> eframe::Result<()> {
    let viewport = egui::ViewportBuilder::default()
        .with_title("岛仔 M0 原型")
        .with_inner_size([320.0, 82.0])
        .with_decorations(false)
        .with_transparent(true)
        .with_active(false)
        .with_resizable(false)
        .with_taskbar(false)
        .with_always_on_top()
        .with_visible(true);
    let options = eframe::NativeOptions {
        viewport,
        vsync: true,
        ..Default::default()
    };
    eframe::run_native(
        "岛仔 M0 原型",
        options,
        Box::new(|_cc| Ok(Box::new(Proto::new()))),
    )
}
