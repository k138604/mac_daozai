//! macOS 无线设备只读快照。
//!
//! Apple 没有公开「列出已连接蓝牙设备」的 C API；`system_profiler SPBluetoothDataType -json`
//! 是系统自带命令，返回结构化 JSON，适合做只读列表。它不带电量，所以再读一次
//! `ioreg -r -c IOHIDDevice -l`，从 HID 设备属性里的 `BatteryPercent` 补电量：
//! 优先用 `BD_ADDR`（蓝牙地址，与 system_profiler 的地址一致）匹配，地址缺失时退回设备名。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;

use super::{device_kind, Device};

/// 后台轮询间隔；蓝牙连接变化不要求秒级响应。
const POLL_INTERVAL: Duration = Duration::from_secs(5);

/// 工作线程：每 5 秒推一帧已连接设备快照。`stop` 由 `Service::drop` 置位。
pub(super) fn run(tx: mpsc::SyncSender<Vec<Device>>, stop: Arc<AtomicBool>) {
    while !stop.load(Ordering::Relaxed) {
        let devices = read_connected_devices();
        // 队列满时丢旧帧即可；下一轮会重新取全量快照。
        let _ = tx.try_send(devices);
        for _ in 0..(POLL_INTERVAL.as_millis() / 100) {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// 调用 `system_profiler` 并解析；命令失败或格式不认识时返回空列表，不阻塞 UI。
fn read_connected_devices() -> Vec<Device> {
    let Ok(output) = std::process::Command::new("system_profiler")
        .arg("SPBluetoothDataType")
        .arg("-json")
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let mut devices = parse_snapshot(&output.stdout).unwrap_or_default();
    if devices.is_empty() {
        return devices;
    }
    // 电量来自 ioreg，命令失败时保留无电量的设备列表，不影响连接状态展示。
    let batteries = std::process::Command::new("ioreg")
        .args(["-r", "-c", "IOHIDDevice", "-l"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| parse_batteries(&o.stdout))
        .unwrap_or_default();
    for device in &mut devices {
        let by_address = device.id.strip_prefix("mac:").unwrap_or("").to_ascii_lowercase();
        let key = by_address.replace(':', "");
        device.battery = batteries
            .get(&key)
            .or_else(|| batteries.get(&device.name.to_ascii_lowercase()))
            .copied();
    }
    devices
}

/// 从 `ioreg` 文本里提取设备电量，返回「蓝牙地址十六进制 / 设备名小写」到百分比的映射。
///
/// ioreg 每个设备块形如：
///   `"BD_ADDR" = <00812af27800>` + `"BatteryPercent" = 98`
/// 兼容 `BatteryPercent` 缺失、地址用 `DeviceAddress` 命名的版本；只按块取同一设备的
/// 地址与电量，避免把相邻设备的属性串到一起。
fn parse_batteries(bytes: &[u8]) -> Option<std::collections::HashMap<String, u8>> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut map = std::collections::HashMap::new();
    // 以顶层 `+-o` 设备节点切块（缩进 0 的行），每个块内独立找地址和电量，
    // 避免把相邻设备的属性串到一起。
    let mut current = String::new();
    let mut flush = |block: &str, map: &mut std::collections::HashMap<String, u8>| {
        let percent = field_value(block, "BatteryPercent")
            .and_then(|v| v.trim().parse::<u8>().ok())
            .filter(|v| *v <= 100);
        let Some(percent) = percent else { return };
        if let Some(addr) = field_value(block, "BD_ADDR").or_else(|| field_value(block, "DeviceAddress")) {
            let hex: String = addr.chars().filter(|c| c.is_ascii_hexdigit()).collect();
            if !hex.is_empty() {
                map.insert(hex.to_ascii_lowercase(), percent);
            }
        }
        if let Some(name) = field_value(block, "Product").or_else(|| field_value(block, "Name")) {
            map.insert(name.trim().to_ascii_lowercase(), percent);
        }
    };
    for line in text.lines() {
        if line.starts_with("+-o ") {
            if !current.is_empty() {
                flush(&current, &mut map);
            }
            current.clear();
        }
        current.push_str(line);
        current.push('\n');
    }
    if !current.is_empty() {
        flush(&current, &mut map);
    }
    Some(map)
}

/// 取 `Key = Value` 形式的属性；ioreg 的字符串值带引号，数字/字节不带。
fn field_value(block: &str, key: &str) -> Option<String> {
    for line in block.lines() {
        // ioreg 用 `|` / ' ' / '`' 画树形层级，属性名前的这些符号要一并跳过。
        let line = line.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, '|' | '`'));
        let needle = format!("\"{key}\" = ");
        if let Some(rest) = line.strip_prefix(&needle) {
            let value = rest.trim();
            return Some(value.trim_matches('"').to_owned());
        }
    }
    None
}

/// 从 JSON 里取第一个存在的键，兼容不同 macOS 版本的大小写差异。
fn field<'a>(value: &'a serde_json::Value, keys: &[&str]) -> Option<&'a serde_json::Value> {
    keys.iter().find_map(|key| value.get(*key))
}

