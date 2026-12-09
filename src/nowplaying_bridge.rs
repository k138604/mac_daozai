//! macOS「正在播放」桥接：通过系统自带的 perl 加载 Swift 动态库，读取 MediaRemote。
//!
//! 为什么绕 perl：macOS 15.4 起，`MRMediaRemoteGetNowPlayingInfo` 只对带 Apple 平台
//! 签名的进程返回真实数据；岛仔是 ad-hoc 签名，直接调用只会拿到空字典。系统的
//! `/usr/bin/perl` 带平台签名，由它加载我们编译的 dylib 并调用导出函数即可绕过该限制。
//! 动态库源码见 `tools/macos-nowplaying/lib.swift`。
//!
//! 本模块只在 macOS 编译。所有外部调用都限定为固定路径 + 固定脚本，无用户输入拼接，
//! 避免命令注入；解析失败一律当作「没有正在播放」，不影响主程序。

use std::path::PathBuf;
use std::process::{Command, Stdio};

/// 导出函数名 → 是否输出 JSON（查询）或布尔值（控制）。
#[derive(Clone, Copy)]
pub(crate) enum Call {
    Query,
    Toggle,
    Next,
    Prev,
    Seek,
}

impl Call {
    fn symbol(self) -> &'static str {
        match self {
            Call::Query => "mr_query",
            Call::Toggle => "mr_toggle",
            Call::Next => "mr_next",
            Call::Prev => "mr_prev",
            Call::Seek => "mr_seek",
        }
    }
}

