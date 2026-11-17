//! P2 durable task store. One process-wide mutex serializes every load-mutate-save,
//! which is what makes a lease exclusive. Writes replace the file atomically.
use super::state::CollabState;
use crate::api::ApiError;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

static GATE: Mutex<()> = Mutex::new(());

fn internal(e: impl std::fmt::Display) -> ApiError {
    ApiError::new("internal", format!("collab store: {e}"))
}

pub fn load(path: &Path) -> Result<CollabState, ApiError> {
    match fs::read(path) {
        Ok(bytes) => {
            let state: CollabState = serde_json::from_slice(&bytes).map_err(|e| {
                ApiError::new("store_corrupt", format!("collab store is unreadable: {e}"))
            })?;
            if state.version != super::schema::SCHEMA_VERSION {
                return Err(ApiError::new(
                    "store_version",
                    "unsupported collab store version",
                ));
            }
            Ok(state)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(CollabState::default()),
        Err(e) => Err(internal(e)),
    }
}

pub fn save(path: &Path, state: &CollabState) -> Result<(), ApiError> {
    let parent = path
        .parent()
        .ok_or_else(|| internal("no parent directory"))?;
    fs::create_dir_all(parent).map_err(internal)?;
    let staging = path.with_extension(format!("json.{}.tmp", std::process::id()));
    let bytes = serde_json::to_vec_pretty(state).map_err(internal)?;
    let mut file = fs::File::create(&staging).map_err(internal)?;
    file.write_all(&bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| {
            let _ = fs::remove_file(&staging);
            internal(e)
        })?;
    drop(file);
    fs::rename(&staging, path).map_err(|e| {
        let _ = fs::remove_file(&staging);
        internal(e)
    })
}

/// Run `f` on the stored state under the gate; save only if `f` succeeded.
/// A corrupt store is reported, never silently replaced.
pub fn with_state<T>(
    path: &Path,
    f: impl FnOnce(&mut CollabState) -> Result<T, ApiError>,
) -> Result<T, ApiError> {
    let _gate = GATE.lock().unwrap_or_else(|p| p.into_inner());
    let mut state = load(path)?;
    let before = state.clone();
    let out = f(&mut state)?;
    if state != before {
        save(path, &state)?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_empty_and_corrupt_file_is_kept() {
        let dir = std::env::temp_dir().join(format!(
            "crewdesk-collab-store-{}",
            super::super::lease::fresh_token()
        ));
        let path = dir.join("s.json");
        assert_eq!(load(&path).unwrap(), CollabState::default());
        with_state(&path, |s| {
            s.next_task = 9;
            Ok(())
        })
        .unwrap();
        assert_eq!(load(&path).unwrap().next_task, 9);
        fs::write(&path, b"{not json").unwrap();
        assert_eq!(
            with_state(&path, |_| Ok(())).unwrap_err().code,
            "store_corrupt"
        );
        assert_eq!(fs::read(&path).unwrap(), b"{not json");
        let _ = fs::remove_dir_all(dir);
    }
}
