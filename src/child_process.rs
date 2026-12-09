//! 不需要交换标准输入输出的外部程序启动。
use std::{io,process::{Child,Command}};

pub fn spawn(command:&mut Command)->io::Result<Child>{
    command.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null());
    #[cfg(windows)]{use std::os::windows::process::CommandExt;command.creation_flags(0x08000000);}
    command.spawn()
}

/// 用系统默认浏览器打开一个 URL（供官网授权登录使用）。
///
/// macOS 用 `open`，Windows 走 ShellExecute 的 `open` 动词。这里独立成库层工具，
/// 让额度登录模块无需依赖二进制里的 `open_path`，也便于在库测试里复用。
pub fn open_browser(url:&str)->Result<(),String>{
    #[cfg(target_os="macos")]
    {
        spawn(Command::new("open").arg(url)).map(|_|()).map_err(|e|format!("无法打开默认浏览器：{e}"))
    }
    #[cfg(windows)]
    {
        use windows::core::{w,PCWSTR};
        use windows::Win32::UI::{Shell::ShellExecuteW,WindowsAndMessaging::SW_SHOWNORMAL};
        let wide=url.encode_utf16().chain(Some(0)).collect::<Vec<_>>();
        let result=unsafe{ShellExecuteW(None,w!("open"),PCWSTR(wide.as_ptr()),PCWSTR::null(),PCWSTR::null(),SW_SHOWNORMAL)};
        if result.0 as isize<=32{return Err("无法打开默认浏览器，请检查 Windows 默认应用设置".into());}
        Ok(())
    }
    #[cfg(all(not(target_os="macos"),not(windows)))]
    {let _=url;Err("当前系统不支持打开默认浏览器".into())}
}