/// 解析 `system_profiler` 的 JSON，只保留 `device_connected` 里的设备。
///
/// 配对但未连接的设备不进列表，否则空状态文案会误导用户以为设备已连接。
fn parse_snapshot(bytes: &[u8]) -> Option<Vec<Device>> {
    let root: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let entries = field(&root, &["SPBluetoothDataType"])?.as_array()?;
    let first = entries.first()?;
    let connected = field(first, &["device_connected", "Devices_connected"])?.as_array()?;

    let mut devices = Vec::new();
    for entry in connected {
        let Some(object) = entry.as_object() else { continue };
        for (name, info) in object {
            let name = name.trim();
            if name.is_empty() {
                continue;
            }
            let address = field(info, &["device_address", "device_address_raw"])
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            let minor = field(info, &["device_minorType", "device_minor_type"])
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            // 设备名被用户改过时，minorType/服务描述还能提供类别线索。
            let kind_hint = format!("{name} {minor}");
            let id = if address.is_empty() {
                format!("macos:{}", name.to_ascii_uppercase())
            } else {
                format!("mac:{}", address.to_ascii_uppercase())
            };
            devices.push(Device {
                id,
                name: name.to_owned(),
                battery: None,
                kind: device_kind(&kind_hint, false, None),
                receiver_icon_kind: None,
                reading: None,
                charging_only: None,
                connected: true,
                airpods_supported: false,
                airpods: None,
            });
        }
    }
    Some(devices)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bt::DeviceKind;

    #[test]
    fn parses_only_connected_devices() {
        let json = br#"{
          "SPBluetoothDataType": [{
            "device_connected": [
              {"Magic Trackpad": {
                "device_address": "00:81:2A:F2:78:00",
                "device_minorType": "Magic Trackpad"
              }},
              {"BT5.0 KB": {"device_address": "F4:EE:25:E6:C9:52", "device_minorType": "Keyboard"}}
            ],
            "device_not_connected": [
              {"iPad": {"device_address": "34:42:62:5F:9B:8B"}}
            ]
          }]
        }"#;
        let devices = parse_snapshot(json).expect("应解析成功");
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].name, "Magic Trackpad");
        assert_eq!(devices[0].kind, DeviceKind::Trackpad);
        assert_eq!(devices[0].id, "mac:00:81:2A:F2:78:00");
        assert!(devices[0].connected);
        assert_eq!(devices[0].battery, None);
        assert_eq!(devices[1].kind, DeviceKind::Keyboard);
    }

    #[test]
    fn malformed_snapshot_yields_empty_list() {
        assert_eq!(parse_snapshot(b"not json"), None);
        assert_eq!(parse_snapshot(br#"{"SPBluetoothDataType":[]}"#), None);
        assert!(parse_snapshot(br#"{"SPBluetoothDataType":[{"device_connected":[]}]}"#)
            .expect("空数组是合法快照")
            .is_empty());
    }

    #[test]
    fn parses_battery_by_address_and_name() {
        let ioreg = br#"+-o IOHIDUserDevice  <class IOHIDUserDevice>
  |   "Product" = "Magic Trackpad"
  |   "BD_ADDR" = <00812af27800>
  |   "BatteryPercent" = 98
+-o IOHIDUserDevice  <class IOHIDUserDevice>
  |   "Product" = "Magic Mouse"
  |   "BD_ADDR" = <5873d8e9492e>
  |   "BatteryPercent" = 42
"#;
        let batteries = parse_batteries(ioreg).expect("应解析电量");
        assert_eq!(batteries.get("00812af27800"), Some(&98), "地址去掉分隔符后匹配");
        assert_eq!(batteries.get("magic trackpad"), Some(&98), "名称兜底匹配");
        assert_eq!(batteries.get("5873d8e9492e"), Some(&42));
        assert_eq!(batteries.get("magic mouse"), Some(&42));
    }

    #[test]
    fn battery_out_of_range_is_ignored() {
        let ioreg = br#"+-o Dev
  |   "Product" = "Odd"
  |   "BatteryPercent" = 128
"#;
        let batteries = parse_batteries(ioreg).expect("应解析电量");
        assert!(batteries.is_empty(), "超过 100 的读数视为无效");
    }
}
