//! Windows interface counters: default-route physical NIC preferred, deduplicated physical links as fallback.
use std::{
    collections::HashMap,
    time::{Duration, Instant},
};
use windows::Win32::{NetworkManagement::IpHelper::*, Networking::WinSock::AF_UNSPEC};

const IF_TYPE_ETHERNET_CSMACD: u32 = 6;
const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
const IF_TYPE_IEEE80211: u32 = 71;

#[derive(Clone, Debug)]
struct Interface {
    id: u64,
    index: u32,
    hardware: bool,
    filter: bool,
    connector_present: bool,
    media_connected: bool,
    up: bool,
    kind: u32,
    alias: String,
    description: String,
    name: String,
}

impl Interface {
    fn diag_summary(&self) -> String {
        format!(
            "{} ({}) [IfType={}, HW={}, Filter={}]",
            self.alias, self.description, self.kind, self.hardware, self.filter
        )
    }
}

/// 匹配独立词边界（前后非 ASCII 字母数字），避免短词（如 `tun`/`tap`/`wsl`/`vpn`）误伤真实网卡名。
fn contains_word_token(haystack_lower: &str, token: &str) -> bool {
    let bytes = haystack_lower.as_bytes();
    let tlen = token.len();
    if tlen == 0 || bytes.len() < tlen {
        return false;
    }
    let mut start = 0;
    while let Some(pos) = haystack_lower[start..].find(token) {
        let idx = start + pos;
        let before_ok = idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric();
        let after_idx = idx + tlen;
        let after_ok = after_idx == bytes.len() || !bytes[after_idx].is_ascii_alphanumeric();
        if before_ok && after_ok {
            return true;
        }
        start = idx + 1;
    }
    false
}

/// 识别常见虚拟桥接/隧道/代理/过滤/捕获/蓝牙/Hyper-V 适配器，避免与真实物理网卡重复叠加计费。
fn is_excluded_virtual_adapter(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    const SUBSTRING_TOKENS: &[&str] = &[
        "npcap",
        "winpcap",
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
        "miniport",
        "kernel debug",
        "virtualbox",
        "vmware",
        "tap-windows",
        "openvpn",
        "wintun",
        "tailscale",
        "zerotier",
        "clash",
        "mihomo",
        "sing-box",
        "singbox",
        "flclash",
        "nekoray",
        "wireguard",
        "docker",
        "virtual",
        "filter",
        "lightweight",
        "packet scheduler",
        "mac bridge",
    ];
    if SUBSTRING_TOKENS.iter().any(|tok| lower.contains(tok)) {
        return true;
    }
    const WORD_TOKENS: &[&str] = &["tun", "tap", "wsl", "vpn", "wfp", "qos", "npf", "proxy"];
    WORD_TOKENS
        .iter()
        .any(|tok| contains_word_token(&lower, tok))
}

fn is_physical_link(i: &Interface) -> bool {
    i.up && i.hardware
        && !i.filter
        && i.connector_present
        && i.media_connected
        && matches!(i.kind, IF_TYPE_ETHERNET_CSMACD | IF_TYPE_IEEE80211)
        && !is_excluded_virtual_adapter(&i.name)
}

/// 选择用于统计网速的活动网卡：
/// 1. 若默认路由命中的正是有效物理网卡（Ethernet/Wi-Fi），优先仅统计该默认路由物理网卡，避免多网卡/副网卡叠加导致与任务管理器主网卡偏差；
/// 2. 若默认路由指向虚拟/TUN 代理网卡（如 Clash/Mihomo/Sing-box/WireGuard），则回退到严格过滤后的真实物理网卡集合（零重复叠加）；
/// 3. 若无任何物理网卡（如纯虚拟化环境），再回退到默认路由接口。
fn select(interfaces: &[Interface], default_route: Option<u32>) -> Vec<Interface> {
    let physical: Vec<_> = interfaces
        .iter()
        .filter(|i| is_physical_link(i))
        .cloned()
        .collect();
    if let Some(route_idx) = default_route {
        if let Some(primary) = physical.iter().find(|i| i.index == route_idx) {
            return vec![primary.clone()];
        }
    }
    if !physical.is_empty() {
        return physical;
    }
    interfaces
        .iter()
        .filter(|i| {
            i.up && !i.filter
                && i.kind != IF_TYPE_SOFTWARE_LOOPBACK
                && Some(i.index) == default_route
        })
        .take(1)
        .cloned()
        .collect()
}

fn format_selection_diagnostic(
    all_interfaces: &[Interface],
    selected: &[Interface],
    default_route: Option<u32>,
) -> String {
    let included: Vec<String> = selected.iter().map(Interface::diag_summary).collect();
    let excluded: Vec<String> = all_interfaces
        .iter()
        .filter(|i| i.up && !selected.iter().any(|s| s.id == i.id))
        .map(Interface::diag_summary)
        .collect();
    format!(
        "网卡统计口径更新 default_route={:?} | 计入({}): [{}] | 排除活动网卡({}): [{}]",
        default_route,
        included.len(),
        if included.is_empty() {
            "无".to_string()
        } else {
            included.join("; ")
        },
        excluded.len(),
        if excluded.is_empty() {
            "无".to_string()
        } else {
            excluded.join("; ")
        },
    )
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
    last_selected_ids: Vec<u64>,
    has_logged_initial: bool,
    pending_diagnostic: Option<String>,
    refreshed: Option<Instant>,
    baseline: Baselines,
}
impl NetworkMonitor {
    pub fn reset(&mut self) {
        self.baseline.0.clear();
        self.refreshed = None;
    }

