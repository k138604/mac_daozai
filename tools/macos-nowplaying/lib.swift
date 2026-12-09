//  macOS「正在播放」读取桥接库。
//
//  背景：macOS 15.4 起，普通第三方进程调用 MRMediaRemoteGetNowPlayingInfo 只会拿到
//  空字典，除非带 Apple 平台签名。系统自带的 /usr/bin/perl 带平台签名，由它用
//  DynaLoader 加载本动态库并调用导出函数，就能正常读到系统的正在播放信息
//  （覆盖 Apple Music / Spotify / 网易云音乐 / Chrome / Safari 等所有向系统上报的来源）。
//
//  本文件编译成 libdaozai_nowplaying.dylib 后放进 app 的 Contents/Resources。
//  Rust 侧调用方式（见 build.sh / package-macos.sh）：
//    /usr/bin/perl -e 'use DynaLoader; my $h=DynaLoader::dl_load_file($ARGV[0]);
//      my $s=DynaLoader::dl_find_symbol($h,"mr_query");
//      DynaLoader::dl_install_xsub("mr",$s); mr();' <dylib 路径> <命令> [参数]
//
//  导出函数打印一行 JSON / 结果到 stdout，Rust 侧解析。所有函数返回 Int32（XS 可安全调用）。

import Foundation

// MARK: - MediaRemote 函数签名

/// 读取正在播放的信息字典。
private typealias GetInfoFn = @convention(c) (DispatchQueue, @escaping ([String: Any]?) -> Void) -> Void
/// 读取是否有 App 正在播放。
private typealias GetPlayingFn = @convention(c) (DispatchQueue, @escaping (Bool) -> Void) -> Void
/// 读取当前正在播放的客户端（含 bundleIdentifier）。
private typealias GetClientFn = @convention(c) (DispatchQueue, @escaping (Any?) -> Void) -> Void
/// 发送播放控制命令。用带 completion 的变体；老头文件里的 2 参数 Boolean 版本在
/// Electron 播放器（Folia 等）上返回 true 却不执行命令，必须用这个版本。
private typealias SendCommandFn = @convention(c) (UInt32, UInt32, [String: Any]?, DispatchQueue?, @escaping (Bool) -> Void) -> Void

private let frameworkPath = "/System/Library/PrivateFrameworks/MediaRemote.framework/MediaRemote"

/// 解析一个符号，失败返回 nil（不会启动任何 App）。
private func resolve<T>(_ symbol: String, as type: T.Type) -> T? {
    guard let handle = dlopen(frameworkPath, RTLD_NOW), let ptr = dlsym(handle, symbol) else {
        return nil
    }
    return unsafeBitCast(ptr, to: type)
}

private let getInfo = resolve("MRMediaRemoteGetNowPlayingInfo", as: GetInfoFn.self)
private let getPlaying = resolve("MRMediaRemoteGetNowPlayingApplicationIsPlaying", as: GetPlayingFn.self)
private let getClient = resolve("MRMediaRemoteGetNowPlayingClient", as: GetClientFn.self)
private let sendCommand = resolve("MRMediaRemoteSendCommand", as: SendCommandFn.self)

/// MediaRemote 字典的 key 都带这个前缀。
private func info(_ dict: [String: Any], _ suffix: String) -> Any? {
    dict["kMRMediaRemoteNowPlayingInfo" + suffix]
}

private func number(_ value: Any?) -> Double? {
    (value as? NSNumber)?.doubleValue
}

/// 把 bundle id / 显示名归纳成稳定的来源名，Rust/UI 据此分支。
/// 网易云音乐桌面版用通用 bundle id `Electron`，只能靠显示名识别。
private func sourceName(_ bundleId: String?, _ displayName: String? = nil) -> String {
    let name = displayName?.lowercased() ?? ""
    if name.contains("网易云") || name.contains("netease") || name.contains("cloudmusic") {
        return "NeteaseCloudMusic"
    }
    guard let id = bundleId?.lowercased() else { return "System" }
    if id.contains("netease") || id.contains("cloudmusic") { return "NeteaseCloudMusic" }
    if id.contains("spotify") { return "Spotify" }
    if id.contains("music") && !id.contains("musicapp") { return "Music" }
    if id.contains("chrome") { return "Chrome" }
    if id.contains("safari") { return "Safari" }
    if id.contains("firefox") { return "Firefox" }
    if id.contains("edge") { return "Edge" }
    if id.contains("bilibili") { return "Bilibili" }
    return id
}

/// 读取正在播放的客户端信息（bundle id + 显示名）。MRClient 是私有对象，
/// 响应 bundleIdentifier / displayName 两个 KVC 键；读不到就返回空串。
private func fetchClient() -> (bundleId: String, displayName: String) {
    guard let getClient else { return ("", "") }
    let sem = DispatchSemaphore(value: 0)
    var client: Any?
    getClient(DispatchQueue.global()) { c in client = c; sem.signal() }
    _ = sem.wait(timeout: .now() + 1.0)
    guard let obj = client as? NSObject else { return ("", "") }
    let bundle = obj.value(forKey: "bundleIdentifier") as? String ?? ""
    let display = obj.value(forKey: "displayName") as? String ?? ""
    return (bundle, display)
}

