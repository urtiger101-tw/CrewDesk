//! In-memory admission limits. Callers block on I/O rather than polling these.

use super::proto::RejectCode;
use anyhow::{Result, bail};
use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::str::FromStr;
use std::time::{Duration, Instant};

pub const MAX_UNAUTHENTICATED: usize = 16;
const FAILURE_WINDOW: Duration = Duration::from_secs(60);
const BLOCK_DURATION: Duration = Duration::from_secs(300);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cidr {
    network: IpAddr,
    prefix: u8,
}

impl FromStr for Cidr {
    type Err = anyhow::Error;

    fn from_str(value: &str) -> Result<Self> {
        let (address, prefix) = match value.split_once('/') {
            Some((address, prefix)) => (address.parse::<IpAddr>()?, Some(prefix.parse::<u8>()?)),
            None => (value.parse::<IpAddr>()?, None),
        };
        let bits = if address.is_ipv4() { 32 } else { 128 };
        let prefix = prefix.unwrap_or(bits);
        if prefix > bits {
            bail!("CIDR prefix exceeds address width");
        }
        Ok(Self {
            network: address,
            prefix,
        })
    }
}

impl Cidr {
    pub fn contains(&self, address: IpAddr) -> bool {
        // Treat IPv4-mapped IPv6 peers as the equivalent IPv4 source.
        let address = match address {
            IpAddr::V6(ip) => ip.to_ipv4_mapped().map(IpAddr::V4).unwrap_or(address),
            _ => address,
        };
        match (self.network, address) {
            (IpAddr::V4(network), IpAddr::V4(address)) => {
                let mask = u32::MAX.checked_shl(32 - self.prefix as u32).unwrap_or(0);
                u32::from(network) & mask == u32::from(address) & mask
            }
            (IpAddr::V6(network), IpAddr::V6(address)) => {
                let mask = u128::MAX.checked_shl(128 - self.prefix as u32).unwrap_or(0);
                u128::from(network) & mask == u128::from(address) & mask
            }
            _ => false,
        }
    }
}

pub fn default_cidrs() -> Vec<String> {
    [
        "127.0.0.0/8",
        "10.0.0.0/8",
        "172.16.0.0/12",
        "192.168.0.0/16",
        "169.254.0.0/16",
        "::1/128",
        "fc00::/7",
        "fe80::/10",
    ]
    .into_iter()
    .map(String::from)
    .collect()
}

#[derive(Default)]
struct Failures {
    times: VecDeque<Instant>,
    unknown_times: VecDeque<Instant>,
    blocked_until: Option<Instant>,
}

pub struct Limits {
    max_conns: usize,
    unauthenticated: usize,
    authenticated: usize,
    failures: HashMap<IpAddr, Failures>,
}

impl Limits {
    pub fn new(max_conns: usize) -> Self {
        Self {
            max_conns,
            unauthenticated: 0,
            authenticated: 0,
            failures: HashMap::new(),
        }
    }

    pub fn set_max_conns(&mut self, max_conns: usize) {
        self.max_conns = max_conns;
    }

    pub fn counts(&self) -> (usize, usize) {
        (self.unauthenticated, self.authenticated)
    }

    pub fn begin(&mut self, ip: IpAddr, now: Instant) -> Result<(), RejectCode> {
        if self.is_blocked(ip, now) {
            return Err(RejectCode::RateLimited);
        }
        if self.unauthenticated >= MAX_UNAUTHENTICATED {
            return Err(RejectCode::Busy);
        }
        self.unauthenticated += 1;
        Ok(())
    }

    pub fn authenticate(&mut self) -> Result<(), RejectCode> {
        if self.authenticated >= self.max_conns {
            return Err(RejectCode::Busy);
        }
        self.unauthenticated = self.unauthenticated.saturating_sub(1);
        self.authenticated += 1;
        Ok(())
    }

    pub fn end_unauthenticated(&mut self) {
        self.unauthenticated = self.unauthenticated.saturating_sub(1);
    }