    pub fn take_diagnostic_log(&mut self) -> Option<String> {
        self.pending_diagnostic.take()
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
                    let description = String::from_utf16_lossy(&r.Description[..desc_len]);
                    let alias = String::from_utf16_lossy(&r.Alias[..alias_len]);
                    let name = format!("{alias} {description}");
                    Interface {
                        id: r.InterfaceLuid.Value,
                        index: r.InterfaceIndex,
                        hardware: flags & 1 != 0,
                        filter: flags & 2 != 0,
                        connector_present: flags & 4 != 0,
                        media_connected: flags & 16 == 0,
                        up: r.OperStatus.0 == 1,
                        kind: r.Type,
                        alias,
                        description,
                        name,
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
                            r.Loopback == 0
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

            let selected = select(&interfaces, default_route);
            let mut selected_ids: Vec<u64> = selected.iter().map(|i| i.id).collect();
            selected_ids.sort_unstable();
            if !self.has_logged_initial || selected_ids != self.last_selected_ids {
                self.pending_diagnostic =
                    Some(format_selection_diagnostic(&interfaces, &selected, default_route));
                self.last_selected_ids = selected_ids;
                self.has_logged_initial = true;
            }

            self.interfaces = selected;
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
        let alias = format!("Ethernet {id}");
        let description = format!("Intel(R) Ethernet Controller #{id}");
        let name = format!("{alias} {description}");
        Interface {
            id: id.into(),
            index: id,
            hardware,
            filter: false,
            connector_present: hardware,
            media_connected: true,
            up: true,
            kind: IF_TYPE_ETHERNET_CSMACD,
            alias,
            description,
            name,
        }
    }

    #[test]
    fn virtual_and_proxy_adapters_are_excluded_without_false_positives() {
        for bad in [
            "Clash Meta TUN",
            "Mihomo Wintun Userspace Tunnel",
            "Sing-box tun0",
            "WireGuard Tunnel",
            "Tailscale",
            "ZeroTier One [abc]",
            "TAP-Windows Adapter V9",
            "VMware Virtual Ethernet Adapter",
            "VirtualBox Host-Only Ethernet Adapter",
            "vEthernet (WSL)",
            "vEthernet (Default Switch) Hyper-V Virtual Ethernet Adapter",
            "Npcap Loopback Adapter",
            "Bluetooth Device (Personal Area Network)",
            "Microsoft Wi-Fi Direct Virtual Adapter",
            "Realtek PCIe GbE Family Controller-QoS Packet Scheduler-0000",
            "Intel Wi-Fi 6E AX211-WFP Native MAC Layer LightWeight Filter-0000",
        ] {
            assert!(
                is_excluded_virtual_adapter(bad),
                "expected virtual/proxy adapter to be excluded: {bad}"
            );
        }
        for good in [
            "以太网 Realtek PCIe 2.5GbE Family Controller",
            "WLAN Intel(R) Wi-Fi 6E AX211 160MHz",
            "Ethernet Killer E3100G 2.5 Gigabit Ethernet Controller",
            "Wi-Fi MediaTek Wi-Fi 6E MT7922 (RZ616) 160MHz Wireless LAN Card",
        ] {
            assert!(
                !is_excluded_virtual_adapter(good),
                "expected physical adapter NOT to be excluded: {good}"
            );
        }
    }

    #[test]
    fn physical_links_prefer_default_route_and_fallback_when_route_is_tun() {
        let mut virtual_hw = interface(4, true);
        virtual_hw.name = "vEthernet (Default Switch) Hyper-V Virtual Ethernet Adapter".into();
        let mut filter_if = interface(5, true);
        filter_if.filter = true;
        let mut loopback_if = interface(6, true);
        loopback_if.kind = IF_TYPE_SOFTWARE_LOOPBACK;
        let mut tunnel_if = interface(7, true);
        tunnel_if.kind = 131;
        let mut prop_virtual_if = interface(8, true);
        prop_virtual_if.kind = 53; // IF_TYPE_PROP_VIRTUAL (Wintun / VPN)
        let mut wifi = interface(2, true);
        wifi.kind = IF_TYPE_IEEE80211;
        wifi.alias = "WLAN".into();
        wifi.description = "Intel(R) Wi-Fi 6E AX211".into();
        wifi.name = "WLAN Intel(R) Wi-Fi 6E AX211".into();

        let interfaces = [
            interface(1, true),
            wifi,
            interface(3, false),
            virtual_hw,
            filter_if,
            loopback_if,
            tunnel_if,
            prop_virtual_if,
        ];

        // Default route points to physical NIC 1 -> select only NIC 1 (no double-counting)
        let selected_primary = select(&interfaces, Some(1));
        assert_eq!(
            selected_primary.iter().map(|i| i.index).collect::<Vec<_>>(),
            vec![1]
        );

        // Default route points to TUN/virtual NIC 3 -> fall back to physical NICs [1, 2]
        let selected_when_tun = select(&interfaces, Some(3));
        assert_eq!(
            selected_when_tun.iter().map(|i| i.index).collect::<Vec<_>>(),
            vec![1, 2]
        );

        // No physical NICs -> fall back to default route
        assert_eq!(
            select(&[interface(3, false), interface(4, false)], Some(3)).len(),
            1
        );

        // Down NICs are ignored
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
        // Too-short interval (< 250ms) returns cached rate without division spike
        assert_eq!(
            baseline.sample(1, 150, 225, now + Duration::from_millis(100)),
            (0.0, 0.0)
        );
        // Real dt = 500ms: tx delta = 50 -> 100 B/s, rx delta = 100 -> 200 B/s
        assert_eq!(
            baseline.sample(1, 200, 250, now + Duration::from_millis(500)),
            (100.0, 200.0)
        );
        assert_eq!(baseline.sample(2, 90000, 80000, now), (0.0, 0.0));
        // Counter rollback -> reset to 0 without underflow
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
