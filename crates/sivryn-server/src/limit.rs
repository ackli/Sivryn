//! Slows down guessing: failed sign-ins, registrations and invite passwords
//! are counted per client address.

use std::collections::{HashMap, VecDeque};
use std::convert::Infallible;
use std::net::{IpAddr, Ipv6Addr, SocketAddr};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::HeaderMap;
use axum::http::request::Parts;

use crate::error::{ApiError, ApiResult};

/// Failures allowed per address within [`WINDOW`].
pub const MAX_FAILURES: usize = 20;
const WINDOW: Duration = Duration::from_secs(10 * 60);
/// Addresses remembered before expired ones are swept out.
const SWEEP_ABOVE: usize = 10_000;

type Failures = HashMap<IpAddr, VecDeque<Instant>>;

#[derive(Clone, Default)]
pub struct Limiter(Arc<Mutex<Failures>>);

/// An attempt counts as failed unless [`Attempt::succeeded`] is called, so
/// many guesses sent at once can't slip past the limit.
#[must_use]
pub struct Attempt {
    limiter: Limiter,
    ip: IpAddr,
}

impl Limiter {
    fn lock(&self) -> MutexGuard<'_, Failures> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn begin(&self, ip: IpAddr) -> ApiResult<Attempt> {
        self.begin_at(ip, Instant::now())
    }

    fn begin_at(&self, ip: IpAddr, now: Instant) -> ApiResult<Attempt> {
        let ip = network(ip);
        let expired = |at: &Instant| now.saturating_duration_since(*at) >= WINDOW;
        let mut all = self.lock();
        if all.len() > SWEEP_ABOVE {
            all.retain(|_, times| times.back().is_some_and(|at| !expired(at)));
        }
        let times = all.entry(ip).or_default();
        while times.front().is_some_and(expired) {
            times.pop_front();
        }
        if times.len() >= MAX_FAILURES {
            return Err(ApiError::RateLimited);
        }
        times.push_back(now);
        Ok(Attempt { limiter: self.clone(), ip })
    }
}

impl Attempt {
    pub fn succeeded(self) {
        let mut all = self.limiter.lock();
        if let Some(times) = all.get_mut(&self.ip) {
            times.pop_back();
            if times.is_empty() {
                all.remove(&self.ip);
            }
        }
    }
}

/// One IPv6 customer usually has a whole /64, so that counts as one address.
fn network(ip: IpAddr) -> IpAddr {
    match ip.to_canonical() {
        IpAddr::V6(v6) => IpAddr::V6(Ipv6Addr::from_bits(v6.to_bits() & !u128::from(u64::MAX))),
        v4 => v4,
    }
}

/// The address a request came from.
pub struct ClientIp(pub IpAddr);

impl<S: Send + Sync> FromRequestParts<S> for ClientIp {
    type Rejection = Infallible;

    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Self::Rejection> {
        let peer = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
        Ok(Self(client_ip(peer, &parts.headers)))
    }
}

/// Behind a reverse proxy (which connects from a private address) the client is
/// the last entry of `X-Forwarded-For`, the one that proxy added itself. Anyone
/// connecting directly from the internet can't pretend to be someone else.
fn client_ip(peer: Option<IpAddr>, headers: &HeaderMap) -> IpAddr {
    let peer = peer.unwrap_or(IpAddr::V6(Ipv6Addr::UNSPECIFIED)).to_canonical();
    let proxy = match peer {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_private() || ip.is_link_local(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
    };
    if !proxy {
        return peer;
    }
    headers
        .get_all("x-forwarded-for")
        .iter()
        .next_back()
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit(',').next())
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(peer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failures_are_limited_per_address_and_expire() {
        let limiter = Limiter::default();
        let (a, b) = ("203.0.113.1".parse().unwrap(), "203.0.113.2".parse().unwrap());
        let start = Instant::now();
        for _ in 0..MAX_FAILURES {
            // Successes don't use anything up.
            limiter.begin_at(a, start).unwrap().succeeded();
            let _failed = limiter.begin_at(a, start).unwrap();
        }
        assert!(limiter.begin_at(a, start).is_err());
        assert!(limiter.begin_at(b, start).is_ok());
        assert!(limiter.begin_at(a, start + WINDOW).is_ok());
    }

    #[test]
    fn an_ipv6_network_counts_as_one_address() {
        let ip = |s: &str| network(s.parse().unwrap());
        assert_eq!(ip("2001:db8:1:2::1"), ip("2001:db8:1:2:ffff::9"));
        assert_ne!(ip("2001:db8:1:2::1"), ip("2001:db8:1:3::1"));
        assert_eq!(ip("::ffff:203.0.113.1"), ip("203.0.113.1"));
    }

    #[test]
    fn forwarded_addresses_are_only_believed_from_a_proxy() {
        let mut headers = HeaderMap::new();
        headers.insert("x-forwarded-for", "1.1.1.1, 203.0.113.7".parse().unwrap());
        let ip = |s: &str| Some(s.parse().unwrap());
        assert_eq!(client_ip(ip("172.18.0.5"), &headers).to_string(), "203.0.113.7");
        assert_eq!(client_ip(ip("198.51.100.4"), &headers).to_string(), "198.51.100.4");
        assert_eq!(client_ip(ip("127.0.0.1"), &HeaderMap::new()).to_string(), "127.0.0.1");
    }
}
