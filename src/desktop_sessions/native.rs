//! Native resume resolution: installed package and PE verification.
use super::*;

/// Deliberately no Debug/Serialize: OS argv/cwd contain private identifiers.
pub struct NativeResumePlan {
    pub program: PathBuf,
    pub args: Vec<OsString>,
    pub cwd: PathBuf,
}
pub struct VerifiedNative {
    pub program: PathBuf,
    pub profile: Profile,
}
/// Injection boundary for synthetic native fixtures; implementations own trust
/// verification. Production uses the fixed layouts below, never a session path.
pub trait NativeResolver: Send + Sync {
    fn resolve(&self, agent: Agent, profile: Profile) -> Result<VerifiedNative, SafeReason>;
}
#[derive(Clone, Copy)]
pub enum NativeArchitecture {
    X64,
    Arm64,
}
impl NativeArchitecture {
    fn machine(self) -> u16 {
        match self {
            Self::X64 => 0x8664,
            Self::Arm64 => 0xaa64,
        }
    }
}
/// An explicit installation allowlist. Direct candidates need native PE version
/// resources; npm roots must be the active package, never a backup scan root.
pub struct InstalledNativeResolver {
    pub direct: Vec<(Agent, PathBuf)>,
    pub npm_bins: Vec<PathBuf>,
    pub architecture: NativeArchitecture,
    discover_environment: bool,
}
impl Default for InstalledNativeResolver {
    fn default() -> Self {
        Self {
            direct: Vec::new(),
            npm_bins: Vec::new(),
            architecture: if cfg!(target_arch = "aarch64") {
                NativeArchitecture::Arm64
            } else {
                NativeArchitecture::X64
            },
            discover_environment: true,
        }
    }
}
impl InstalledNativeResolver {
    pub fn explicit(
        direct: Vec<(Agent, PathBuf)>,
        npm_bins: Vec<PathBuf>,
        architecture: NativeArchitecture,
    ) -> Self {
        Self {
            direct,
            npm_bins,
            architecture,
            discover_environment: false,
        }
    }
}
impl NativeResolver for InstalledNativeResolver {
    fn resolve(&self, agent: Agent, profile: Profile) -> Result<VerifiedNative, SafeReason> {
        let mut direct = self.direct.clone();
        let mut bins = self.npm_bins.clone();
        if self.discover_environment {
            // This explicit fixture/configuration boundary replaces both direct
            // discovery and PATH probing. Invalid configuration never falls back.
            if let Some(value) = std::env::var_os("CREWDESK_NATIVE_NPM_BINS") {
                let text = value.to_str().ok_or(SafeReason::Configuration)?;
                if text.len() > LINE_LIMIT {
                    return Err(SafeReason::Configuration);
                }
                let bins: Vec<PathBuf> =
                    serde_json::from_str(text).map_err(|_| SafeReason::Configuration)?;
                if bins.len() > 64
                    || bins
                        .iter()
                        .any(|p| !discovery::approved_local(p) || !p.is_dir() || backup_path(p))
                {
                    return Err(SafeReason::Configuration);
                }
                return Self::explicit(Vec::new(), bins, self.architecture).resolve(agent, profile);
            }
            if let Some(home) = dirs::home_dir() {
                direct.push((Agent::Claude, home.join(".local/bin/claude.exe")));
            }
            if let Some(value) = std::env::var_os("PATH") {
                for dir in std::env::split_paths(&value)
                    .take(MAX_NATIVE_CANDIDATES)
                    .filter(|p| p.is_absolute())
                {
                    direct.push((
                        agent,
                        dir.join(format!("{}.exe", agent_label(agent).to_ascii_lowercase())),
                    ));
                    bins.push(dir);
                }
            }
        }
        let mut failure = SafeReason::NativeUnavailable;
        for (candidate_agent, path) in direct.into_iter().take(MAX_NATIVE_CANDIDATES) {
            if candidate_agent != agent || !path.is_file() {
                continue;
            }
            let result = (|| {
                let native = verify_pe(&path, self.architecture, None)?;
                let version = pe_version(&native, agent)?;
                if !compatible(agent, profile, &version) {
                    return Err(SafeReason::NativeVersion);
                }
                Ok(VerifiedNative {
                    program: native,
                    profile,
                })
            })();
            match result {
                Ok(native) => return Ok(native),
                Err(reason) => failure = reason,
            }
        }
        for bin in bins.into_iter().take(MAX_NATIVE_CANDIDATES) {
            match resolve_npm(&bin, agent, profile, self.architecture) {
                Ok(native) => return Ok(native),
                Err(SafeReason::NativeUnavailable) => (),
                Err(reason) => failure = reason,
            }
        }
        Err(failure)
    }
}

