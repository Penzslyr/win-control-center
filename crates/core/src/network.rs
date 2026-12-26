//! Network adapters in use, and the one TCP setting that Windows keeps per adapter.

use crate::catalog::{Tweak, TweakOp};
use crate::model::*;
use crate::targets::registry;
use crate::{Error, Result};
use serde::Serialize;
use std::net::Ipv4Addr;
use ts_rs::TS;
use uuid::Uuid;
use windows::Win32::Foundation::{ERROR_BUFFER_OVERFLOW, ERROR_NO_DATA, WIN32_ERROR};
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};

const INTERFACES: &str = "SYSTEM\\CurrentControlSet\\Services\\Tcpip\\Parameters\\Interfaces";

#[derive(Debug, Clone, Serialize, TS)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct Adapter {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    /// Address of the router, a useful first target for a ping test.
    pub gateway: String,
    /// Every packet is acknowledged at once instead of every second one.
    pub acknowledges_at_once: bool,
}

fn target(id: Uuid) -> Target {
    Target::Registry {
        hive: Hive::HKLM,
        key: format!("{INTERFACES}\\{{{id}}}"),
        name: "TcpAckFrequency".into(),
        view: View::Bit64,
    }
}

/// Wired and Wi-Fi adapters that are connected to a router right now.
pub fn adapters() -> Result<Vec<Adapter>> {
    let mut size = 16 * 1024u32;
    let mut buffer: Vec<u64>;
    let first = loop {
        // u64 elements keep the buffer aligned for the structs.
        buffer = vec![0u64; (size as usize).div_ceil(8)];
        let first = buffer.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        let flags = GAA_FLAG_INCLUDE_GATEWAYS
            | GAA_FLAG_SKIP_ANYCAST
            | GAA_FLAG_SKIP_MULTICAST
            | GAA_FLAG_SKIP_DNS_SERVER;
        let result =
            unsafe { GetAdaptersAddresses(AF_INET.0.into(), flags, None, Some(first), &mut size) };
        match WIN32_ERROR(result) {
            ERROR_BUFFER_OVERFLOW => continue,
            ERROR_NO_DATA => return Ok(Vec::new()),
            other => other.ok()?,
        }
        break first;
    };
    let mut list = Vec::new();
    let mut next = first as *const IP_ADAPTER_ADDRESSES_LH;
    while let Some(adapter) = unsafe { next.as_ref() } {
        next = adapter.Next;
        let is_physical_kind =
            [IF_TYPE_ETHERNET_CSMACD, IF_TYPE_IEEE80211].contains(&adapter.IfType);
        if !is_physical_kind || adapter.OperStatus != IfOperStatusUp {
            continue;
        }
        let gateway = unsafe {
            adapter.FirstGatewayAddress.as_ref().and_then(|g| {
                let address = (g.Address.lpSockaddr as *const SOCKADDR_IN).as_ref()?;
                Some(Ipv4Addr::from(u32::from_be(address.sin_addr.S_un.S_addr)))
            })
        };
        let id = unsafe { adapter.AdapterName.to_string() }
            .ok()
            .and_then(|name| name.trim_matches(['{', '}']).parse::<Uuid>().ok());
        let (Some(gateway), Some(id)) = (gateway, id) else {
            continue;
        };
        let text = |raw: windows::core::PWSTR| unsafe { raw.to_string() }.unwrap_or_default();
        list.push(Adapter {
            id,
            name: text(adapter.FriendlyName),
            description: text(adapter.Description),
            gateway: gateway.to_string(),
            acknowledges_at_once: read(id)? == State::dword(1),
        });
    }
    Ok(list)
}

fn read(id: Uuid) -> Result<State> {
    match target(id) {
        Target::Registry {
            hive,
            view,
            key,
            name,
        } => registry::read(hive, view, &key, &name),
        _ => unreachable!("built above"),
    }
}

/// Turns immediate TCP acknowledgments on or off for an adapter found on this PC.
pub fn acknowledge_at_once(id: Uuid, on: bool, baseline: &Baseline) -> Result<Tweak> {
    let adapter = adapters()?
        .into_iter()
        .find(|a| a.id == id)
        .ok_or_else(|| Error::Invalid("this network adapter is not connected".into()))?;
    Ok(plan(&adapter, on, baseline))
}

fn plan(adapter: &Adapter, on: bool, baseline: &Baseline) -> Tweak {
    let target = target(adapter.id);
    let state = if on {
        State::dword(1)
    } else {
        // The original, unless that is the very value to turn off.
        let original = baseline.entries.get(&target.id()).map(|e| e.value.clone());
        original
            .filter(|state| *state != State::dword(1))
            .unwrap_or_else(State::absent)
    };
    let mut tweak = Tweak::found(
        "network",
        format!("network.acknowledge.{}", adapter.id),
        format!("Immediate TCP acknowledgments ({})", adapter.name),
        vec![TweakOp::new(target, state)],
    );
    tweak.scope = Scope::Machine;
    tweak.risk = Risk::Expert;
    tweak.requires = Requires::Reboot;
    tweak
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_the_adapters_of_this_machine() {
        for adapter in adapters().unwrap() {
            assert!(!adapter.name.is_empty());
            assert!(adapter.gateway.parse::<Ipv4Addr>().is_ok());
        }
    }

    #[test]
    fn turning_off_returns_to_the_original() {
        let adapter = Adapter {
            id: Uuid::from_u128(7),
            name: "Ethernet".into(),
            description: String::new(),
            gateway: String::new(),
            acknowledges_at_once: true,
        };
        let mut baseline = Baseline::default();
        let off = |b: &Baseline| plan(&adapter, false, b).operations[0].apply.clone();
        assert_eq!(off(&baseline), State::absent());
        for (original, expected) in [
            (State::dword(4), State::dword(4)),
            (State::dword(1), State::absent()),
        ] {
            let entry = BaselineEntry {
                first_seen_at: String::new(),
                journal_id: Uuid::nil(),
                target: target(adapter.id),
                value: original,
                created_key: None,
            };
            baseline.entries.insert(target(adapter.id).id(), entry);
            assert_eq!(off(&baseline), expected);
        }
        assert!(acknowledge_at_once(adapter.id, true, &baseline).is_err());
    }
}
