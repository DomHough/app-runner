use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr, TcpListener, TcpStream};
use std::time::Duration;

/// True when nothing is listening on the port. Binding `0.0.0.0` alone misses
/// servers on loopback only (Vite listens on `::1`), so those are probed too.
pub fn is_free(port: u16) -> bool {
    let loopback = [Ipv4Addr::LOCALHOST.into(), Ipv6Addr::LOCALHOST.into()];
    let taken = loopback.into_iter().any(|ip| {
        TcpStream::connect_timeout(&SocketAddr::new(ip, port), Duration::from_millis(200)).is_ok()
    });
    !taken && TcpListener::bind(("0.0.0.0", port)).is_ok()
}

/// First free port at or after `start`, scanning up to 200 ports.
pub fn find_free(start: u16) -> Option<u16> {
    (start..start.saturating_add(200)).find(|p| is_free(*p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_busy_port() {
        let l = TcpListener::bind(("0.0.0.0", 0)).unwrap();
        let port = l.local_addr().unwrap().port();
        assert!(!is_free(port));
        assert_ne!(find_free(port), Some(port));
    }

    #[test]
    fn detects_ipv6_loopback_only_server() {
        let Ok(l) = TcpListener::bind(("::1", 0)) else { return };
        assert!(!is_free(l.local_addr().unwrap().port()));
    }
}
