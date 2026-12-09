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
/// 发送播放控制命令。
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
/// 字段：playing,title,artist,album,duration,position,rate,bundleId,source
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
    let out: [String: Any] = [
        "playing": playing && rate != 0,
        "title": title,
        "artist": info(dict, "Artist") as? String ?? "",
        "album": info(dict, "Album") as? String ?? "",
        "duration": number(info(dict, "Duration")) ?? 0,
        "position": number(info(dict, "ElapsedTime")) ?? 0,
        "rate": rate,
        "bundleId": client.bundleId,
        "displayName": client.displayName,
        "source": sourceName(client.bundleId, client.displayName),
    ]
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

// MediaRemote 命令码（社区通用值）：
// 3=播放, 4=暂停, 5=播放/暂停切换, 6=下一曲, 7=上一曲, 10=跳转。
private let kCommandToggle: UInt32 = 5
private let kCommandNext: UInt32 = 6
private let kCommandPrev: UInt32 = 7
private let kCommandSeek: UInt32 = 10

private func send(_ command: UInt32, options: [String: Any]? = nil) -> Bool {
    guard let sendCommand else { return false }
    let sem = DispatchSemaphore(value: 0)
    var ok = false
    sendCommand(command, 0, options, nil) { result in ok = result; sem.signal() }
    _ = sem.wait(timeout: .now() + 1.0)
    return ok
}

/// 导出：播放/暂停切换。输出 1 或 0。
@_cdecl("mr_toggle")
public func mr_toggle() -> Int32 { send(kCommandToggle) ? 1 : 0 }

/// 导出：下一曲。
@_cdecl("mr_next")
public func mr_next() -> Int32 { send(kCommandNext) ? 1 : 0 }

/// 导出：上一曲。
@_cdecl("mr_prev")
public func mr_prev() -> Int32 { send(kCommandPrev) ? 1 : 0 }

/// 导出：跳转到指定秒数。目标秒数从环境变量 DAOZAI_SEEK 读取。
@_cdecl("mr_seek")
public func mr_seek() -> Int32 {
    let seconds = Double(ProcessInfo.processInfo.environment["DAOZAI_SEEK"] ?? "") ?? 0
    return send(kCommandSeek, options: ["kMRMediaRemoteCommandTimeKey": seconds]) ? 1 : 0
}