#[derive(Deserialize)]
pub(super) struct Package {
    name: String,
    version: String,
    #[serde(default)]
    os: Vec<String>,
    #[serde(default)]
    cpu: Vec<String>,
    #[serde(default, rename = "optionalDependencies")]
    optional: HashMap<String, String>,
}
pub(super) fn bounded_file(path: &Path, limit: usize) -> Result<Vec<u8>, SafeReason> {
    let file = File::open(path).map_err(|_| SafeReason::Unavailable)?;
    if !file
        .metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= limit as u64)
    {
        return Err(SafeReason::Budget);
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| SafeReason::Unavailable)?;
    if bytes.len() > limit {
        return Err(SafeReason::Budget);
    }
    Ok(bytes)
}
/// Reads at most the last `limit` bytes of a regular file, starting at a line
/// boundary: when the file is longer, the cut first line is discarded.
pub(super) fn bounded_tail(path: &Path, limit: usize) -> Result<Vec<u8>, SafeReason> {
    let mut file = File::open(path).map_err(|_| SafeReason::Unavailable)?;
    let len = file
        .metadata()
        .ok()
        .filter(std::fs::Metadata::is_file)
        .ok_or(SafeReason::Budget)?
        .len();
    let skip = len.saturating_sub(limit as u64);
    // Start one byte early so a cut that lands exactly on a line start keeps that line.
    let start = skip.saturating_sub(1);
    file.seek(SeekFrom::Start(start))
        .map_err(|_| SafeReason::Unavailable)?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + u64::from(skip > 0))
        .read_to_end(&mut bytes)
        .map_err(|_| SafeReason::Unavailable)?;
    if skip > 0 {
        let first = bytes
            .iter()
            .position(|b| *b == b'\n')
            .map_or(bytes.len(), |n| n + 1);
        bytes.drain(..first);
    }
    Ok(bytes)
}
pub(super) fn package(path: &Path, name: &str) -> Result<Package, SafeReason> {
    let metadata = path.join("package.json");
    if !discovery::approved_local(&metadata) {
        return Err(SafeReason::NativeUnavailable);
    }
    let parsed: Package = serde_json::from_slice(&bounded_file(&metadata, LINE_LIMIT)?)
        .map_err(|_| SafeReason::NativeVersion)?;
    if parsed.name != name || parsed.version.len() > 64 {
        return Err(SafeReason::NativeVersion);
    }
    Ok(parsed)
}
pub(super) fn compatible(agent: Agent, profile: Profile, version: &str) -> bool {
    // Windows PE FileVersion uses a fourth, zero revision component.
    let version = version
        .strip_suffix(".0")
        .filter(|v| semver(v))
        .unwrap_or(version);
    match (agent, profile) {
        (Agent::Claude, Profile::ClaudeSdk) => version.starts_with("2.") && semver(version),
        (Agent::Codex, Profile::CodexRollout) => {
            matches!(version, "0.166.0" | "0.167.0" | "0.167.1" | "0.168.0")
        }
        (Agent::OpenCode, Profile::OpenCode1193) => version == "1.19.3",
        (Agent::OpenCode, Profile::OpenCodeV2) => version == "dev",
        _ => false,
    }
}
pub(super) fn semver(version: &str) -> bool {
    let mut count = 0;
    for part in version.split('.') {
        if part.is_empty() || part.len() > 10 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        count += 1;
    }
    count == 3
}
pub(super) fn resolve_npm(
    bin: &Path,
    agent: Agent,
    profile: Profile,
    arch: NativeArchitecture,
) -> Result<VerifiedNative, SafeReason> {
    if !discovery::approved_local(bin) || backup_path(bin) {
        return Err(SafeReason::NativeUnavailable);
    }
    // Only fixed active roots adjacent to PATH shims. No wrappers are read.
    let (root, name) = match agent {
        Agent::Codex => (bin.join("node_modules/@openai/codex"), "@openai/codex"),
        Agent::OpenCode => (bin.join("node_modules/opencode-ai"), "opencode-ai"),
        Agent::Claude => return Err(SafeReason::NativeUnavailable),
    };
    let parent = package(&root, name)?;
    if !compatible(agent, profile, &parent.version) {
        return Err(SafeReason::NativeVersion);
    }
    // These are the reviewed Windows-x64 package profiles. Arm64 is explicit
    // unavailable until an architecture-specific package contract is approved.
    if !matches!(arch, NativeArchitecture::X64) {
        return Err(SafeReason::NativeArchitecture);
    }
    let (dependency, relative) = match agent {
        Agent::Codex => (
            "@openai/codex-win32-x64",
            "vendor/x86_64-pc-windows-msvc/bin/codex.exe",
        ),
        Agent::OpenCode => ("opencode-windows-x64", "bin/opencode.exe"),
        Agent::Claude => return Err(SafeReason::NativeUnavailable),
    };
    let alias = format!("npm:@openai/codex@{}-win32-x64", parent.version);
    let dependency_version = parent
        .optional
        .get(dependency)
        .ok_or(SafeReason::NativeVersion)?;
    let alias_install = agent == Agent::Codex && dependency_version == &alias;
    if dependency_version != &parent.version && !alias_install {
        return Err(SafeReason::NativeVersion);
    }
    for platform in [
        root.join("node_modules").join(dependency),
        bin.join("node_modules").join(dependency),
    ] {
        if !platform.exists() {
            continue;
        }
        let metadata = package(
            &platform,
            if alias_install {
                "@openai/codex"
            } else {
                dependency
            },
        )?;
        let expected_version = if alias_install {
            format!("{}-win32-x64", parent.version)
        } else {
            parent.version.clone()
        };
        if metadata.version != expected_version
            || metadata.os != ["win32"]
            || metadata.cpu != ["x64"]
        {
            return Err(SafeReason::NativeVersion);
        }
        let program = verify_pe(&platform.join(relative), arch, Some(&platform))?;
        return Ok(VerifiedNative { program, profile });
    }
    let program = verify_pe(&root.join(relative), arch, Some(&root))?;
    Ok(VerifiedNative { program, profile })
}

