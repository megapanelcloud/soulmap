//! Who holds how many connections.

use super::*;

/// Who a connection is counted for: nobody for this machine and local networks, where a
/// reverse proxy has all its connections from one address. An IPv6 client has a whole /64.
pub(super) fn client_of(ip: IpAddr) -> Option<IpAddr> {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let local = ip.is_loopback() || ip.is_private() || ip.is_link_local();
            (!local).then_some(IpAddr::V4(ip))
        }
        IpAddr::V6(ip) => {
            let local = ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local();
            let network = Ipv6Addr::from_bits(ip.to_bits() & (u128::MAX << 64));
            (!local).then_some(IpAddr::V6(network))
        }
    }
}

/// The open connections: all of them, and by client.
#[derive(Default)]
pub(super) struct Open {
    pub(super) all: AtomicUsize,
    pub(super) clients: Mutex<HashMap<IpAddr, usize>>,
}

/// Counts a connection for as long as it lives.
pub(super) struct Counted {
    pub(super) open: Arc<Open>,
    pub(super) client: Option<IpAddr>,
}

impl Counted {
    /// Counts one more; the flag says whether it is within the limits.
    pub(super) fn new(open: &Arc<Open>, ip: Option<IpAddr>, limits: Limits) -> (Counted, bool) {
        let client = ip.and_then(client_of);
        let mut fits = open.all.fetch_add(1, Ordering::AcqRel) < limits.all;
        if let Some(client) = client {
            let mut clients = open.clients.lock().unwrap_or_else(PoisonError::into_inner);
            let held = clients.entry(client).or_insert(0);
            *held += 1;
            fits &= limits.per_address == 0 || *held <= limits.per_address;
        }
        let open = Arc::clone(open);
        (Counted { open, client }, fits)
    }
}

impl Drop for Counted {
    fn drop(&mut self) {
        self.open.all.fetch_sub(1, Ordering::AcqRel);
        if let Some(client) = self.client {
            let mut clients = self
                .open
                .clients
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if let Some(held) = clients.get_mut(&client) {
                *held -= 1;
                if *held == 0 {
                    clients.remove(&client);
                }
            }
        }
    }
}
