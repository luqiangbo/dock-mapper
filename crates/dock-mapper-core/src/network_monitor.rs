//! Windows interface counters: stable active-link tracking with optional explicit adapter selection
//! and single-interface error resilience (never blanks out speed on transient interface hiccups).

use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use windows::Win32::{NetworkManagement::IpHelper::*, Networking::WinSock::AF_UNSPEC};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkInterfaceInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub hardware: bool,
    pub up: bool,
}

#[derive(Clone, Debug)]
struct Interface {
    id: u64,
    index: u32,
    alias: String,
    hardware: bool,
    filter: bool,
    connector_present: bool,
    media_connected: bool,
    up: bool,
    kind: u32,
}

fn is_physical_link(i: &Interface) -> bool {
    i.up
        && i.hardware
        && !i.filter
        && i.connector_present
        && i.media_connected
        && i.kind != 24
        && i.kind != 131
}

fn select(
    interfaces: &[Interface],
    preferred_name: Option<&str>,
    default_route_index: Option<u32>,
) -> Vec<Interface> {
    if let Some(target) = preferred_name.map(str::trim).filter(|s| !s.is_empty()) {
        let matched: Vec<_> = interfaces
            .iter()
            .filter(|i| {
                i.up
                    && !i.filter
                    && i.kind != 24
                    && (i.alias.eq_ignore_ascii_case(target) || i.id.to_string() == target)
            })
            .cloned()
            .collect();
        if !matched.is_empty() {
            return matched;
        }
    }

    // Prefer the physical interface owning the default route if available to avoid
    // summing unrelated virtual/WSL/Hyper-V bridges that cause traffic jitter.
    if let Some(route_idx) = default_route_index {
        let routed_physical: Vec<_> = interfaces
            .iter()
            .filter(|i| is_physical_link(i) && i.index == route_idx)
            .cloned()
            .collect();
        if !routed_physical.is_empty() {
            return routed_physical;
        }
    }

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
        .filter(|i| i.up && !i.filter && i.kind != 24 && Some(i.index) == default_route_index)
        .take(1)
        .cloned()
        .collect()
}

const MIN_SAMPLE_INTERVAL: Duration = Duration::from_millis(250);
const MAX_STALE_INTERVAL: Duration = Duration::from_secs(15);

#[derive(Default)]
struct Baselines(HashMap<u64, (u64, u64, Instant, (f64, f64))>);
impl Baselines {
    fn sample(&mut self, id: u64, received: u64, sent: u64, now: Instant) -> (f64, f64) {
        if let Some(&(rx, tx, at, last_rate)) = self.0.get(&id) {
            let delta = now.saturating_duration_since(at);
            if delta < MIN_SAMPLE_INTERVAL {
                return last_rate;
            }
            if delta > MAX_STALE_INTERVAL || received < rx || sent < tx {
                self.0.insert(id, (received, sent, now, (0.0, 0.0)));
                return (0.0, 0.0);
            }
            let elapsed = delta.as_secs_f64();
            let rate = ((sent - tx) as f64 / elapsed, (received - rx) as f64 / elapsed);
            self.0.insert(id, (received, sent, now, rate));
            rate
        } else {
            self.0.insert(id, (received, sent, now, (0.0, 0.0)));
            (0.0, 0.0)
        }
    }
}

fn wide_to_string(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end]).trim().to_string()
}

pub fn list_network_interfaces() -> Result<Vec<NetworkInterfaceInfo>, String> {
    unsafe {
        let mut table = std::ptr::null_mut();
        GetIfTable2(&mut table).ok().map_err(|e| e.to_string())?;
        if table.is_null() {
            return Err("Windows 未返回网卡列表".into());
        }
        let rows =
            std::slice::from_raw_parts((*table).Table.as_ptr(), (*table).NumEntries as usize);
        let mut out = Vec::new();
        for r in rows {
            let flags = r.InterfaceAndOperStatusFlags._bitfield;
            let hardware = flags & 1 != 0;
            let filter = flags & 2 != 0;
            let up = r.OperStatus.0 == 1;
            if filter || r.Type == 24 || !up {
                continue;
            }
            let name = wide_to_string(&r.Alias);
            if name.is_empty() {
                continue;
            }
            out.push(NetworkInterfaceInfo {
                id: r.InterfaceLuid.Value.to_string(),
                name,
                description: wide_to_string(&r.Description),
                hardware,
                up,
            });
        }
        FreeMibTable(table.cast());
        out.sort_by(|a, b| b.hardware.cmp(&a.hardware).then_with(|| a.name.cmp(&b.name)));
        Ok(out)
    }
}