pub(super) fn verify_pe(
    path: &Path,
    arch: NativeArchitecture,
    contained: Option<&Path>,
) -> Result<PathBuf, SafeReason> {
    if !path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        || !discovery::approved_local(path)
        || backup_path(path)
    {
        return Err(SafeReason::NativeUnavailable);
    }
    let canonical = std::fs::canonicalize(path).map_err(|_| SafeReason::NativeUnavailable)?;
    if let Some(root) = contained {
        let root = std::fs::canonicalize(root).map_err(|_| SafeReason::NativeUnavailable)?;
        if !canonical.starts_with(root) {
            return Err(SafeReason::Denied);
        }
    }
    let mut file = File::open(&canonical).map_err(|_| SafeReason::NativeUnavailable)?;
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos)
        .map_err(|_| SafeReason::NativeUnavailable)?;
    if &dos[..2] != b"MZ" {
        return Err(SafeReason::NativeUnavailable);
    }
    let offset = u32::from_le_bytes(
        dos[60..64]
            .try_into()
            .map_err(|_| SafeReason::NativeUnavailable)?,
    ) as u64;
    if offset > 1024 * 1024 {
        return Err(SafeReason::NativeUnavailable);
    }
    file.seek(SeekFrom::Start(offset))
        .map_err(|_| SafeReason::NativeUnavailable)?;
    let mut header = [0u8; 24];
    file.read_exact(&mut header)
        .map_err(|_| SafeReason::NativeUnavailable)?;
    if &header[..4] != b"PE\0\0" {
        return Err(SafeReason::NativeUnavailable);
    }
    if u16::from_le_bytes([header[4], header[5]]) != arch.machine() {
        return Err(SafeReason::NativeArchitecture);
    }
    if u16::from_le_bytes([header[22], header[23]]) & 0x2002 != 0x0002 {
        return Err(SafeReason::NativeUnavailable);
    }
    let optional_size = u16::from_le_bytes([header[20], header[21]]);
    if optional_size < 112 || u16::from_le_bytes([header[6], header[7]]) == 0 {
        return Err(SafeReason::NativeUnavailable);
    }
    let mut magic = [0u8; 2];
    file.read_exact(&mut magic)
        .map_err(|_| SafeReason::NativeUnavailable)?;
    if u16::from_le_bytes(magic) != 0x20b {
        return Err(SafeReason::NativeArchitecture);
    }
    Ok(canonical)
}