/// 动态库路径解析：环境变量优先（开发/测试用），其次 app bundle 的 Resources，
/// 最后回退到项目 target 目录（cargo run 本地调试）。
pub(crate) fn dylib_path() -> Option<PathBuf> {
    if let Ok(path) = std::env::var("DAOZAI_NOWPLAYING_DYLIB") {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Some(path);
        }
    }
    // 打包后：Daozai.app/Contents/MacOS/daozai → ../Resources
    if let Ok(exe) = std::env::current_exe() {
        if let Some(parent) = exe.parent() {
            let bundled = parent.join("../Resources/libdaozai_nowplaying.dylib");
            if bundled.is_file() {
                return Some(bundled);
            }
        }
    }
    // 本地调试：遍历可能的 target/<triple>/<profile> 目录。
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for triple in ["aarch64-apple-darwin", "x86_64-apple-darwin"] {
        for profile in ["release", "debug"] {
            let path = manifest
                .join("target")
                .join(triple)
                .join(profile)
                .join("libdaozai_nowplaying.dylib");
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// 调用动态库里的导出函数，返回 stdout 的最后一行。
/// 用固定 `-e` 脚本，dylib 路径与符号名都通过 argv 传递，杜绝注入。
pub(crate) fn invoke(call: Call, seek_seconds: Option<f64>) -> Option<String> {
    let dylib = dylib_path()?;
    let symbol = call.symbol();
    // DynaLoader 的 xsub 名字固定为 mr_call，符号通过 argv 传。
    let script = "use DynaLoader; my $h=DynaLoader::dl_load_file($ARGV[0]); \
                  exit 1 unless $h; my $s=DynaLoader::dl_find_symbol($h,$ARGV[1]); \
                  exit 1 unless $s; DynaLoader::dl_install_xsub('mr_call',$s); mr_call();";
    let mut cmd = Command::new("/usr/bin/perl");
    cmd.arg("-e")
        .arg(script)
        .arg(&dylib)
        .arg(symbol)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(seconds) = seek_seconds {
        cmd.env("DAOZAI_SEEK", seconds.to_string());
    }
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    // 只取最后一行非空输出：库函数可能打印多行调试信息，JSON 固定在最后一行。
    text.lines().rev().find(|line| !line.trim().is_empty()).map(|s| s.trim().to_string())
}

/// 查询结果的强类型表示。字段与 Swift 库输出一一对应。
#[derive(Clone, Debug, Default)]
pub(crate) struct Snapshot {
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: f64,
    pub position: f64,
    pub source: String,
    /// 封面原图字节（Swift 输出 base64，这里已解码）；MediaRemote 通常给 JPEG。
    pub artwork_data: Option<Vec<u8>>,
    /// 封面标识，随歌曲/封面变化；上层据此缓存解码结果，避免重复解码。
    pub artwork_id: String,
}

/// 解析 JSON 快照。用 serde_json::Value 容错处理，缺字段用默认值。
pub(crate) fn parse_snapshot(raw: &str) -> Option<Snapshot> {
    use base64::Engine;
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    let title = value.get("title")?.as_str()?.to_string();
    if title.is_empty() {
        return None;
    }
    let number = |key: &str| -> f64 {
        value.get(key).and_then(|v| v.as_f64()).unwrap_or(0.0)
    };
    // 封面解码失败（无效 base64 / 空数据）只当作没有封面，不影响曲名等其它字段。
    let artwork_data = value
        .get("artworkData")
        .and_then(|v| v.as_str())
        .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
        .filter(|bytes| !bytes.is_empty());
    let artwork_id = value
        .get("artworkId")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    Some(Snapshot {
        playing: value.get("playing").and_then(|v| v.as_bool()).unwrap_or(false),
        title,
        artist: value.get("artist").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        album: value.get("album").and_then(|v| v.as_str()).unwrap_or("").to_string(),
        duration: number("duration"),
        position: number("position"),
        source: value.get("source").and_then(|v| v.as_str()).unwrap_or("System").to_string(),
        artwork_data,
        artwork_id,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_snapshot_reads_all_fields() {
        let raw = r#"{"playing":true,"title":"稻香","artist":"周杰伦","album":"魔杰座","duration":223.4,"position":42.5,"source":"Chrome"}"#;
        let snap = parse_snapshot(raw).unwrap();
        assert!(snap.playing);
        assert_eq!(snap.title, "稻香");
        assert_eq!(snap.artist, "周杰伦");
        assert_eq!(snap.album, "魔杰座");
        assert!((snap.duration - 223.4).abs() < 0.01);
        assert!((snap.position - 42.5).abs() < 0.01);
        assert_eq!(snap.source, "Chrome");
    }

    #[test]
    fn parse_snapshot_rejects_empty_and_no_title() {
        assert!(parse_snapshot("{}").is_none());
        assert!(parse_snapshot("not json").is_none());
        assert!(parse_snapshot(r#"{"title":""}"#).is_none());
    }

    #[test]
    fn parse_snapshot_tolerates_missing_fields() {
        let snap = parse_snapshot(r#"{"title":"只有曲名"}"#).unwrap();
        assert_eq!(snap.title, "只有曲名");
        assert!(!snap.playing);
        assert_eq!(snap.source, "System");
        assert_eq!(snap.duration, 0.0);
    }

    #[test]
    fn parse_snapshot_decodes_artwork_base64() {
        use base64::Engine;
        // 用一张 2×2 JPEG 模拟桥接上报的封面字节。
        let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(2, 2, image::Rgb([1, 2, 3])));
        let mut cursor = std::io::Cursor::new(Vec::new());
        image.write_to(&mut cursor, image::ImageFormat::Jpeg).unwrap();
        let encoded = base64::engine::general_purpose::STANDARD.encode(cursor.get_ref());
        let raw = format!(r#"{{"title":"稻香","artworkData":"{encoded}","artworkId":"abc123"}}"#);
        let snap = parse_snapshot(&raw).unwrap();
        assert_eq!(snap.artwork_data.as_deref(), Some(cursor.get_ref().as_slice()));
        assert_eq!(snap.artwork_id, "abc123");
    }

    #[test]
    fn parse_snapshot_ignores_invalid_artwork_without_losing_track() {
        let snap = parse_snapshot(r#"{"title":"稻香","artworkData":"!!!not-base64"}"#).unwrap();
        assert_eq!(snap.title, "稻香");
        assert!(snap.artwork_data.is_none());
        assert!(snap.artwork_id.is_empty());
    }
}
