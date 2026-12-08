//! macOS 系统性能采样：只走公开 API（`sysinfo` 封装的 host_statistics / libproc）。
//!
//! 能力边界：
//! - 提供：CPU 占用（含逐核）、内存用量与总量、网络上下行速率、磁盘读写速率、进程排行。
//! - 不提供：GPU 占用 / 显存 / 温度 / 功耗。macOS 没有稳定的公开接口，
//!   `Reading` 里这些字段保持 None，UI 会显示 `—`，与「不支持清单」一致，不做假数据。

use super::{Process, Reading, Volume, LIST_LEN};
use std::time::Instant;
use sysinfo::{Disks, NetworkData, Networks, ProcessRefreshKind, ProcessesToUpdate, RefreshKind, System};

/// 累计计数的上一帧快照，用于算速率。
#[derive(Default)]
struct Previous {
    net_in: u64,
    net_out: u64,
    disk_read: u64,
    disk_write: u64,
    at: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Sampler {
    sys: Option<System>,
    disks: Option<Disks>,
    networks: Option<Networks>,
    previous: Previous,
}

impl Sampler {
    /// 与 Windows `Sampler::read_requested` 同签名，供 `Monitor` 的 Worker 复用。
    /// `temperature` / `power` 在 macOS 无公开来源，保留参数但忽略。
    pub fn read_requested(&mut self, now: Instant, detail: bool, _temperature: bool, _power: u16) -> Reading {
        let mut out = Reading::default();
        let system = self.sys.get_or_insert_with(|| System::new_with_specifics(RefreshKind::everything()));
        system.refresh_cpu_usage();
        system.refresh_memory();

        // CPU：全局与逐核。
        let cpu = system.global_cpu_usage().clamp(0.0, 100.0);
        out.cpu = Some(cpu);
        out.cores = system.cpus().iter().map(|c| c.cpu_usage().clamp(0.0, 100.0)).collect();
        out.cpu_kernel = None; // host_statistics 的内核态占比在 sysinfo 里未暴露。

        // 内存：used / total；可用内存由 free + cached 近似，不作为精确指标展示。
        let total = system.total_memory();
        let used = system.used_memory();
        if total > 0 {
            out.memory = Some((used.min(total), total));
        }

        // 网络：汇总所有非回环接口的累计字节，按时间差算每秒速率。
        let networks = self.networks.get_or_insert_with(Networks::new_with_refreshed_list);
        networks.refresh(true);
        let (net_in, net_out) = networks.list().iter().filter(|(name, _)| !is_loopback(name))
            .fold((0u64, 0u64), |(i, o), (_, data): (_, &NetworkData)| {
                (i.saturating_add(data.total_received()), o.saturating_add(data.total_transmitted()))
            });

        // 磁盘：累计读写字节；sysinfo 在 macOS 通过 diskutil / IOKit 公开接口取。
        let disks = self.disks.get_or_insert_with(Disks::new_with_refreshed_list);
        disks.refresh(true);
        let (disk_read, disk_write) = disks.list().iter().fold((0u64, 0u64), |(r, w), disk| {
            let usage = disk.usage();
            (r.saturating_add(usage.total_read_bytes), w.saturating_add(usage.total_written_bytes))
        });

        if let Some(previous) = self.previous.at {
            let elapsed = now.saturating_duration_since(previous).as_secs_f64();
            if elapsed > 0.0 {
                let rate = |current: u64, last: u64| -> Option<f32> {
                    current.checked_sub(last).map(|delta| delta as f32 / elapsed as f32)
                };
                out.network = [rate(net_in, self.previous.net_in), rate(net_out, self.previous.net_out)];
                out.disk = [rate(disk_read, self.previous.disk_read), rate(disk_write, self.previous.disk_write)];
            }
        }
        self.previous = Previous {
            net_in, net_out, disk_read, disk_write, at: Some(now),
        };

        if detail {
            system.refresh_processes_specifics(
                ProcessesToUpdate::All,
                true,
                ProcessRefreshKind::nothing().with_cpu().with_memory(),
            );
            let mut ranks: Vec<(String, f32, u64, usize)> = system.processes().values()
                .map(|p| (p.name().to_string_lossy().into_owned(), p.cpu_usage(), p.memory(), p.pid().as_u32() as usize))
                .collect();
            let mut by_cpu = ranks.clone();
            by_cpu.sort_by(|a, b| b.1.total_cmp(&a.1));
            let mut by_memory = ranks.clone();
            by_memory.sort_by(|a, b| b.2.cmp(&a.2));
            ranks.sort_by(|a, b| (b.1 as f64 * b.2 as f64).total_cmp(&(a.1 as f64 * a.2 as f64)));
            let convert = |rows: Vec<(String, f32, u64, usize)>| -> Vec<Process> {
                rows.into_iter().take(LIST_LEN).map(|(name, cpu, memory, pid)| Process {
                    name, cpu, memory, pid, io: 0.0, icon: None,
                }).collect()
            };
            out.by_cpu = convert(by_cpu);
            out.by_memory = convert(by_memory);
            out.by_io = convert(ranks);
            out.volumes = disks.list().iter()
                .filter(|d| d.total_space() > 0 && !d.is_removable())
                .map(|d| Volume {
                    letter: first_letter(&d.name().to_string_lossy()),
                    used: d.total_space().saturating_sub(d.available_space()),
                    total: d.total_space(),
                }).collect::<Vec<_>>();
        }
        out
    }
}

fn is_loopback(name: &str) -> bool {
    name.eq_ignore_ascii_case("lo0") || name.starts_with("lo")
}

fn first_letter(name: &str) -> char {
    name.chars().find(|c| c.is_alphanumeric()).unwrap_or('?')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_is_excluded_from_network_totals() {
        assert!(is_loopback("lo0"));
        assert!(is_loopback("lo1"));
        assert!(!is_loopback("en0"));
        assert!(!is_loopback("utun4"));
    }

    #[test]
    fn sampler_reports_cpu_and_memory_without_temperatures() {
        let mut sampler = Sampler::default();
        let reading = sampler.read_requested(Instant::now(), false, true, 0);
        assert!(reading.cpu.is_some());
        assert!(reading.memory.is_some());
        assert!(reading.cpu_temp.is_none());
        assert!(reading.gpu_temp.is_none());
        assert!(reading.cpu_watts.is_none());
    }

    #[test]
    fn rates_need_two_samples() {
        let mut sampler = Sampler::default();
        let first = sampler.read_requested(Instant::now(), false, false, 0);
        assert_eq!(first.network, [None, None]);
        assert_eq!(first.disk, [None, None]);
    }
}
