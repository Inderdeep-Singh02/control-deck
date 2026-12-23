//! Which networks this laptop is on.
//!
//! macOS recognises a network by its router, so another Wi-Fi with the same name does not count as the
//! same network. It keeps the name of the Wi-Fi itself for programs that may know where the laptop is,
//! and that is not worth asking for.

use std::cell::RefCell;
use std::net::Ipv4Addr;

use objc2_core_foundation::{CFDictionary, CFRetained, CFString};
use objc2_system_configuration::SCDynamicStore;

use super::facts::{Facts, texts_in};
use crate::fault::{Done, Fault};
use crate::networks::Network;

thread_local! {
    static STORE: RefCell<Option<CFRetained<SCDynamicStore>>> = const { RefCell::new(None) };
}

fn facts(store: &SCDynamicStore, key: &str) -> Option<Facts> {
    let value = SCDynamicStore::value(Some(store), &CFString::from_str(key))?;
    let value = value.downcast::<CFDictionary>().ok()?;
    Some(unsafe { Facts::new(value) })
}

/// What tells this network apart from any other, or None while macOS doesn't know its router yet.
fn identity(signature: &str) -> Option<String> {
    let router = signature.split(';').find_map(|part| part.strip_prefix("IPv4.RouterHardwareAddress="))?;
    // These stand for "won't say", and would make all networks look the same.
    let known = !matches!(router, "" | "00:00:00:00:00:00" | "02:00:00:00:00:00");
    known.then(|| signature.to_string())
}

/// "Wi-Fi (192.168.1.1)". Every iPhone hands out the same addresses, so its hotspot can be named.
fn name(kind: Option<String>, router: &str) -> String {
    if router == "172.20.10.1" {
        return "iPhone hotspot".into();
    }
    format!("{} ({router})", kind.unwrap_or_else(|| "Network".into()))
}

/// Each network with an IPv4 address right now.
pub fn connected() -> Done<Vec<Network>> {
    let store = STORE.with_borrow_mut(|kept| {
        if kept.is_none() {
            let name = CFString::from_str("Control Deck");
            *kept = unsafe { SCDynamicStore::new(None, &name, None, std::ptr::null_mut()) };
        }
        kept.clone().ok_or(Fault::Other("macOS did not say which networks there are".into()))
    })?;
    let every = SCDynamicStore::key_list(Some(&store), &CFString::from_str("State:/Network/Service/[^/]+/IPv4"));
    let mut found = Vec::new();
    for key in every.map(texts_in).unwrap_or_default() {
        let Some(facts) = facts(&store, &key) else { continue };
        let Some(id) = facts.text("NetworkSignature").and_then(|signature| identity(&signature)) else { continue };
        let service = key.replacen("State:", "Setup:", 1).replacen("/IPv4", "", 1);
        let kind = self::facts(&store, &service).and_then(|facts| facts.text("UserDefinedName"));
        let name = name(kind, &facts.text("Router").unwrap_or_default());
        for address in facts.texts("Addresses").iter().filter_map(|address| address.parse::<Ipv4Addr>().ok()) {
            found.push(Network { id: id.clone(), name: name.clone(), address });
        }
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn networks_are_known_by_their_router() {
        let home = "IPv4.Router=192.168.1.1;IPv4.RouterHardwareAddress=3c:22:fb:00:11:22";
        assert_eq!(identity(home).as_deref(), Some(home));
        for unknown in ["", "IPv4.Router=192.168.1.1", "IPv4.RouterHardwareAddress=", "IPv4.RouterHardwareAddress=02:00:00:00:00:00", "VPN.RemoteAddress=x"] {
            assert_eq!(identity(unknown), None, "{unknown}");
        }
        assert_eq!(name(Some("Wi-Fi".into()), "192.168.1.1"), "Wi-Fi (192.168.1.1)");
        assert_eq!(name(Some("iPhone USB".into()), "172.20.10.1"), "iPhone hotspot");
    }

    #[test]
    fn this_laptop_can_say_where_it_is() {
        for network in connected().unwrap() {
            println!("{} at {}", network.name, network.address);
        }
    }
}