#[derive(Default)]
pub struct NetworkMonitor {
    interfaces: Vec<Interface>,
    preferred_interface: Option<String>,
    refreshed: Option<Instant>,
    baseline: Baselines,
}

impl NetworkMonitor {
    pub fn set_preferred_interface(&mut self, name: Option<String>) {
        let normalized = name.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
        if self.preferred_interface != normalized {
            self.preferred_interface = normalized;
            self.refreshed = None;
        }
    }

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
                    Interface {
                        id: r.InterfaceLuid.Value,
                        index: r.InterfaceIndex,
                        alias: wide_to_string(&r.Alias),
                        hardware: flags & 1 != 0,
                        filter: flags & 2 != 0,
                        connector_present: flags & 4 != 0,
                        media_connected: flags & 16 == 0,
                        up: r.OperStatus.0 == 1,
                        kind: r.Type,
                    }
                })
                .collect();
            FreeMibTable(table.cast());

            let default_route = {
                let mut routes = std::ptr::null_mut();
                if GetIpForwardTable2(AF_UNSPEC, &mut routes).is_ok() && !routes.is_null() {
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
                } else {
                    None
                }
            };

            self.interfaces = select(
                &interfaces,
                self.preferred_interface.as_deref(),
                default_route,
            );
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
        let mut last_error = None;
        for interface in &self.interfaces {
            let mut row = MIB_IF_ROW2::default();
            row.InterfaceLuid.Value = interface.id;
            let result = unsafe { GetIfEntry2(&mut row) };
            if result.is_err() || row.OperStatus.0 != 1 {
                if let Err(error) = result.ok() {
                    last_error = Some(format!("读取网卡计数失败：{error}"));
                }
                // Schedule refresh on next tick without dropping healthy interfaces in this cycle.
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
        if !available {
            if let Some(error) = last_error {
                return Err(error);
            }
        }
        Ok((upload, download, available))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interface(id: u32, alias: &str, hardware: bool) -> Interface {
        Interface {
            id: id.into(),
            index: id,
            alias: alias.to_string(),
            hardware,
            filter: false,
            connector_present: hardware,
            media_connected: true,
            up: true,
            kind: 6,
        }
    }

    #[test]
    fn explicit_preferred_interface_wins_over_default_route() {
        let interfaces = [
            interface(1, "Ethernet", true),
            interface(2, "Wi-Fi", true),
        ];
        let selected = select(&interfaces, Some("Wi-Fi"), Some(1));
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].alias, "Wi-Fi");
    }

    #[test]
    fn default_route_physical_adapter_is_preferred_to_avoid_bridge_jitter() {
        let interfaces = [
            interface(1, "Ethernet", true),
            interface(2, "WSL Bridge", true),
            interface(3, "VPN", false),
        ];
        let selected = select(&interfaces, None, Some(1));
        assert_eq!(selected.len(), 1);
        assert_eq!(selected[0].index, 1);
    }

    #[test]
    fn stale_gap_resets_counter_without_spiking() {
        let now = Instant::now();
        let mut baseline = Baselines::default();
        assert_eq!(baseline.sample(1, 100, 200, now), (0.0, 0.0));
        assert_eq!(
            baseline.sample(1, 1100, 700, now + Duration::from_secs(1)),
            (500.0, 1000.0)
        );
        // After a long gap (>15s), baseline resets cleanly instead of returning a distorted spike
        assert_eq!(
            baseline.sample(1, 50_000, 50_000, now + Duration::from_secs(20)),
            (0.0, 0.0)
        );
    }
}