    pub fn end_authenticated(&mut self) {
        self.authenticated = self.authenticated.saturating_sub(1);
    }

    pub fn failure(&mut self, ip: IpAddr, now: Instant) {
        self.record_failure(ip, now, false);
    }

    pub fn unknown_device_failure(&mut self, ip: IpAddr, now: Instant) {
        self.record_failure(ip, now, true);
    }

    fn record_failure(&mut self, ip: IpAddr, now: Instant, unknown: bool) {
        self.failures.retain(|_, record| {
            record.blocked_until.is_some_and(|until| until > now)
                || record
                    .times
                    .back()
                    .is_some_and(|last| now.saturating_duration_since(*last) < FAILURE_WINDOW)
                || record
                    .unknown_times
                    .back()
                    .is_some_and(|last| now.saturating_duration_since(*last) < FAILURE_WINDOW)
        });
        let record = self.failures.entry(ip).or_default();
        let times = if unknown {
            &mut record.unknown_times
        } else {
            &mut record.times
        };
        times.retain(|at| now.saturating_duration_since(*at) < FAILURE_WINDOW);
        times.push_back(now);
        if times.len() >= if unknown { 30 } else { 5 } {
            record.blocked_until = record.blocked_until.max(Some(
                now + if unknown {
                    FAILURE_WINDOW
                } else {
                    BLOCK_DURATION
                },
            ));
            times.clear();
        }
    }

