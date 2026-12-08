//! macOS 原生文件对话框：用 AppleScript StandardAdditions 的 `choose file` / `choose folder`。
//!
//! 为什么不用额外依赖：`rfd` 会引入 gtk/winit 平台分支，而这里只需要打开系统文件选择器，
//! osascript 是 macOS 自带命令，返回 POSIX 路径即可，与 Windows 版 `system::pick_files` 对齐。
//! 用户取消时 AppleScript 报错 -128，这里当成「没选文件」返回空列表，不弹错误。

use std::path::PathBuf;

/// 与 Windows `windows::core::Error` 对齐的错误类型，让 `main.rs` 的调用代码共用。
#[derive(Debug)]
pub struct DialogError(String);

impl DialogError {
    pub fn code(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for DialogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// 调用 osascript；返回 stdout，用户取消（-128）按要求转成空结果。
fn run(script: &str) -> Result<String, DialogError> {
    let output = std::process::Command::new("osascript")
        .arg("-e")
        .arg(script)
        .output()
        .map_err(|e| DialogError(e.to_string()))?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).trim().to_string());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("-128") {
        return Ok(String::new());
    }
    Err(DialogError(stderr.trim().to_string()))
}

/// 分割 osascript 返回的多行路径。AppleScript 的 `POSIX path of` 不含换行，
/// 因此按行切分是安全的；空行过滤掉。
fn paths(text: &str) -> Vec<PathBuf> {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(PathBuf::from)
        .collect()
}

pub fn pick_files() -> Result<Vec<PathBuf>, DialogError> {
    pick_files_for(crate::tr!("添加文件到置物架", "Add files to the shelf"), true)
}

/// `title` 作为对话框提示。AppleScript 里需转义双引号和反斜杠，避免脚本注入。
fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('"', "\\\"")
}

pub fn pick_files_for(title: &str, multiple: bool) -> Result<Vec<PathBuf>, DialogError> {
    let title = escape(title);
    let script = if multiple {
        format!(
            "tell application \"System Events\"\n\
             \x20   set chosen to choose file with multiple selections allowed with prompt \"{title}\"\n\
             \x20   set paths to {{}}\n\
             \x20   repeat with f in chosen\n\
             \x20       set end of paths to POSIX path of f\n\
             \x20   end repeat\n\
             \x20   set AppleScript's text item delimiters to linefeed\n\
             \x20   return paths as text\n\
             end tell"
        )
    } else {
        format!(
            "tell application \"System Events\"\n\
             \x20   set chosen to choose file with prompt \"{title}\"\n\
             \x20   return POSIX path of chosen\n\
             end tell"
        )
    };
    Ok(paths(&run(&script)?))
}

#[cfg(feature = "sdk-js")]
pub fn pick_plugin_app() -> Result<Option<PathBuf>, DialogError> {
    let title = escape(&crate::tr!("选择本机应用或快捷方式", "Choose a local app or shortcut"));
    let script = format!(
        "tell application \"System Events\"\n\
         \x20   set chosen to choose file with prompt \"{title}\"\n\
         \x20   return POSIX path of chosen\n\
         end tell"
    );
    Ok(paths(&run(&script)?).into_iter().next())
}

pub fn pick_folder_for(title: &str) -> Result<Option<PathBuf>, DialogError> {
    let title = escape(title);
    let script = format!(
        "tell application \"System Events\"\n\
         \x20   set chosen to choose folder with prompt \"{title}\"\n\
         \x20   return POSIX path of chosen\n\
         end tell"
    );
    Ok(paths(&run(&script)?).into_iter().next())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_handles_quotes_and_backslashes() {
        assert_eq!(escape("a\"b"), "a\\\"b");
        assert_eq!(escape("a\\b"), "a\\\\b");
    }

    #[test]
    fn paths_splits_lines_and_drops_blanks() {
        let parsed = paths("/Users/me/a.txt\n\n/Users/me/b.txt\n");
        assert_eq!(parsed, vec![PathBuf::from("/Users/me/a.txt"), PathBuf::from("/Users/me/b.txt")]);
        assert!(paths("").is_empty());
    }

    #[test]
    fn appletalk_style_paths_with_unicode_survive() {
        let parsed = paths("/Users/我/文档/报告.txt\n");
        assert_eq!(parsed, vec![PathBuf::from("/Users/我/文档/报告.txt")]);
    }
}
