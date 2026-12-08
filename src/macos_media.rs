//! macOS 媒体适配：用 AppleScript 读取 Apple Music（Music.app）与 Spotify 的「正在播放」。
//!
//! 为什么不用私有框架：macOS 没有公开的「全局正在播放」读取 API，`MPNowPlayingInfoCenter`
//! 只用于写入本 App 的播放信息。社区方案依赖私有 MediaRemote 框架，系统升级即可能失效，
//! 因此首版走两家播放器都公开支持的 AppleScript 字典，不申请辅助功能权限。
//!
//! 能力边界（与 Windows 版 SMTC 对齐后的取舍）：
//! - 读取：曲名 / 歌手 / 专辑 / 时长 / 播放位置 / 播放状态；播放器没在运行时返回 None。
//! - 控制：播放暂停 / 上一首 / 下一首 / 跳转指定秒数。
//! - 音量：macOS 没有「单个 App 音量」的公开接口，音量条改为系统输出音量，
//!   由 `music_volume` 在 macOS 分支调用本模块的 `system_volume` 系列函数。

use crate::smtc::{MediaKind, NowPlaying, Transport};
use std::time::Instant;

/// 支持的两家播放器。标识串同时作为 `NowPlaying.source`，UI 会据此决定是否展示控制按钮。
const APPS: [&str; 2] = ["Music", "Spotify"];

/// 调用 osascript 返回 stdout；脚本失败、播放器未运行、超时都视为「读不到」。
/// 用 `-e` 直接传脚本，不落临时文件；osascript 是 macOS 自带命令，无额外依赖。
fn osascript(script: &str) -> Option<String> {
    let output = std::process::Command::new("osascript")
        .arg("-e")
        .arg(script)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let text = text.trim();
    if text.is_empty() {
        None
    } else {
        Some(text.to_string())
    }
}

/// 播放器是否在运行。`application "X" is running` 是 AppleScript 内建查询，
/// 不会启动应用；比 System Events 的进程枚举少一次跨进程调用，也不需要辅助功能权限。
fn is_running(app: &str) -> bool {
    osascript(&format!("if application \"{app}\" is running then return \"1\""))
        .as_deref()
        == Some("1")
}

/// 生成读取脚本。用制表符分隔字段，AppleScript 里用 `tab` 常量拼出分隔符。
/// Spotify 的 `duration` 单位是毫秒，Music 是秒，脚本内统一换算成秒。
fn query_script(app: &str) -> String {
    let duration = if app == "Spotify" {
        "set d to (duration of current track) / 1000"
    } else {
        "set d to duration of current track"
    };
    format!(
        "if not (application \"{app}\" is running) then return \"\"\n\
         tell application \"{app}\"\n\
         \x20   if player state is stopped then return \"\"\n\
         \x20   set t to name of current track\n\
         \x20   set a to artist of current track\n\
         \x20   set b to album of current track\n\
         \x20   {duration}\n\
         \x20   set p to player position\n\
         \x20   set s to player state\n\
         \x20   return (t as string) & tab & (a as string) & tab & (b as string) & tab & (d as string) & tab & (p as string) & tab & (s as string)\n\
         end tell"
    )
}

/// 纯解析函数：把 osascript 返回的 `曲名\t歌手\t专辑\t时长\t位置\t状态` 拆成结构。
/// 单独暴露是为了在无 AppleScript 的机器上也能单测解析逻辑。
fn parse(raw: &str, app: &str) -> Option<NowPlaying> {
    let fields: Vec<&str> = raw.split('\t').collect();
    if fields.len() < 6 {
        return None;
    }
    let title = fields[0].trim();
    if title.is_empty() {
        return None;
    }
    let duration = fields[3].trim().parse::<f64>().unwrap_or(0.0);
    let position = fields[4].trim().parse::<f64>().unwrap_or(0.0);
    let state = fields[5].trim();
    let playing = state.eq_ignore_ascii_case("playing");
    // 暂停也要上报，歌词页才能显示当前曲目；stopped 由脚本直接返回空串。
    if !playing && !state.eq_ignore_ascii_case("paused") {
        return None;
    }
    Some(NowPlaying {
        title: title.to_string(),
        artist: fields[1].trim().to_string(),
        album: fields[2].trim().to_string(),
        source: app.to_string(),
        song_id: None,
        playing,
        position,
        sampled_at: Some(Instant::now()),
        event_time_ms: None,
        duration,
        artwork: None,
        playback_type: MediaKind::Music,
        // 音量由 poller 的 `volume.poll(&np.source)` 统一填充，这里不重复查询。
        volume: None,
    })
}

