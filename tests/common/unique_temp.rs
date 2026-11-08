use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

/// Allocate one fixture's directory; sockets and child files derive from it.
pub fn create(prefix: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    reserve(&std::env::temp_dir(), prefix, stamp, &NEXT)
}

fn reserve(parent: &Path, prefix: &str, stamp: u128, sequence: &AtomicU64) -> PathBuf {
    loop {
        // Wall-clock ticks can repeat across Windows test threads. The counter
        // separates threads; exclusive creation also rejects stale directories.
        let next = sequence.fetch_add(1, Ordering::Relaxed);
        let root = parent.join(format!("{prefix}-{}-{stamp}-{next}", std::process::id()));
        match std::fs::create_dir(&root) {
            Ok(()) => return root,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => panic!("cannot reserve fixture {}: {error}", root.display()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    struct OwnedRoot(PathBuf);

    impl Drop for OwnedRoot {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).unwrap();
        }
    }

    #[test]
    fn same_clock_tick_keeps_parallel_fixtures_and_cleanup_independent() {
        let parent = OwnedRoot(create("crewdesk-fixture-regression"));
        let sequence = AtomicU64::new(0);
        let roots = std::thread::scope(|scope| {
            let handles: Vec<_> = (0..16)
                .map(|_| scope.spawn(|| reserve(&parent.0, "fixture", 42, &sequence)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap())
                .collect::<Vec<_>>()
        });
        assert_eq!(
            roots.iter().collect::<HashSet<_>>().len(),
            16,
            "fixture directories collide at one clock tick"
        );
        let sockets: HashSet<_> = roots
            .iter()
            .map(|root| format!("{}.sock", root.file_name().unwrap().to_string_lossy()))
            .collect();
        assert_eq!(
            sockets.len(),
            16,
            "fixture sockets collide at one clock tick"
        );
        for root in &roots {
            std::fs::write(root.join("probe.ps1"), "owned script").unwrap();
        }
        std::fs::remove_dir_all(&roots[0]).unwrap();
        for root in &roots[1..] {
            assert_eq!(
                std::fs::read_to_string(root.join("probe.ps1")).unwrap(),
                "owned script"
            );
        }
    }

    #[test]
    fn stale_candidate_is_not_reused_or_removed() {
        let parent = OwnedRoot(create("crewdesk-stale-fixture-regression"));
        let first = reserve(&parent.0, "fixture", 42, &AtomicU64::new(0));
        std::fs::write(first.join("sentinel"), "existing owner").unwrap();
        let second = reserve(&parent.0, "fixture", 42, &AtomicU64::new(0));
        assert_ne!(first, second, "an existing fixture was silently reused");
        std::fs::remove_dir_all(second).unwrap();
        assert_eq!(
            std::fs::read_to_string(first.join("sentinel")).unwrap(),
            "existing owner"
        );
    }
}