pub(super) fn backup_path(path: &Path) -> bool {
    path.components()
        .filter_map(|c| c.as_os_str().to_str())
        .any(|part| {
            let part = part.to_ascii_lowercase();
            part.starts_with(".codex-")
                || matches!(part.as_str(), "backup" | "backups" | "staging" | ".staging")
        })
}

/// Bounded PE resource inspection; never run `--version` or a package script.
/// A direct native install without recognizable identity/version is unavailable.
pub(super) fn pe_version(path: &Path, agent: Agent) -> Result<String, SafeReason> {
    let mut file = File::open(path).map_err(|_| SafeReason::NativeUnavailable)?;
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos)
        .map_err(|_| SafeReason::NativeUnavailable)?;
    let offset = u32::from_le_bytes(
        dos[60..64]
            .try_into()
            .map_err(|_| SafeReason::NativeUnavailable)?,
    ) as u64;
    file.seek(SeekFrom::Start(offset + 6))
        .map_err(|_| SafeReason::NativeUnavailable)?;
    let mut count = [0u8; 2];
    file.read_exact(&mut count)
        .map_err(|_| SafeReason::NativeUnavailable)?;
    let sections = u16::from_le_bytes(count) as usize;
    if sections > 96 {
        return Err(SafeReason::NativeVersion);
    }
    file.seek(SeekFrom::Start(offset + 20))
        .map_err(|_| SafeReason::NativeUnavailable)?;
    file.read_exact(&mut count)
        .map_err(|_| SafeReason::NativeUnavailable)?;
    file.seek(SeekFrom::Start(
        offset + 24 + u16::from_le_bytes(count) as u64,
    ))
    .map_err(|_| SafeReason::NativeUnavailable)?;
    let mut table = vec![0; sections * 40];
    file.read_exact(&mut table)
        .map_err(|_| SafeReason::NativeVersion)?;
    for section in table.chunks_exact(40) {
        if &section[..5] != b".rsrc" {
            continue;
        }
        let size = u32::from_le_bytes(
            section[16..20]
                .try_into()
                .map_err(|_| SafeReason::NativeVersion)?,
        ) as usize;
        let start = u32::from_le_bytes(
            section[20..24]
                .try_into()
                .map_err(|_| SafeReason::NativeVersion)?,
        ) as u64;
        if size > 2 * 1024 * 1024 {
            return Err(SafeReason::NativeVersion);
        }
        let mut bytes = vec![0; size];
        file.seek(SeekFrom::Start(start))
            .map_err(|_| SafeReason::NativeVersion)?;
        file.read_exact(&mut bytes)
            .map_err(|_| SafeReason::NativeVersion)?;
        let words: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|p| u16::from_le_bytes([p[0], p[1]]))
            .collect();
        let resource = String::from_utf16_lossy(&words).to_ascii_lowercase();
        if !resource.contains(&agent_label(agent).to_ascii_lowercase()) {
            return Err(SafeReason::NativeVersion);
        }
        let marker: Vec<u16> = "FileVersion\0".encode_utf16().collect();
        if let Some(index) = words.windows(marker.len()).position(|w| w == marker) {
            let value: Vec<u16> = words[index + marker.len()..]
                .iter()
                .copied()
                .skip_while(|w| *w == 0)
                .take_while(|w| *w != 0)
                .take(64)
                .collect();
            return String::from_utf16(&value).map_err(|_| SafeReason::NativeVersion);
        }
    }
    Err(SafeReason::NativeVersion)
}