/// 查询当前正在播放的媒体。优先返回正在播放的播放器；都在暂停时返回第一个有曲目的。
pub(crate) fn query() -> Option<NowPlaying> {
    let mut paused = None;
    for app in APPS {
        let Some(media) = osascript(&query_script(app)).and_then(|raw| parse(&raw, app)) else {
            continue;
        };
        if media.playing {
            return Some(media);
        }
        if paused.is_none() {
            paused = Some(media);
        }
    }
    paused
}

/// 按播放器名生成控制脚本。source 可能是 `Music` / `Music.app` / `Spotify`。
fn app_name(source: &str) -> Option<&'static str> {
    let source = source.trim().to_ascii_lowercase();
    if source == "music" || source == "music.app" || source == "applemusic" {
        Some("Music")
    } else if source == "spotify" || source == "spotify.app" {
        Some("Spotify")
    } else {
        None
    }
}

/// 来源是否是 macOS 支持的播放器。音量条只对这两家开放，避免任意来源改系统音量。
pub(crate) fn is_supported_source(source: &str) -> bool {
    app_name(source).is_some()
}

/// 播放控制：播放暂停 / 上一首 / 下一首 / 跳转。返回是否成功受理。
pub(crate) fn control(cmd: Transport, source: &str) -> bool {
    let Some(app) = app_name(source) else {
        return false;
    };
    let script = match cmd {
        Transport::Toggle => format!(
            "tell application \"{app}\"\n  if player state is playing then\n    pause\n  else\n    play\n  end if\nend tell"
        ),
        Transport::Next => format!("tell application \"{app}\" to next track"),
        Transport::Prev => format!("tell application \"{app}\" to previous track"),
        Transport::Seek(seconds) => return seek(seconds, source),
        // 音量由 music_volume 走系统输出音量，不在这里处理。
        Transport::SetVolume(_) | Transport::SetMute(_) => return false,
    };
    osascript(&script).is_some()
}

/// 跳转并在短时间回读位置确认，避免播放器接口假成功。
pub(crate) fn seek(seconds: f64, source: &str) -> bool {
    if !seconds.is_finite() || seconds < 0.0 {
        return false;
    }
    let Some(app) = app_name(source) else {
        return false;
    };
    let script = format!("tell application \"{app}\" to set player position to {seconds}");
    if osascript(&script).is_none() {
        return false;
    }
    std::thread::sleep(std::time::Duration::from_millis(120));
    osascript(&query_script(app))
        .and_then(|raw| parse(&raw, app))
        .is_some_and(|media| (media.position - seconds).abs() <= 3.0)
}

/// 系统输出音量：0–100。macOS 没有单 App 音量接口，音量条改控制输出音量。
pub(crate) fn system_volume() -> Option<u32> {
    osascript("output volume of (get volume settings)")
        .and_then(|v| v.trim().parse::<u32>().ok())
}

pub(crate) fn set_system_volume(percent: u32) -> bool {
    let percent = percent.min(100);
    osascript(&format!("set volume output volume {percent}")).is_some()
}

pub(crate) fn system_muted() -> Option<bool> {
    osascript("output muted of (get volume settings)").map(|v| v.trim().eq_ignore_ascii_case("true"))
}

pub(crate) fn set_system_muted(muted: bool) -> bool {
    let muted = if muted { "true" } else { "false" };
    osascript(&format!("set volume output muted {muted}")).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_music_fields() {
        let media = parse("稻香\t周杰伦\t魔杰座\t223.4\t42.5\tplaying", "Music").unwrap();
        assert_eq!(media.title, "稻香");
        assert_eq!(media.artist, "周杰伦");
        assert_eq!(media.album, "魔杰座");
        assert!((media.duration - 223.4).abs() < 0.01);
        assert!((media.position - 42.5).abs() < 0.01);
        assert!(media.playing);
        assert_eq!(media.source, "Music");
        assert_eq!(media.playback_type, MediaKind::Music);
    }

    #[test]
    fn parse_spotify_paused_and_rejects_invalid() {
        let media = parse("Song\tArtist\tAlbum\t200\t0\tpaused", "Spotify").unwrap();
        assert!(!media.playing);
        assert!(media.sampled_at.is_some());
        assert!(parse("", "Music").is_none());
        assert!(parse("OnlyTitle", "Music").is_none());
        assert!(parse("T\tA\tB\t10\t0\tstopped", "Music").is_none());
    }

    #[test]
    fn app_name_accepts_both_display_and_bundle_forms() {
        assert_eq!(app_name("Music"), Some("Music"));
        assert_eq!(app_name("Music.app"), Some("Music"));
        assert_eq!(app_name("spotify"), Some("Spotify"));
        assert_eq!(app_name("KuGou.exe"), None);
    }

    #[test]
    fn spotify_duration_is_converted_to_seconds_in_script() {
        assert!(query_script("Spotify").contains("duration of current track) / 1000"));
        assert!(!query_script("Music").contains("/ 1000"));
    }
}
