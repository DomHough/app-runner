use std::net::TcpListener;

/// True when nothing is listening on the port (checked on all interfaces).
pub fn is_free(port: u16) -> bool {
    TcpListener::bind(("0.0.0.0", port)).is_ok()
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
}
