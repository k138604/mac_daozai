//! macOS 媒体适配：读取系统「正在播放」，覆盖 Apple Music / Spotify / 网易云音乐 /
//! 浏览器标签页（B站、YouTube 等）等所有向系统上报播放信息的来源。
//!
//! 读取走 `nowplaying_bridge`（Swift 动态库 + 系统 perl 加载 MediaRemote），
//! 因为 macOS 15.4 起普通第三方进程读 MediaRemote 只会拿到空字典；
//! AppleScript 仅作为桥接不可用时的兜底，仍支持 Music.app 与 Spotify。
//!
//! 能力边界（与 Windows 版 SMTC 对齐后的取舍）：
//! - 读取：曲名 / 歌手 / 专辑 / 时长 / 播放位置 / 播放状态；没有正在播放时返回 None。
//! - 控制：播放暂停 / 上一首 / 下一首 / 跳转指定秒数，经系统媒体命令下发。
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

/// 封面解码缓存：桥接每 400ms 返回一次快照，同一首歌的封面字节完全相同。
/// 必须复用同一个 Arc，否则 UI 侧 Arc::ptr_eq 判断会每帧重新上传纹理（浪费 GPU）。
/// 封面字节变化（切歌/换封面）才重新解码；解码失败清缓存，避免出现上一首的旧封面。
fn cached_artwork(bytes: Option<&[u8]>) -> Option<std::sync::Arc<eframe::egui::ColorImage>> {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(Vec<u8>, std::sync::Arc<eframe::egui::ColorImage>)>> =
        Mutex::new(None);
    let Some(bytes) = bytes else { return None; };
    let Ok(mut cache) = CACHE.lock() else {
        return crate::smtc::decode_artwork(bytes).map(std::sync::Arc::new);
    };
    if let Some((old, image)) = &*cache {
        if old == bytes {
            return Some(image.clone());
        }
    }
    let image = crate::smtc::decode_artwork(bytes).map(std::sync::Arc::new);
    *cache = image.as_ref().map(|img| (bytes.to_vec(), img.clone()));
    image
}

/// 把桥接快照映射成 UI 使用的 NowPlaying。
///
/// 系统「正在播放」里既有音乐客户端，也有浏览器播放的视频（B站/YouTube），
/// 不能一律当作音乐：先用曲名/来源识别出真实类型，再写回 playback_type，
/// 供优先级排序和媒体记忆逻辑使用，避免视频占据岛仔的音乐位。
fn from_snapshot(snap: crate::nowplaying_bridge::Snapshot) -> NowPlaying {
    // 先取封面（借用 snap.artwork_data），再 move 其它字段进 NowPlaying。
    let artwork = cached_artwork(snap.artwork_data.as_deref());
    let mut media = NowPlaying {
        title: snap.title,
        artist: snap.artist,
        album: snap.album,
        source: snap.source,
        song_id: None,
        playing: snap.playing,
        position: snap.position,
        sampled_at: Some(Instant::now()),
        event_time_ms: None,
        duration: snap.duration,
        artwork,
        playback_type: MediaKind::Music,
        volume: None,
    };
    media.playback_type = media.kind();
    media
}

/// 缓存最近一次桥接结果：轮询间隔 250ms，避免每帧都启动 perl 进程。
fn cached_bridge_query() -> Option<crate::nowplaying_bridge::Snapshot> {
    use std::time::{Duration, Instant as StdInstant};
    static CACHE: std::sync::Mutex<Option<(StdInstant, Option<crate::nowplaying_bridge::Snapshot>)>> =
        std::sync::Mutex::new(None);
    const TTL: Duration = Duration::from_millis(400);
    let now = StdInstant::now();
    if let Ok(cache) = CACHE.lock() {
        if let Some((at, value)) = &*cache {
            if now.duration_since(*at) < TTL {
                return value.clone();
            }
        }
    }
    let value = crate::nowplaying_bridge::invoke(crate::nowplaying_bridge::Call::Query, None)
        .and_then(|raw| crate::nowplaying_bridge::parse_snapshot(&raw));
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((now, value.clone()));
    }
    value
}

/// 单个媒体候选的优先级（数值越小越优先）：
/// 播放中的音乐(0) > 暂停的音乐(1) > 播放中的视频(2) > 其他(3)。
/// 这样音乐永远排在视频前面，避免浏览器视频占住岛仔的音乐位。
fn media_rank(media: &NowPlaying) -> u8 {
    match (media.is_music(), media.playing) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 3,
    }
}

