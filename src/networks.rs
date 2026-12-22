//! Which networks this laptop is on, and which of them the deck may be used on.
//!
//! Windows recognises a network by its name together with its router, so another Wi-Fi with the same
//! name does not count as the same network. `connected` uses COM: call it from the one Windows thread.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};

use windows::Win32::NetworkManagement::IpHelper::{
    GAA_FLAG_SKIP_ANYCAST, GAA_FLAG_SKIP_DNS_SERVER, GAA_FLAG_SKIP_MULTICAST, GetAdaptersAddresses,
    IP_ADAPTER_ADDRESSES_LH,
};
use windows::Win32::Networking::NetworkListManager::{INetworkListManager, NetworkListManager};
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
use windows::core::GUID;

use crate::pc::Done;

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub id: String,
    pub name: String,
    pub address: Ipv4Addr,
}

thread_local! {
    static MANAGER: RefCell<Option<INetworkListManager>> = const { RefCell::new(None) };
}

fn written(id: GUID) -> String {
    format!("{{{id:?}}}")
}

/// {adapter ID: its IPv4 addresses}
fn addresses() -> HashMap<String, Vec<Ipv4Addr>> {
    let mut found = HashMap::new();
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 << 10;
    for _ in 0..4 {
        let mut room = vec![0u64; (size as usize).div_ceil(8)];
        let list = room.as_mut_ptr() as *mut IP_ADAPTER_ADDRESSES_LH;
        match unsafe { GetAdaptersAddresses(AF_INET.0 as u32, flags, None, Some(list), &mut size) } {
            0 => unsafe {
                let mut adapter = list;
                while !adapter.is_null() {
                    let mut addresses = Vec::new();
                    let mut entry = (*adapter).FirstUnicastAddress;
                    while !entry.is_null() {
                        let address = &*((*entry).Address.lpSockaddr as *const SOCKADDR_IN);
                        addresses.push(Ipv4Addr::from(address.sin_addr.S_un.S_addr.to_ne_bytes()));
                        entry = (*entry).Next;
                    }
                    found.insert((*adapter).AdapterName.to_string().unwrap_or_default().to_uppercase(), addresses);
                    adapter = (*adapter).Next;
                }
                return found;
            },
            111 => continue, // needs more room, and `size` now says how much
            _ => return found,
        }
    }
    found
}

/// Each network with an IPv4 address right now.
pub fn connected() -> Done<Vec<Network>> {
    let read = || -> windows::core::Result<Vec<Network>> {
        let kept = MANAGER.with_borrow(|manager| manager.clone());
        let manager = match kept {
            Some(manager) => manager,
            None => {
                let manager: INetworkListManager = unsafe { CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)? };
                MANAGER.set(Some(manager.clone()));
                manager
            }
        };
        let (addresses, mut found) = (addresses(), Vec::new());
        unsafe {
            let connections = manager.GetNetworkConnections()?;
            loop {
                let (mut connection, mut got) = ([None], 0);
                connections.Next(&mut connection, Some(&mut got))?;
                let [Some(connection)] = connection else { return Ok(found) };
                let identity = connection.GetNetwork().and_then(|network| {
                    let name = String::from_utf16_lossy(&network.GetName()?);
                    Ok((written(network.GetNetworkId()?), name, written(connection.GetAdapterId()?)))
                });
                // An error means it disconnected while we were looking.
                if let Ok((id, name, adapter)) = identity {
                    for &address in addresses.get(&adapter.to_uppercase()).into_iter().flatten() {
                        found.push(Network { id: id.clone(), name: name.clone(), address });
                    }
                }
            }
        }
    };
    Ok(read().inspect_err(|_| MANAGER.set(None))?) // start afresh next time
}

/// The networks the person has said yes to, kept in a file.
pub struct Approved {
    path: PathBuf,
    /// {network ID: name}
    pub names: BTreeMap<String, String>,
}

impl Approved {
    pub fn open(path: &Path) -> Self {
        let text = std::fs::read_to_string(path).unwrap_or_default();
        // A file we can't read approves nothing.
        Self { path: path.into(), names: serde_json::from_str(&text).unwrap_or_default() }
    }

    pub fn has(&self, network: &Network) -> bool {
        self.names.contains_key(&network.id)
    }

    fn save(&self) -> std::io::Result<()> {
        let temporary = self.path.with_extension("tmp");
        std::fs::write(&temporary, serde_json::to_string_pretty(&self.names)?)?;
        std::fs::rename(&temporary, &self.path)
    }

    pub fn add(&mut self, network: &Network) -> std::io::Result<()> {
        self.names.insert(network.id.clone(), network.name.clone());
        self.save()
    }

    pub fn remove(&mut self, id: &str) -> std::io::Result<()> {
        self.names.remove(id);
        self.save()
    }
}
