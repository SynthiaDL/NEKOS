#[cfg(any(windows, target_os = "linux"))]
use anyhow::Context;
use anyhow::{Result, bail, ensure};
use std::{
    io::{self, BufRead, IsTerminal, Write},
    net::Ipv4Addr,
};

pub(super) async fn select() -> Result<Ipv4Addr> {
    #[cfg(windows)]
    let addresses =
        nekos_windows_isolation::wifi_ipv4_addresses().context("无法读取 Wi-Fi 网卡")?;
    #[cfg(target_os = "linux")]
    let addresses = linux_addresses().await?;
    #[cfg(not(any(windows, target_os = "linux")))]
    let addresses = Err::<Vec<Ipv4Addr>, _>(anyhow::anyhow!("当前平台请显式指定 IPv4:端口"))?;

    tracing::debug!(candidates = addresses.len(), "已读取 Wi-Fi IPv4 候选地址");
    let selected = tokio::task::spawn_blocking(move || {
        choose(
            addresses,
            io::stdin().is_terminal() && io::stderr().is_terminal(),
            io::stdin().lock(),
            io::stderr(),
        )
    })
    .await??;
    tracing::debug!(%selected, "已选定 Wi-Fi 监听地址");
    Ok(selected)
}

fn choose(
    mut addresses: Vec<Ipv4Addr>,
    interactive: bool,
    mut input: impl BufRead,
    mut output: impl Write,
) -> Result<Ipv4Addr> {
    addresses.retain(Ipv4Addr::is_private);
    addresses.sort_unstable();
    addresses.dedup();
    match addresses.as_slice() {
        [] => bail!("未找到已连接的 Wi-Fi 私网 IPv4 地址，请检查网络或显式指定 --bind IPv4:端口"),
        [ip] => return Ok(*ip),
        _ => {}
    }
    ensure!(
        interactive,
        "检测到多个 Wi-Fi 地址 {addresses:?}，非交互模式请显式指定 --bind IPv4:端口"
    );
    writeln!(output, "检测到多个 Wi-Fi 地址，请选择要监听的地址：")?;
    for (i, ip) in addresses.iter().enumerate() {
        writeln!(output, "  {}. {ip}", i + 1)?;
    }
    loop {
        write!(output, "输入序号（1–{}，直接回车取消）：", addresses.len())?;
        output.flush()?;
        let mut line = String::new();
        input.read_line(&mut line)?;
        ensure!(!line.trim().is_empty(), "已取消 Wi-Fi 地址选择");
        if let Ok(n) = line.trim().parse::<usize>()
            && let Some(ip) = n.checked_sub(1).and_then(|i| addresses.get(i))
        {
            return Ok(*ip);
        }
    }
}

#[cfg(target_os = "linux")]
async fn linux_addresses() -> Result<Vec<Ipv4Addr>> {
    let mut ip = super::tool_on_path("ip").context("请安装 iproute2 以读取 Wi-Fi 地址")?;
    let output = super::run_tool(ip.args(["-j", "-4", "address", "show", "up"])).await?;
    ensure!(output.status.success(), "无法读取网络接口");
    linux_wifi_ips(&output.stdout, std::path::Path::new("/sys/class/net"))
}

#[cfg(any(test, target_os = "linux"))]
fn is_single_normal_component(name: &str) -> bool {
    if name.contains(['/', '\\']) {
        return false;
    }
    let mut components = std::path::Path::new(name).components();
    matches!(components.next(), Some(std::path::Component::Normal(_)))
        && components.next().is_none()
}

#[cfg(any(test, target_os = "linux"))]
fn linux_wifi_ips(raw: &[u8], network: &std::path::Path) -> Result<Vec<Ipv4Addr>> {
    #[derive(serde::Deserialize)]
    struct Interface {
        ifname: String,
        operstate: Option<String>,
        addr_info: Option<Vec<Address>>,
    }
    #[derive(serde::Deserialize)]
    struct Address {
        local: Option<Ipv4Addr>,
        preferred_life_time: Option<i64>,
        deprecated: Option<bool>,
    }
    let interfaces: Vec<Interface> = serde_json::from_slice(raw)?;
    let mut ips = Vec::new();
    for interface in interfaces {
        if interface.operstate.as_deref() != Some("UP")
            || !is_single_normal_component(&interface.ifname)
        {
            continue;
        }
        let device = network.join(interface.ifname);
        if device.join("phy80211").exists() || device.join("wireless").is_dir() {
            ips.extend(
                interface
                    .addr_info
                    .into_iter()
                    .flatten()
                    .filter_map(|a| {
                        if a.deprecated != Some(true)
                            && a.preferred_life_time.is_some_and(|t| t > 0)
                        {
                            a.local
                        } else {
                            None
                        }
                    }),
            );
        }
    }
    Ok(ips)
}

#[cfg(test)]
#[path = "wifi_tests.rs"]
mod tests;