    pub fn is_blocked(&self, ip: IpAddr, now: Instant) -> bool {
        self.failures
            .get(&ip)
            .and_then(|record| record.blocked_until)
            .is_some_and(|until| until > now)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reverify_unknown_ids_have_a_separate_thirty_per_minute_limit() {
        let mut limits = Limits::new(32);
        let start = Instant::now();
        let ip = "127.0.0.1".parse().unwrap();
        for _ in 0..29 {
            limits.unknown_device_failure(ip, start);
        }
        for _ in 0..4 {
            limits.failure(ip, start);
        }
        assert!(!limits.is_blocked(ip, start));
        limits.unknown_device_failure(ip, start);
        assert!(limits.is_blocked(ip, start + Duration::from_secs(59)));
        assert!(!limits.is_blocked(ip, start + Duration::from_secs(60)));
        limits.unknown_device_failure(ip, start + Duration::from_secs(60));
        assert!(!limits.is_blocked(ip, start + Duration::from_secs(60)));
        let other = "127.0.0.2".parse().unwrap();
        for _ in 0..29 {
            limits.unknown_device_failure(other, start);
        }
        limits.unknown_device_failure(other, start + Duration::from_secs(60));
        assert!(!limits.is_blocked(other, start + Duration::from_secs(60)));
    }

    #[test]
    fn reverify_unknown_threshold_cannot_shorten_an_existing_credential_block() {
        let mut limits = Limits::new(32);
        let start = Instant::now();
        let ip = "127.0.0.1".parse().unwrap();
        for _ in 0..29 {
            limits.unknown_device_failure(ip, start);
        }
        for _ in 0..5 {
            limits.failure(ip, start + Duration::from_secs(1));
        }
        assert!(limits.is_blocked(ip, start + Duration::from_secs(300)));
        // This can be a request already accepted before the credential block.
        limits.unknown_device_failure(ip, start + Duration::from_secs(2));
        assert!(
            limits.is_blocked(ip, start + Duration::from_secs(300)),
            "unknown-id threshold shortened the credential block"
        );
        assert!(!limits.is_blocked(ip, start + Duration::from_secs(301)));
    }

    #[test]
    fn default_sources_cover_private_ipv4_ipv6_and_reject_public_addresses() {
        let cidrs: Vec<Cidr> = default_cidrs().iter().map(|v| v.parse().unwrap()).collect();
        for ip in [
            "127.2.3.4",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.1.1",
            "::1",
            "fc00::1",
            "fdff::1",
            "fe80::1",
            "febf::1",
            "::ffff:192.168.1.1",
        ] {
            assert!(
                cidrs.iter().any(|cidr| cidr.contains(ip.parse().unwrap())),
                "{ip}"
            );
        }
        for ip in [
            "8.8.8.8",
            "172.15.255.255",
            "172.32.0.1",
            "126.255.255.255",
            "::",
            "2001:4860:4860::8888",
            "fec0::1",
        ] {
            assert!(
                !cidrs.iter().any(|cidr| cidr.contains(ip.parse().unwrap())),
                "{ip}"
            );
        }
        assert!(
            !"10.0.0.0/8"
                .parse::<Cidr>()
                .unwrap()
                .contains("127.0.0.1".parse().unwrap())
        );
    }

    #[test]
    fn cidr_zero_full_and_invalid_prefixes() {
        assert!(
            "0.0.0.0/0"
                .parse::<Cidr>()
                .unwrap()
                .contains("8.8.8.8".parse().unwrap())
        );
        assert!(
            "::/0"
                .parse::<Cidr>()
                .unwrap()
                .contains("2001:db8::1".parse().unwrap())
        );
        assert!(
            "::1"
                .parse::<Cidr>()
                .unwrap()
                .contains("::1".parse().unwrap())
        );
        assert!(
            !"::1/128"
                .parse::<Cidr>()
                .unwrap()
                .contains("::2".parse().unwrap())
        );
        for value in [
            "10.0.0.0/33",
            "::/129",
            "10.0.0.0/-1",
            "not-an-ip",
            "::/8/9",
        ] {
            assert!(value.parse::<Cidr>().is_err());
        }
    }

    #[test]
    fn seventeenth_unauthenticated_connection_is_busy() {
        let mut limits = Limits::new(32);
        let now = Instant::now();
        let ip = "127.0.0.1".parse().unwrap();
        for _ in 0..16 {
            assert_eq!(limits.begin(ip, now), Ok(()));
        }
        assert_eq!(limits.begin(ip, now), Err(RejectCode::Busy));
        limits.end_unauthenticated();
        assert_eq!(limits.begin(ip, now), Ok(()));
    }

    #[test]
    fn authenticated_limit_preserves_unauth_count_on_busy_and_can_reload() {
        let mut limits = Limits::new(1);
        let now = Instant::now();
        let ip = "127.0.0.1".parse().unwrap();
        limits.begin(ip, now).unwrap();
        limits.authenticate().unwrap();
        limits.begin(ip, now).unwrap();
        assert_eq!(limits.authenticate(), Err(RejectCode::Busy));
        assert_eq!(limits.counts(), (1, 1));
        limits.set_max_conns(2);
        limits.authenticate().unwrap();
        assert_eq!(limits.counts(), (0, 2));
        limits.end_authenticated();
        assert_eq!(limits.counts(), (0, 1));
    }

    #[test]
    fn five_failures_block_for_five_minutes_but_old_failures_expire() {
        let mut limits = Limits::new(32);
        let start = Instant::now();
        let ip = "127.0.0.1".parse().unwrap();
        let other = "127.0.0.2".parse().unwrap();
        for _ in 0..4 {
            limits.failure(ip, start);
        }
        assert!(!limits.is_blocked(ip, start));
        limits.failure(ip, start + Duration::from_secs(59));
        assert!(limits.is_blocked(ip, start + Duration::from_secs(358)));
        assert_eq!(
            limits.begin(ip, start + Duration::from_secs(60)),
            Err(RejectCode::RateLimited)
        );
        assert!(!limits.is_blocked(other, start));
        assert!(!limits.is_blocked(ip, start + Duration::from_secs(359)));
        limits.failure(other, start);
        for _ in 0..4 {
            limits.failure(other, start + Duration::from_secs(60));
        }
        assert!(!limits.is_blocked(other, start + Duration::from_secs(60)));
    }
}
