//! Windows interface counters: physical links once, one default route as fallback.
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use windows::Win32::{NetworkManagement::IpHelper::*, Networking::WinSock::AF_UNSPEC};

#[derive(Clone)]
struct Interface {
    id: u64,
    index: u32,
    hardware: bool,
    filter: bool,
    connector_present: bool,
    media_connected: bool,
    up: bool,
    kind: u32,
    name: String,
}

/// 识别常见虚拟桥接/过滤/捕获/蓝牙/Hyper-V/代理适配器，避免与主物理网卡重复叠加计费。
fn is_excluded_virtual_adapter(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    const EXCLUDED_TOKENS: &[&str] = &[
        "npcap",
        "winpcap",
        "wfp ",
        "qos ",
        "hyper-v",
        "vethernet",
        "wi-fi direct",
        "microsoft wi-fi direct",
        "bluetooth",
        "loopback",
        "teredo",
        "isatap",
        "6to4",
        "wan miniport",
        "kernel debug",
        "virtualbox",
        "vmware",
        "tap-windows",
        "wintun",
        "tailscale",
        "zerotier",
        "clash",
        "mihomo",
        "sing-box",
        "wireguard",
        "filter",
    ];
    EXCLUDED_TOKENS.iter().any(|tok| lower.contains(tok))
}

fn is_physical_link(i: &Interface) -> bool {
    i.up && i.hardware
        && !i.filter
        && i.connector_present
        && i.media_connected
        && i.kind != 24
        && i.kind != 131
        && !is_excluded_virtual_adapter(&i.name)
}

fn select(interfaces: &[Interface], fallback: Option<u32>) -> Vec<Interface> {
    let physical: Vec<_> = interfaces
        .iter()
        .filter(|i| is_physical_link(i))
        .cloned()
        .collect();
    if !physical.is_empty() {
        return physical;
    }
    interfaces
        .iter()
        .filter(|i| i.up && !i.filter && i.kind != 24 && Some(i.index) == fallback)
        .take(1)
        .cloned()
        .collect()
}

const MIN_SAMPLE_INTERVAL: Duration = Duration::from_millis(250);

#[derive(Default)]
struct Baselines(HashMap<u64, (u64, u64, Instant, (f64, f64))>);
impl Baselines {
    fn sample(&mut self, id: u64, received: u64, sent: u64, now: Instant) -> (f64, f64) {
        if let Some(&(rx, tx, at, last_rate)) = self.0.get(&id) {
            let delta = now.saturating_duration_since(at);
            if delta < MIN_SAMPLE_INTERVAL {
                return last_rate;
            }
            if received < rx || sent < tx {
                self.0.insert(id, (received, sent, now, (0.0, 0.0)));
                return (0.0, 0.0);
            }
            let elapsed = delta.as_secs_f64();
            let rate = (
                (sent - tx) as f64 / elapsed,
                (received - rx) as f64 / elapsed,
            );
            self.0.insert(id, (received, sent, now, rate));
            rate
        } else {
            self.0.insert(id, (received, sent, now, (0.0, 0.0)));
            (0.0, 0.0)
        }
    }
}

#[derive(Default)]
pub struct NetworkMonitor {
    interfaces: Vec<Interface>,
    refreshed: Option<Instant>,
    baseline: Baselines,
}
impl NetworkMonitor {
    pub fn reset(&mut self) {
        self.baseline.0.clear();
        self.refreshed = None;
    }