/// 导出：查询正在播放。输出单行 JSON。
/// 字段：playing,title,artist,album,duration,position,rate,bundleId,displayName,source,
///       artworkData（封面原图 base64）、artworkId（封面标识）。
@_cdecl("mr_query")
public func mr_query() -> Int32 {
    let sem = DispatchSemaphore(value: 0)
    var playing = false
    var dict: [String: Any]?
    let queue = DispatchQueue.global()
    if let getPlaying {
        getPlaying(queue) { p in playing = p; sem.signal() }
        _ = sem.wait(timeout: .now() + 1.0)
    }
    if let getInfo {
        getInfo(queue) { d in dict = d; sem.signal() }
        _ = sem.wait(timeout: .now() + 1.0)
    }
    guard let dict, let title = info(dict, "Title") as? String, !title.isEmpty else {
        print("{}")
        return 0
    }
    let rate = number(info(dict, "PlaybackRate")) ?? 0
    let client = fetchClient()
    let elapsed = number(info(dict, "ElapsedTime")) ?? 0
    let duration = number(info(dict, "Duration")) ?? 0
    // ElapsedTime 是「位置快照」：部分应用（Electron/浏览器/网页播放器）只在切歌、
    // 暂停、恢复时上报它，播放期间一直停在旧值（常常接近 0）。此时中途打开岛仔，
    // 若直接把快照当进度，界面会从 0 起算，而切下一首时快照恰好归零才显得正常。
    // Timestamp 是这份快照对应的采样时刻，配合 rate 才能还原实时进度：
    //     position = ElapsedTime + (now - Timestamp) * rate
    // 暂停时 rate=0，应用会上报准确位置，补偿量自然为 0，直接返回 ElapsedTime。
    // 时间差加上限保护，避免异常 Timestamp 把进度推到荒谬位置；最后按时长收口。
    var position = elapsed
    if rate > 0, let stamped = info(dict, "Timestamp") as? Date {
        let advanced = Date().timeIntervalSince(stamped)
        if advanced > 0 && advanced < 86_400 {
            position = elapsed + advanced * rate
        }
    }
    if duration > 0 { position = min(position, duration) }
    var out: [String: Any] = [
        "playing": playing && rate != 0,
        "title": title,
        "artist": info(dict, "Artist") as? String ?? "",
        "album": info(dict, "Album") as? String ?? "",
        "duration": duration,
        "position": position,
        "rate": rate,
        "bundleId": client.bundleId,
        "displayName": client.displayName,
        "source": sourceName(client.bundleId, client.displayName),
    ]
    // 封面原图：MediaRemote 的 ArtworkData 是 NSData（通常 JPEG/PNG），转 base64 交给
    // Rust 侧解码成 ColorImage。限制 4MB 防止异常上报撑爆 JSON（解码侧还有 8MB 上限）。
    // ArtworkIdentifier 是封面标识，随歌曲/封面变化，Rust 侧据此缓存、避免重复解码。
    if let artwork = info(dict, "ArtworkData") as? Data, artwork.count <= 4 * 1024 * 1024 {
        out["artworkData"] = artwork.base64EncodedString()
    }
    if let artworkId = info(dict, "ArtworkIdentifier") as? String {
        out["artworkId"] = artworkId
    }
    emitJSON(out)
    return 0
}

/// 输出 JSON 到 stdout，保证单行且可被 Rust 解析。
private func emitJSON(_ object: [String: Any]) {
    guard let data = try? JSONSerialization.data(withJSONObject: object, options: []),
          let text = String(data: data, encoding: .utf8) else {
        print("{}")
        return
    }
    print(text)
}

// MediaRemote 命令码（MediaRemote.h 的 MediaRemoteCommand 枚举，社区实测值）：
// 0=播放, 1=暂停, 2=播放/暂停切换, 3=停止, 4=下一曲, 5=上一曲,
// 24=跳转到指定位置（SeekToPlaybackPosition）。
// 注意旧值 5/6/7/10 是错位的：5 其实是「上一曲」而非切换，6/7 是随机/循环开关，
// 导致点暂停却在切歌、点上下首毫无反应。
private let kCommandToggle: UInt32 = 2
private let kCommandNext: UInt32 = 4
private let kCommandPrev: UInt32 = 5
private let kCommandSeek: UInt32 = 24

private func send(_ command: UInt32, options: [String: Any]? = nil) -> Bool {
    guard let sendCommand else { return false }
    let sem = DispatchSemaphore(value: 0)
    // completion 的 Bool 对 Electron/Folia 这类播放器不可靠：命令实际执行了却回调 false。
    // 这里只用它等待命令送达（或超时），是否受理以「函数存在且已发出」为准。
    sendCommand(command, 0, options, nil) { _ in sem.signal() }
    _ = sem.wait(timeout: .now() + 1.0)
    return true
}

/// 把控制结果打到 stdout：Rust 侧 invoke() 读 stdout 最后一行解析 1/0，
/// 若不打印，xsub 的 Int32 返回值在 Perl 层拿不到，Rust 会误判为控制失败。
private func emitResult(_ ok: Bool) -> Int32 {
    print(ok ? 1 : 0)
    return 0
}

/// 导出：播放/暂停切换。输出 1 或 0。
@_cdecl("mr_toggle")
public func mr_toggle() -> Int32 { emitResult(send(kCommandToggle)) }

/// 导出：下一曲。
@_cdecl("mr_next")
public func mr_next() -> Int32 { emitResult(send(kCommandNext)) }

/// 导出：上一曲。
@_cdecl("mr_prev")
public func mr_prev() -> Int32 { emitResult(send(kCommandPrev)) }

/// 导出：跳转到指定秒数。目标秒数从环境变量 DAOZAI_SEEK 读取。
@_cdecl("mr_seek")
public func mr_seek() -> Int32 {
    let seconds = Double(ProcessInfo.processInfo.environment["DAOZAI_SEEK"] ?? "") ?? 0
    return emitResult(send(kCommandSeek, options: ["kMRMediaRemoteCommandTimeKey": seconds]))
}
