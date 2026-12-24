use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, Request, State};
use axum::http::header::RETRY_AFTER;
use axum::http::{HeaderMap, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::app::App;

const MOST_ADDRESSES: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Proxy {
    network: IpAddr,
    prefix: u32,
}

impl Proxy {
    pub(crate) fn parse(text: &str) -> Option<Self> {
        let (address, prefix) = text
            .split_once('/')
            .map_or((text, None), |(a, p)| (a, Some(p)));
        let network = address.parse::<IpAddr>().ok()?.to_canonical();
        let longest = if network.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.map_or(Some(longest), |prefix| prefix.parse().ok())?;
        (prefix <= longest).then_some(Self { network, prefix })
    }

    fn contains(&self, address: IpAddr) -> bool {
        match (self.network, address.to_canonical()) {
            (IpAddr::V4(network), IpAddr::V4(address)) => {
                let mask = u32::MAX.checked_shl(32 - self.prefix).unwrap_or(0);
                u32::from(network) & mask == u32::from(address) & mask
            }
            (IpAddr::V6(network), IpAddr::V6(address)) => {
                let mask = u128::MAX.checked_shl(128 - self.prefix).unwrap_or(0);
                u128::from(network) & mask == u128::from(address) & mask
            }
            (IpAddr::V4(_), IpAddr::V6(_)) | (IpAddr::V6(_), IpAddr::V4(_)) => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Door {
    SignIn,
    Token,
    Registration,
    Grant,
}

impl Door {
    // Only the ways in are limited. What carries a token is never slowed down.
    fn of(path: &str) -> Option<Self> {
        match path {
            "/oauth/token" | "/oauth/revoke" => Some(Self::Token),
            "/oauth/register" => Some(Self::Registration),
            "/oauth/authorize" => Some(Self::Grant),
            _ if path.starts_with("/connect/") => Some(Self::Grant),
            _ if path.starts_with("/sign-in") || path.starts_with("/link/") => Some(Self::SignIn),
            _ => None,
        }
    }

    // How many at once, and how long until there is room for one more.
    fn allowance(self) -> (u32, Duration) {
        match self {
            Self::SignIn | Self::Grant => (30, Duration::from_secs(2)),
            Self::Token => (60, Duration::from_secs(1)),
            Self::Registration => (10, Duration::from_secs(6)),
        }
    }
}

#[derive(Debug)]
pub(crate) struct Limits {
    proxies: Vec<Proxy>,
    full_again: Mutex<HashMap<(Door, IpAddr), Instant>>,
}

impl Limits {
    pub(crate) fn new(proxies: Vec<Proxy>) -> Self {
        Self {
            proxies,
            full_again: Mutex::default(),
        }
    }

    fn admit(&self, door: Door, from: IpAddr, now: Instant) -> Result<(), Duration> {
        let (burst, every) = door.allowance();
        let mut held = self
            .full_again
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if held.len() >= MOST_ADDRESSES {
            held.retain(|_, at| *at > now);
            if held.len() >= MOST_ADDRESSES {
                held.clear();
            }
        }
        let at = held.entry((door, from)).or_insert(now);
        let owed = at.saturating_duration_since(now);
        let allowed = every * (burst - 1);
        if owed > allowed {
            return Err(owed.saturating_sub(allowed));
        }
        *at = now + owed + every;
        Ok(())
    }

    fn is_trusted(&self, address: IpAddr) -> bool {
        self.proxies.iter().any(|proxy| proxy.contains(address))
    }

    // Behind trusted proxies the client is the last entry of X-Forwarded-For that is not one of them.
    fn client(&self, peer: IpAddr, headers: &HeaderMap) -> IpAddr {
        let mut address = peer;
        if self.is_trusted(peer) {
            let entries: Vec<&str> = headers
                .get_all("x-forwarded-for")
                .iter()
                .filter_map(|value| value.to_str().ok())
                .flat_map(|value| value.split(','))
                .collect();
            for entry in entries.into_iter().rev() {
                let Ok(next) = entry.trim().parse::<IpAddr>() else {
                    break;
                };
                address = next;
                if !self.is_trusted(next) {
                    break;
                }
            }
        }
        // One customer of IPv6 holds a whole /64.
        match address.to_canonical() {
            IpAddr::V4(v4) => IpAddr::V4(v4),
            IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from(u128::from(v6) & (u128::MAX << 64))),
        }
    }
}

pub(crate) async fn enforce(State(app): State<App>, request: Request, next: Next) -> Response {
    let Some(door) = Door::of(request.uri().path()) else {
        return next.run(request).await;
    };
    let peer = request
        .extensions()
        .get::<ConnectInfo<SocketAddr>>()
        .map_or(IpAddr::V4(Ipv4Addr::UNSPECIFIED), |info| info.0.ip());
    let limits = &app.access().limits;
    let from = limits.client(peer, request.headers());
    match limits.admit(door, from, Instant::now()) {
        Ok(()) => next.run(request).await,
        Err(wait) => (
            StatusCode::TOO_MANY_REQUESTS,
            [(RETRY_AFTER, (wait.as_secs() + 1).to_string())],
            "too many attempts from your address, wait a moment and try again",
        )
            .into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ip(text: &str) -> IpAddr {
        text.parse().unwrap()
    }

    fn forwarded(value: &str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", value.parse().unwrap());
        headers
    }

    #[test]
    fn a_burst_is_let_in_and_then_one_at_a_time() {
        let limits = Limits::new(Vec::new());
        let now = Instant::now();
        let from = ip("203.0.113.1");
        for _ in 0..10 {
            assert!(limits.admit(Door::Registration, from, now).is_ok());
        }
        let wait = limits.admit(Door::Registration, from, now).unwrap_err();
        assert!(limits.admit(Door::Registration, from, now + wait).is_ok());
        assert!(limits.admit(Door::Registration, from, now + wait).is_err());
        assert!(
            limits
                .admit(Door::Registration, ip("203.0.113.2"), now)
                .is_ok()
        );
    }

    #[test]
    fn only_a_trusted_proxy_may_name_the_client() {
        let limits = Limits::new(vec![Proxy::parse("10.0.0.0/8").unwrap()]);
        let headers = forwarded("198.51.100.7, 203.0.113.9, 10.0.0.2");
        assert_eq!(limits.client(ip("10.0.0.1"), &headers), ip("203.0.113.9"));
        assert_eq!(limits.client(ip("192.0.2.1"), &headers), ip("192.0.2.1"));
        assert_eq!(
            limits.client(ip("2001:db8:1:2:3:4:5:6"), &HeaderMap::new()),
            ip("2001:db8:1:2::")
        );
    }

    #[test]
    fn proxies_are_addresses_or_ranges() {
        assert!(Proxy::parse("172.16.0.0/12").is_some_and(
            |proxy| proxy.contains(ip("172.31.0.1")) && !proxy.contains(ip("172.32.0.1"))
        ));
        assert!(Proxy::parse("::1").is_some());
        for wrong in ["nope", "10.0.0.0/33", "10.0.0.0/x"] {
            assert_eq!(Proxy::parse(wrong), None, "{wrong}");
        }
    }
}