    fn refresh(&mut self, now: Instant) -> Result<(), String> {
        unsafe {
            let mut table = std::ptr::null_mut();
            GetIfTable2(&mut table).ok().map_err(|e| e.to_string())?;
            if table.is_null() {
                return Err("Windows 未返回网卡列表".into());
            }
            let rows =
                std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
            let interfaces: Vec<_> = rows
                .iter()
                .map(|r| {
                    let flags = r.InterfaceAndOperStatusFlags._bitfield;
                    let desc_len = r
                        .Description
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(r.Description.len());
                    let alias_len = r
                        .Alias
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(r.Alias.len());
                    let desc = String::from_utf16_lossy(&r.Description[..desc_len]);
                    let alias = String::from_utf16_lossy(&r.Alias[..alias_len]);
                    Interface {
                        id: r.InterfaceLuid.Value,
                        index: r.InterfaceIndex,
                        hardware: flags & 1 != 0,
                        filter: flags & 2 != 0,
                        connector_present: flags & 4 != 0,
                        media_connected: flags & 16 == 0,
                        up: r.OperStatus.0 == 1,
                        kind: r.Type,
                        name: format!("{alias} {desc}"),
                    }
                })
                .collect();
            FreeMibTable(table.cast());
            let fallback = if interfaces.iter().any(is_physical_link) {
                None
            } else {
                let mut routes = std::ptr::null_mut();
                GetIpForwardTable2(AF_UNSPEC, &mut routes)
                    .ok()
                    .map_err(|e| e.to_string())?;
                if routes.is_null() {
                    return Err("Windows 未返回路由列表".into());
                }
                let rows = std::slice::from_raw_parts(
                    (*routes).Table.as_ptr(),
                    (*routes).NumEntries as usize,
                );
                let best = rows
                    .iter()
                    .filter(|r| {
                        !r.Loopback
                            && r.DestinationPrefix.PrefixLength == 0
                            && interfaces
                                .iter()
                                .any(|i| i.up && i.index == r.InterfaceIndex)
                    })
                    .min_by_key(|r| (r.Metric, r.InterfaceIndex))
                    .map(|r| r.InterfaceIndex);
                FreeMibTable(routes.cast());
                best
            };
            self.interfaces = select(&interfaces, fallback);
            self.baseline
                .0
                .retain(|id, _| self.interfaces.iter().any(|i| i.id == *id));
            self.refreshed = Some(now);
            Ok(())
        }
    }

    pub fn sample(&mut self, now: Instant) -> Result<(f64, f64, bool), String> {
        if self
            .refreshed
            .is_none_or(|at| now.duration_since(at) >= Duration::from_secs(5))
        {
            if let Err(error) = self.refresh(now) {
                self.reset();
                return Err(error);
            }
        }
        let (mut upload, mut download, mut available) = (0.0, 0.0, false);
        let mut failed = None;
        for interface in &self.interfaces {
            let mut row = MIB_IF_ROW2::default();
            row.InterfaceLuid.Value = interface.id;
            let result = unsafe { GetIfEntry2(&mut row) };
            if result.is_err() || row.OperStatus.0 != 1 {
                if let Err(error) = result.ok() {
                    failed = Some(format!("读取网卡计数失败：{error}"));
                }
                self.refreshed = None;
                self.baseline.0.remove(&interface.id);
                continue;
            }
            let (up, down) = self
                .baseline
                .sample(interface.id, row.InOctets, row.OutOctets, now);
            upload += up;
            download += down;
            available = true;
        }
        if let Some(error) = failed {
            return Err(error);
        }
        Ok((upload, download, available))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn interface(id: u32, hardware: bool) -> Interface {
        Interface {
            id: id.into(),
            index: id,
            hardware,
            filter: false,
            connector_present: hardware,
            media_connected: true,
            up: true,
            kind: 6,
            name: format!("Ethernet {id}"),
        }
    }
    #[test]
    fn physical_links_are_summed_once_without_adding_the_vpn_tunnel() {
        let mut virtual_hw = interface(4, true);
        virtual_hw.name = "vEthernet (Default Switch) Hyper-V Virtual Ethernet Adapter".into();
        let mut filter_if = interface(5, true);
        filter_if.filter = true;
        let mut loopback_if = interface(6, true);
        loopback_if.kind = 24;
        let mut tunnel_if = interface(7, true);
        tunnel_if.kind = 131;

        let interfaces = [
            interface(1, true),
            interface(2, true),
            interface(3, false),
            virtual_hw,
            filter_if,
            loopback_if,
            tunnel_if,
        ];
        let selected = select(&interfaces, Some(3));
        assert_eq!(
            selected.iter().map(|i| i.index).collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(
            select(&[interface(3, false), interface(4, false)], Some(3)).len(),
            1
        );
        assert!(
            select(
                &[Interface {
                    up: false,
                    ..interface(1, true)
                }],
                None
            )
            .is_empty()
        );
    }
    #[test]
    fn counters_use_each_interfaces_elapsed_time_and_reconnect_without_spikes() {
        let now = Instant::now();
        let mut baseline = Baselines::default();
        assert_eq!(baseline.sample(1, 100, 200, now), (0.0, 0.0));
        assert_eq!(
            baseline.sample(1, 200, 250, now + Duration::from_millis(500)),
            (100.0, 200.0)
        );
        assert_eq!(baseline.sample(2, 90000, 80000, now), (0.0, 0.0));
        assert_eq!(
            baseline.sample(1, 0, 0, now + Duration::from_secs(1)),
            (0.0, 0.0)
        );
        baseline.0.clear();
        assert_eq!(
            baseline.sample(1, 100000, 200000, now + Duration::from_secs(10)),
            (0.0, 0.0)
        );
    }
}
