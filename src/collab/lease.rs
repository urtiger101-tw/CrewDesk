//! Lease tokens and timing. Tokens are random, opaque and never logged.
use super::schema::{AgentRecord, Lease};
use sha2::{Digest, Sha256};
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

/// An offer the agent has not accepted expires after this long.
pub const OFFER_MS: u64 = 120_000;
/// A running lease must be renewed (progress or heartbeat) within this window.
pub const RUN_MS: u64 = 300_000;
/// An agent without heartbeat for this long is offline for routing.
pub const HEARTBEAT_TTL_MS: u64 = 90_000;

static SERIAL: AtomicU64 = AtomicU64::new(0);

/// 128-bit opaque hex id from two randomly keyed std hashers, a counter and the clock.
pub fn fresh_token() -> String {
    let part = || {
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u64(SERIAL.fetch_add(1, Ordering::Relaxed));
        hasher.write_u128(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        );
        hasher.write_u32(std::process::id());
        hasher.finish()
    };
    let digest = Sha256::digest([part().to_le_bytes(), part().to_le_bytes()].concat());
    digest[..16].iter().map(|b| format!("{b:02x}")).collect()
}

pub fn grant(agent: &AgentRecord, now_ms: u64, window_ms: u64) -> Lease {
    Lease {
        token: fresh_token(),
        agent_id: agent.agent_id.clone(),
        instance_id: agent.instance_id.clone(),
        expires_ms: now_ms.saturating_add(window_ms),
    }
}

/// A lease is usable only by the holder's current instance, before expiry.
pub fn valid_for(lease: &Lease, agent: &AgentRecord, now_ms: u64) -> bool {
    lease.agent_id == agent.agent_id
        && lease.instance_id == agent.instance_id
        && now_ms <= lease.expires_ms
}

pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis()
        .min(u128::from(u64::MAX)) as u64
}

#[cfg(test)]
mod tests {
    #[test]
    fn tokens_are_unique_hex() {
        let a = super::fresh_token();
        let b = super::fresh_token();
        assert_ne!(a, b);
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
    }
}
