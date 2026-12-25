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
            _ if path.starts_with("/connect") => Some(Self::Grant),
            _ if path.starts_with("/sign-in") || path.starts_with("/link/") => Some(Self::SignIn),
            _ => None,
        }
    }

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
    behind_proxy: bool,
    full_again: Mutex<HashMap<(Door, IpAddr), Instant>>,
}

impl Limits {
    // An https address means that something in front of this program does the TLS.
    pub(crate) fn new(behind_proxy: bool) -> Self {
        Self {
            behind_proxy,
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

    // Such a proxy is on this machine or on a network of its own.
    fn is_trusted(&self, address: IpAddr) -> bool {
        self.behind_proxy
            && match address.to_canonical() {
                IpAddr::V4(v4) => v4.is_loopback() || v4.is_private(),
                IpAddr::V6(v6) => v6.is_loopback() || v6.is_unique_local(),
            }
    }

    // Behind proxies the client is the last entry of X-Forwarded-For that is not one of them.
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
        let limits = Limits::new(false);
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
    fn only_a_proxy_in_front_of_an_https_address_may_name_the_client() {
        let headers = forwarded("198.51.100.7, 203.0.113.9, 10.0.0.2");
        let behind = Limits::new(true);
        for proxy in ["127.0.0.1", "::1", "10.0.0.1", "172.31.0.1", "fd00::1"] {
            assert_eq!(
                behind.client(ip(proxy), &headers),
                ip("203.0.113.9"),
                "{proxy}"
            );
        }
        assert_eq!(behind.client(ip("192.0.2.1"), &headers), ip("192.0.2.1"));
        assert_eq!(
            Limits::new(false).client(ip("127.0.0.1"), &headers),
            ip("127.0.0.1")
        );
        assert_eq!(
            behind.client(ip("2001:db8:1:2:3:4:5:6"), &HeaderMap::new()),
            ip("2001:db8:1:2::")
        );
    }
}