/// AppleScript 候选缓存：每次轮询都查 Music/Spotify 会起两个 osascript 进程，
/// 与桥接一样做短 TTL 缓存，避免每帧都付进程开销。
fn cached_applescript_candidates() -> Vec<NowPlaying> {
    use std::time::{Duration, Instant as StdInstant};
    static CACHE: std::sync::Mutex<Option<(StdInstant, Vec<NowPlaying>)>> =
        std::sync::Mutex::new(None);
    const TTL: Duration = Duration::from_millis(400);
    let now = StdInstant::now();
    if let Ok(cache) = CACHE.lock() {
        if let Some((at, value)) = &*cache {
            if now.duration_since(*at) < TTL {
                return value.clone();
            }
        }
    }
    let mut found = Vec::new();
    for app in APPS {
        if let Some(media) = osascript(&query_script(app)).and_then(|raw| parse(&raw, app)) {
            found.push(media);
        }
    }
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((now, found.clone()));
    }
    found
}

/// 查询当前正在播放的媒体。
///
/// macOS 的「正在播放」同一时刻只上报一个应用（谁最后播放谁占坑），如果只取系统
/// 桥接的结果，浏览器视频会把音乐盖掉。这里同时收集系统桥接和 AppleScript 能读到的
/// 所有候选，再按 media_rank 取最优：音乐优先于视频、播放中优先于暂停。
///
/// 注意：不向系统上报的应用（如 Electron 播放器 Folia）无法被任一来源读到，属能力边界。
pub(crate) fn query() -> Option<NowPlaying> {
    let mut candidates: Vec<NowPlaying> = Vec::new();
    if let Some(snap) = cached_bridge_query() {
        candidates.push(from_snapshot(snap));
    }
    candidates.extend(cached_applescript_candidates());
    // min_by_key 相等时保留先出现的：系统桥接在 AppleScript 之前入列，
    // 同一首歌两边都读到时优先用桥接（信息更及时）。
    candidates.into_iter().min_by_key(|m| media_rank(m))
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

/// 系统正在播放的来源名集合（由 Swift 桥接的 sourceName 产出）。
fn is_bridge_source(source: &str) -> bool {
    let source = source.trim().to_ascii_lowercase();
    matches!(
        source.as_str(),
        "chrome" | "safari" | "firefox" | "edge" | "bilibili"
            | "neteasecloudmusic" | "electron"
    )
}

/// 来源是否受支持。Music/Spotify 走 AppleScript，其余系统来源走媒体命令桥接。
/// 音量条对系统来源也开放：macOS 没有单 App 音量，控制的本来就是系统输出音量。
pub(crate) fn is_supported_source(source: &str) -> bool {
    app_name(source).is_some()
        || (is_bridge_source(source) && crate::nowplaying_bridge::dylib_path().is_some())
}

/// 播放控制：播放暂停 / 上一首 / 下一首 / 跳转。返回是否成功受理。
pub(crate) fn control(cmd: Transport, source: &str) -> bool {
    use crate::nowplaying_bridge::Call;
    if let Transport::Seek(seconds) = cmd {
        return seek(seconds, source);
    }
    // 音量由 music_volume 走系统输出音量，不在这里处理。
    if matches!(cmd, Transport::SetVolume(_) | Transport::SetMute(_)) {
        return false;
    }
    // 系统正在播放来源：走统一的媒体命令。
    if is_bridge_source(source) {
        let call = match cmd {
            Transport::Toggle => Call::Toggle,
            Transport::Next => Call::Next,
            Transport::Prev => Call::Prev,
            _ => return false,
        };
        return crate::nowplaying_bridge::invoke(call, None)
            .and_then(|raw| raw.parse::<i32>().ok())
            .unwrap_or(0)
            == 1;
    }
    let Some(app) = app_name(source) else {
        return false;
    };
    let script = match cmd {
        Transport::Toggle => format!(
            "tell application \"{app}\"\n  if player state is playing then\n    pause\n  else\n    play\n  end if\nend tell"
        ),
        Transport::Next => format!("tell application \"{app}\" to next track"),
        Transport::Prev => format!("tell application \"{app}\" to previous track"),
        _ => return false,
    };
    osascript(&script).is_some()
}

/// 跳转并在短时间回读位置确认，避免播放器接口假成功。
pub(crate) fn seek(seconds: f64, source: &str) -> bool {
    use crate::nowplaying_bridge::Call;
    if !seconds.is_finite() || seconds < 0.0 {
        return false;
    }
    // 系统来源走媒体命令跳转，缓存要清掉否则回读会拿到旧位置。
    if is_bridge_source(source) {
        let ok = crate::nowplaying_bridge::invoke(Call::Seek, Some(seconds))
            .and_then(|raw| raw.parse::<i32>().ok())
            .unwrap_or(0)
            == 1;
        return ok;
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
pub fn system_volume() -> Option<u32> {
    osascript("output volume of (get volume settings)")
        .and_then(|v| v.trim().parse::<u32>().ok())
}

pub fn set_system_volume(percent: u32) -> bool {
    let percent = percent.min(100);
    osascript(&format!("set volume output volume {percent}")).is_some()
}

pub fn system_muted() -> Option<bool> {
    osascript("output muted of (get volume settings)").map(|v| v.trim().eq_ignore_ascii_case("true"))
}

pub fn set_system_muted(muted: bool) -> bool {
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

    #[test]
    fn from_snapshot_marks_bilibili_video_as_video() {
        // 桥接读到 B站视频时，标题带 _哔哩哔哩_bilibili，应被识别为视频而非音乐。
        let snap = crate::nowplaying_bridge::Snapshot {
            playing: true,
            title: "住在 Linux 里的 AI_哔哩哔哩_bilibili".into(),
            source: "Chrome".into(),
            ..Default::default()
        };
        let media = from_snapshot(snap);
        assert_eq!(media.playback_type, MediaKind::Video);
        assert!(!media.is_music());
    }

    #[test]
    fn from_snapshot_keeps_named_song_as_music() {
        // 有明确歌名和歌手的音乐来源仍应识别为音乐。
        let snap = crate::nowplaying_bridge::Snapshot {
            playing: true,
            title: "稻香".into(),
            artist: "周杰伦".into(),
            source: "NeteaseCloudMusic".into(),
            ..Default::default()
        };
        let media = from_snapshot(snap);
        assert!(media.is_music());
    }

    #[test]
    fn from_snapshot_decodes_artwork_and_reuses_cached_image() {
        use std::sync::Arc;
        let image = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(8, 8, image::Rgb([24, 120, 210])));
        let mut cursor = std::io::Cursor::new(Vec::new());
        image.write_to(&mut cursor, image::ImageFormat::Png).unwrap();
        let bytes = cursor.get_ref().clone();
        let snap = || crate::nowplaying_bridge::Snapshot {
            title: "稻香".into(),
            artist: "周杰伦".into(),
            artwork_data: Some(bytes.clone()),
            artwork_id: "abc123".into(),
            ..Default::default()
        };
        let first = from_snapshot(snap());
        let second = from_snapshot(snap());
        let artwork = first.artwork.expect("封面应解码成 ColorImage");
        // decode_artwork 统一缩放到最长边 256（小图也会放大）。
        assert_eq!(artwork.size, [256, 256]);
        let second_artwork = second.artwork.expect("第二次也应拿到封面");
        assert!(Arc::ptr_eq(&artwork, &second_artwork), "相同封面字节应复用同一 Arc，避免每帧重传纹理");
    }

    #[test]
    fn from_snapshot_without_artwork_leaves_it_none() {
        let media = from_snapshot(crate::nowplaying_bridge::Snapshot {
            title: "纯音乐".into(),
            ..Default::default()
        });
        assert!(media.artwork.is_none());
    }

    #[test]
    fn media_rank_prefers_music_over_video() {
        let playing_music = NowPlaying {
            title: "歌".into(), artist: "歌手".into(), playback_type: MediaKind::Music,
            playing: true, ..Default::default()
        };
        let paused_music = NowPlaying { playing: false, ..playing_music.clone() };
        let playing_video = NowPlaying {
            title: "视频".into(), playback_type: MediaKind::Video,
            playing: true, ..Default::default()
        };
        // 播放中的音乐最优，暂停的音乐次之，视频无论是否在播都排在音乐后面。
        assert_eq!(media_rank(&playing_music), 0);
        assert_eq!(media_rank(&paused_music), 1);
        assert_eq!(media_rank(&playing_video), 2);
        let mut all = vec![playing_video, paused_music, playing_music.clone()];
        all.sort_by_key(|m| media_rank(m));
        assert!(all[0].is_music() && all[0].playing, "音乐优先于视频");
    }
}
