//! Conservative, read-only process-kind hints. Explicit reports remain the lifecycle authority.
use crate::api::lock;
use crate::server::{Pane, Shared};
use serde::Serialize;
#[cfg(any(windows, test))]
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Detection {
    pub agent: String,
    pub process_id: u32,
    /// Only the executable basename is exposed, never command arguments or environment.
    pub executable: String,
    pub evidence: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Seed {
    pane: usize,
    child: u32,
    foreground: Option<u32>,
}

fn seed(id: usize, p: &Pane) -> Option<Seed> {
    #[cfg(unix)]
    let foreground = p
        .master
        .process_group_leader()
        .and_then(|pid| u32::try_from(pid).ok());
    #[cfg(not(unix))]
    let foreground = None;
    Some(Seed {
        pane: id,
        child: p.child.process_id()?,
        foreground,
    })
}

/// I/O happens outside State's mutex. A second identity check prevents attaching a stale
/// result to a replaced pane child. No shell, agent command or external probe is launched.
pub fn refresh(shared: &Shared) {
    let seeds: Vec<_> = {
        let st = lock(shared);
        if st.cfg.agent_detection {
            st.panes.iter().map(|(&id, p)| (id, seed(id, p))).collect()
        } else {
            Vec::new()
        }
    };
    #[cfg(windows)]
    let processes = if seeds.iter().any(|(_, s)| s.is_some()) {
        windows_processes()
    } else {
        None
    };
    // A failed process snapshot says nothing about whether an agent is still there.
    #[cfg(windows)]
    let scanned = processes.is_some();
    #[cfg(not(windows))]
    let scanned = true;
    // One index serves every pane of this tick.
    #[cfg(windows)]
    let index = processes.as_deref().and_then(ProcessIndex::new);
    let results: Vec<_> = seeds
        .into_iter()
        .map(|(id, s)| {
            let result = s.and_then(|s| {
                #[cfg(target_os = "linux")]
                let result = linux_detect(s.foreground);
                #[cfg(target_os = "macos")]
                let result = macos_detect(s.foreground);
                #[cfg(windows)]
                let result = index
                    .as_ref()
                    .and_then(|index| index.select(s.child, &is_crewdesk_shim));
                #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
                let result: Option<Detection> = None;
                result
            });
            (id, s, result)
        })
        .collect();
    let mut st = lock(shared);
    let enabled = st.cfg.agent_detection;
    let mut changed = Vec::new();
    let mut claude_gone = Vec::new();
    if !enabled {
        for (&id, pane) in &mut st.panes {
            if pane.detected_agent.take().is_some() {
                changed.push(id);
            }
        }
    } else {
        for (id, observed, result) in results {
            if let Some(pane) = st.panes.get_mut(&id) {
                let current = seed(id, pane) == observed;
                let result = if current { result } else { None };
                if scanned
                    && current
                    && pane
                        .claude_hooks
                        .process_gone(result.as_ref().map(|d| d.agent.as_str()))
                {
                    claude_gone.push(id);
                }
                if pane.detected_agent != result {
                    // The detected agent process is gone (not merely replaced).
                    let ended = pane.detected_agent.is_some() && result.is_none();
                    pane.detected_agent = result;
                    changed.push(id);
                    if ended && st.subagents.parent_ended(id) {
                        st.desktop.invalidate();
                        st.sync_subagent_hold(id);
                    }
                }
            }
        }
    }
    // Claude was killed before `SessionEnd`: its hook record goes with it.
    for id in claude_gone {
        crate::api::agent::release_claude_hooks(&mut st, id);
    }
    // Codex sends no completion event: children silent past the TTL are marked stale.
    if st
        .subagents
        .expire_idle(std::time::Instant::now(), crate::subagent::CODEX_IDLE_TTL)
    {
        st.desktop.invalidate();
        for id in st.panes.keys().copied().collect::<Vec<_>>() {
            st.sync_subagent_hold(id);
        }
    }
    for pid in changed {
        let detected = st.panes.get(&pid).and_then(|p| p.detected_agent.clone());
        st.events.record(
            "agent.detected",
            Some(pid),
            serde_json::json!({"detected_agent": detected}),
        );
        st.relayout_pane(pid);
    }
}

pub fn backend() -> &'static str {
    if cfg!(target_os = "linux") {
        "linux-foreground-process"
    } else if cfg!(target_os = "macos") {
        "macos-foreground-process"
    } else if cfg!(windows) {
        "windows-descendant-process"
    } else {
        "unsupported"
    }
}

#[cfg(any(target_os = "linux", test))]
fn base(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn kind(name: &str) -> Option<&'static str> {
    let name = name.strip_suffix(".exe").unwrap_or(name);
    match name {
        "claude" => Some("claude"),
        "codex" => Some("codex"),
        "sigma" => Some("sigma"),
        "opencode" => Some("opencode"),
        "gemini" => Some("gemini"),
        "agy" => Some("agy"),
        "grok" => Some("grok"),
        "copilot" => Some("copilot"),
        "cursor-agent" => Some("cursor"),
        "pi" => Some("pi"),
        "omp" => Some("omp"),
        "mastracode" => Some("mastracode"),
        "kiro-cli" => Some("kiro"),
        "droid" => Some("droid"),
        "hermes" => Some("hermes"),
        "kilo" => Some("kilo"),
        "kimi" => Some("kimi"),
        "amp" => Some("amp"),
        "qwen" => Some("qwen"),
        "letta" => Some("letta"),
        "maki" => Some("maki"),
        "muse" => Some("muse"),
        "aider" => Some("aider"),
        _ => None,
    }
}

/// Match only a real executable or the interpreter's script position, never arbitrary args.
#[cfg(any(target_os = "linux", test))]
fn classify(executable: &str, args: &[String]) -> Option<&'static str> {
    if let Some(kind) = kind(base(executable)) {
        return Some(kind);
    }
    if !matches!(
        base(executable),
        "node" | "nodejs" | "bun" | "python" | "python3"
    ) {
        return None;
    }
    let script = args.get(1)?;
    if script.starts_with('-') {
        return None;
    }
    if let Some(kind) = kind(base(script)) {
        return Some(kind);
    }
    let normalized = script.replace('\\', "/");
    let parts: Vec<_> = normalized.split('/').collect();
    for (package, kind) in [
        ("@anthropic-ai/claude-code", "claude"),
        ("@openai/codex", "codex"),
        ("@google/gemini-cli", "gemini"),
        ("@github/copilot", "copilot"),
        ("@mariozechner/pi-coding-agent", "pi"),
    ] {
        let components: Vec<_> = package.split('/').collect();
        if parts
            .windows(components.len() + 1)
            .any(|w| w[0] == "node_modules" && w[1..] == components)
        {
            return Some(kind);
        }
    }
    None
}

#[cfg(target_os = "linux")]
fn linux_detect(foreground: Option<u32>) -> Option<Detection> {
    use std::io::Read;
    let pid = foreground?;
    let root = std::path::PathBuf::from(format!("/proc/{pid}"));
    let before = std::fs::read_to_string(root.join("stat")).ok()?;
    let executable = std::fs::read_link(root.join("exe")).ok()?;
    let mut bytes = Vec::new();
    std::fs::File::open(root.join("cmdline"))
        .ok()?
        .take(16_385)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() > 16_384 {
        return None;
    }
    let args: Vec<_> = bytes
        .split(|b| *b == 0)
        .filter(|v| !v.is_empty())
        .map(|v| String::from_utf8(v.to_vec()).ok())
        .collect::<Option<_>>()?;
    let after = std::fs::read_to_string(root.join("stat")).ok()?;
    if std::fs::read_link(root.join("exe")).ok()? != executable {
        return None;
    }
    // pid/starttime must remain the same even if a process exits during observation.
    let identity = |s: &str| {
        s.rsplit_once(") ")
            .and_then(|(_, fields)| fields.split_whitespace().nth(19))
            .map(str::to_string)
    };
    if identity(&before).is_none() || identity(&before) != identity(&after) {
        return None;
    }
    let executable = executable.to_str()?;
    Some(Detection {
        agent: classify(executable, &args)?.into(),
        process_id: pid,
        executable: base(executable).to_string(),
        evidence: "linux-foreground-process",
    })
}

#[cfg(target_os = "macos")]
fn macos_detect(foreground: Option<u32>) -> Option<Detection> {
    let pid = foreground?;
    let mut buf = [0u8; 256];
    // SAFETY: buf is writable for its full advertised length and proc_name does not retain it.
    let n = unsafe {
        libc::proc_name(
            i32::try_from(pid).ok()?,
            buf.as_mut_ptr().cast(),
            buf.len() as u32,
        )
    };
    if n <= 0 || n as usize >= buf.len() {
        return None;
    }
    let name = std::str::from_utf8(&buf[..n as usize])
        .ok()?
        .trim_end_matches('\0');
    Some(Detection {
        agent: kind(name)?.into(),
        process_id: pid,
        executable: name.into(),
        evidence: "macos-foreground-process",
    })
}

#[cfg(any(windows, test))]
#[derive(Debug, Clone)]
struct Process {
    pid: u32,
    parent: u32,
    executable: String,
    identity: Option<crate::process_tree::Identity>,
}

/// A validated process from the pane tree. The full image path stays private.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Survivor {
    pub(crate) identity: crate::process_tree::Identity,
    pub(crate) executable: String,
}

pub(crate) fn live_tree_with(
    root: Option<&crate::process_tree::Identity>,
    known: &[Survivor],
) -> Option<Vec<Survivor>> {
    #[cfg(windows)]
    {
        let (processes, _pinned) = windows_owned_processes()?;
        tree_from(root?, known, &processes)
    }
    #[cfg(not(windows))]
    {
        let _ = (root, known);
        Some(Vec::new())
    }
}

/// The trees of several pane roots from one process snapshot, for read-only listings.
/// `read` runs while every process of the snapshot is still pinned by an open handle, so a
/// pid it finds in another system table cannot have changed hands. None = no snapshot.
#[cfg(windows)]
pub(crate) fn with_listing_trees<R>(
    roots: &[(crate::process_tree::Identity, Vec<Survivor>)],
    read: impl FnOnce(Vec<Option<Vec<Survivor>>>) -> R,
) -> Option<R> {
    let (processes, _pinned) = windows_owned_processes()?;
    Some(read(listing_trees(roots, &processes)))
}

/// Unlike `live_tree_with`, which decides what may be terminated, a process whose identity
/// cannot be read is left out instead of making the whole tree unknown. An unreadable holder
/// of a root or known pid stays: it shows that the pid changed hands.
#[cfg(any(windows, test))]
fn listing_trees(
    roots: &[(crate::process_tree::Identity, Vec<Survivor>)],
    processes: &[Process],
) -> Vec<Option<Vec<Survivor>>> {
    roots
        .iter()
        .map(|(root, known)| {
            let readable: Vec<_> = processes
                .iter()
                .filter(|p| {
                    p.identity.is_some()
                        || p.pid == root.pid
                        || known.iter().any(|k| k.identity.pid == p.pid)
                })
                .cloned()
                .collect();
            tree_from(root, known, &readable)
        })
        .collect()
}

/// A live root and candidate share a real Windows parent chain.
#[cfg(windows)]
pub(crate) fn process_descends_from(root: u32, candidate: u32) -> Option<bool> {
    let (processes, _pinned) = windows_owned_processes()?;
    descends_from(root, candidate, &processes)
}

/// Follows the candidate's own parents instead of listing the root's whole tree, so another
/// child of the root that is just starting, or that cannot be read, does not matter.
/// `None` means the root is an ancestor by pid but its identity could not be confirmed.
#[cfg(any(windows, test))]
fn descends_from(root: u32, candidate: u32, processes: &[Process]) -> Option<bool> {
    let find = |pid: u32| processes.iter().find(|process| process.pid == pid);
    // An absent old daemon cannot own a newly attached client.
    if find(root).is_none() {
        return Some(false);
    }
    let mut current = find(candidate)?;
    let mut certain = true;
    // A chain is never longer than the process list; a loop of reused pids ends here too.
    for _ in 0..processes.len() {
        certain &= current.identity.is_some();
        if current.pid == root {
            return certain.then_some(true);
        }
        let Some(parent) = find(current.parent).filter(|p| p.pid != current.pid) else {
            return Some(false);
        };
        // A parent born after its child is another process that was given the same pid.
        if let (Some(child), Some(parent)) = (&current.identity, &parent.identity)
            && parent.created > child.created
        {
            return Some(false);
        }
        current = parent;
    }
    Some(false)
}

#[cfg(any(windows, test))]
fn tree_from(
    root: &crate::process_tree::Identity,
    known: &[Survivor],
    processes: &[Process],
) -> Option<Vec<Survivor>> {
    // The root's owned process handle is retained by the caller, including after exit.
    // Its captured birth permits finding children whose root has already exited.
    let mut members = Vec::new();
    if processes
        .iter()
        .any(|p| p.pid == root.pid && p.identity.is_none())
    {
        return None;
    }
    if !processes
        .iter()
        .any(|p| p.pid == root.pid && p.identity.as_ref() != Some(root))
    {
        members.push(root.clone());
    }
    for survivor in known {
        if processes
            .iter()
            .any(|p| p.pid == survivor.identity.pid && p.identity.is_none())
        {
            return None;
        }
        if processes
            .iter()
            .any(|p| p.identity.as_ref() == Some(&survivor.identity))
            && !members.contains(&survivor.identity)
        {
            members.push(survivor.identity.clone());
        }
    }
    let mut i = 0;
    while i < members.len() && members.len() <= processes.len() + 1 {
        let parent = &members[i].clone();
        for process in processes {
            if process.parent == parent.pid
                && process.pid != parent.pid
                && process.identity.is_none()
            {
                return None;
            }
            if let Some(identity) = &process.identity
                && process.parent == parent.pid
                && identity.pid != parent.pid
                && identity.created >= parent.created
                && !members.contains(identity)
            {
                members.push(identity.clone());
            }
        }
        i += 1;
    }
    let mut out: Vec<_> = processes
        .iter()
        .filter_map(|p| {
            let identity = p.identity.as_ref()?;
            members.contains(identity).then(|| Survivor {
                identity: identity.clone(),
                executable: p.executable.clone(),
            })
        })
        .collect();
    out.sort_by_key(|p| (p.identity.pid != root.pid, p.identity.pid));
    Some(out)
}

/// A CrewDesk pane PATH shim (`<home>/shims/<sha>/claude.exe`) wrapping the real agent.
#[cfg(any(windows, test))]
fn is_crewdesk_shim(process: &Process) -> bool {
    // The periodic snapshot carries basenames only; query the image of a candidate.
    let image = match &process.identity {
        Some(identity) => identity.image_path(),
        None => match crate::process_tree::capture(process.pid) {
            Some(identity) => identity.image_path(),
            None => return false,
        },
    };
    image.parent().is_some_and(crate::shim_core::is_shim_dir)
}

#[cfg(test)]
fn select_descendant(root: u32, processes: &[Process]) -> Option<Detection> {
    select_descendant_with(root, processes, &is_crewdesk_shim)
}

#[cfg(test)]
fn select_descendant_with(
    root: u32,
    processes: &[Process],
    is_shim: &dyn Fn(&Process) -> bool,
) -> Option<Detection> {
    ProcessIndex::new(processes)?.select(root, is_shim)
}

/// The parts of one process snapshot that do not depend on the pane: the parent table and
/// the processes that are agents.
#[cfg(any(windows, test))]
struct ProcessIndex<'a> {
    by_id: BTreeMap<u32, &'a Process>,
    agents: Vec<(&'static str, &'a Process)>,
}

#[cfg(test)]
thread_local! {
    /// Indexes built on this thread; lets a test hold one tick to one build.
    static INDEX_BUILDS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(any(windows, test))]
impl<'a> ProcessIndex<'a> {
    /// `None` for a snapshot too large to trust.
    fn new(processes: &'a [Process]) -> Option<Self> {
        if processes.len() > 16_384 {
            return None;
        }
        #[cfg(test)]
        INDEX_BUILDS.with(|builds| builds.set(builds.get() + 1));
        Some(Self {
            by_id: processes.iter().map(|p| (p.pid, p)).collect(),
            agents: processes
                .iter()
                .filter_map(|p| Some((kind(&p.executable.to_ascii_lowercase())?, p)))
                .collect(),
        })
    }

    /// The agent that owns the pane whose root process is `root`.
    fn select(&self, root: u32, is_shim: &dyn Fn(&Process) -> bool) -> Option<Detection> {
        let by_id = &self.by_id;
        if !by_id.contains_key(&root) {
            return None;
        }
        let mut found = Vec::new();
        for &(agent, process) in &self.agents {
            let mut current = process.pid;
            let mut visited = BTreeSet::new();
            for depth in 0..64 {
                if current == root {
                    found.push((agent, depth, process));
                    break;
                }
                if !visited.insert(current) {
                    break;
                }
                current = match by_id.get(&current) {
                    Some(p) => p.parent,
                    None => break,
                };
            }
        }
        let kinds: BTreeSet<_> = found.iter().map(|(kind, _, _)| *kind).collect();
        found.sort_by_key(|(_, depth, p)| (*depth, p.pid));
        let (agent, top_depth, mut process) = *found.first()?;
        if kinds.len() != 1 {
            // Mixed kinds: the unique shallowest agent owns the pane, but only when every
            // agent of another kind runs underneath it (e.g. sigma launching codex).
            if found
                .iter()
                .any(|(other, depth, _)| *depth == top_depth && *other != agent)
            {
                return None;
            }
            let top_pid = process.pid;
            let under_top = |start: &Process| {
                let mut current = start.parent;
                let mut visited = BTreeSet::new();
                for _ in 0..64 {
                    if current == top_pid {
                        return true;
                    }
                    if !visited.insert(current) {
                        return false;
                    }
                    current = match by_id.get(&current) {
                        Some(p) => p.parent,
                        None => return false,
                    };
                }
                false
            };
            if !found
                .iter()
                .all(|(other, _, p)| *other == agent || under_top(p))
            {
                return None;
            }
        }
        // A shim and the real CLI share a name: report the real child, not the wrapper.
        while is_shim(process) {
            match found
                .iter()
                .find(|(kind, _, p)| *kind == agent && p.parent == process.pid)
            {
                Some((_, _, child)) => process = child,
                None => break,
            }
        }
        Some(Detection {
            agent: agent.into(),
            process_id: process.pid,
            executable: process.executable.clone(),
            evidence: "windows-descendant-process",
        })
    }
}

#[cfg(all(test, windows))]
mod index_tests;

/// Pin candidates before taking the parent snapshot. A reused PID can therefore never
/// contribute an old PPID edge to a newly captured process object.
#[cfg(windows)]
fn windows_owned_processes() -> Option<(Vec<Process>, Vec<crate::process_tree::Handle>)> {
    let candidates = windows_processes()?;
    let mut identities = BTreeMap::new();
    let mut pinned = Vec::new();
    for process in candidates {
        if let Some((identity, handle)) = crate::process_tree::pin(process.pid) {
            identities.insert(process.pid, identity);
            pinned.push(handle);
        }
    }
    let mut fresh = windows_processes()?;
    for process in &mut fresh {
        process.identity = identities.remove(&process.pid);
    }
    Some((fresh, pinned))
}

#[cfg(windows)]
fn windows_processes() -> Option<Vec<Process>> {
    use windows_sys::Win32::Foundation::{
        CloseHandle, ERROR_NO_MORE_FILES, GetLastError, INVALID_HANDLE_VALUE,
    };
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW,
        TH32CS_SNAPPROCESS,
    };
    // SAFETY: a process-only read-only snapshot needs no injected code or elevated handle.
    let snapshot = unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) };
    if snapshot == INVALID_HANDLE_VALUE {
        return None;
    }
    // RAII closes the handle on every early return.
    struct Snapshot(windows_sys::Win32::Foundation::HANDLE);
    impl Drop for Snapshot {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }
    let _guard = Snapshot(snapshot);
    let mut entry: PROCESSENTRY32W = unsafe { std::mem::zeroed() };
    entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
    let mut records = Vec::new();
    if unsafe { Process32FirstW(snapshot, &mut entry) } == 0 {
        return None;
    }
    loop {
        if records.len() >= 16_384 {
            return None;
        }
        let len = entry.szExeFile.iter().position(|c| *c == 0)?;
        records.push(Process {
            pid: entry.th32ProcessID,
            parent: entry.th32ParentProcessID,
            executable: String::from_utf16(&entry.szExeFile[..len]).ok()?,
            identity: None,
        });
        if unsafe { Process32NextW(snapshot, &mut entry) } == 0 {
            if unsafe { GetLastError() } != ERROR_NO_MORE_FILES {
                return None;
            }
            break;
        }
    }
    Some(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| (*s).into()).collect()
    }
    #[test]
    fn listing_trees_leave_out_unreadable_processes_instead_of_failing() {
        let root = crate::process_tree::fixture(10, 100, "C:/owned/root.exe");
        let process = |pid: u32, parent: u32, born: Option<u64>| Process {
            pid,
            parent,
            executable: format!("{pid}.exe"),
            identity: born.map(|born| crate::process_tree::fixture(pid, born, "C:/owned/root.exe")),
        };
        let processes = [
            process(10, 1, Some(100)),
            process(20, 10, Some(120)),
            process(30, 10, None),
        ];
        assert_eq!(tree_from(&root, &[], &processes), None);
        let trees = listing_trees(&[(root.clone(), Vec::new())], &processes);
        let pids: Vec<_> = trees[0].iter().flatten().map(|p| p.identity.pid).collect();
        assert_eq!(pids, [10, 20]);
        // An unreadable holder of the root pid still voids the tree.
        let taken = [process(10, 1, None)];
        assert_eq!(listing_trees(&[(root, Vec::new())], &taken), [None]);
    }

    #[test]
    fn nesting_follows_only_the_candidates_own_parents() {
        let process = |pid: u32, parent: u32, born: Option<u64>| Process {
            pid,
            parent,
            executable: format!("{pid}.exe"),
            identity: born.map(|born| crate::process_tree::fixture(pid, born, "C:/owned/root.exe")),
        };
        // Hub 10 has shell 20 (with 21 inside) and a child 30 that is still starting.
        // Terminal 40 with shell 41 is unrelated; 50's parent pid was reused by a newer 51.
        let processes = [
            process(10, 1, Some(100)),
            process(20, 10, Some(120)),
            process(21, 20, Some(130)),
            process(30, 10, None),
            process(31, 30, Some(150)),
            process(40, 2, Some(90)),
            process(41, 40, Some(140)),
            process(50, 51, Some(110)),
            process(51, 10, Some(160)),
        ];
        assert_eq!(descends_from(10, 21, &processes), Some(true));
        assert_eq!(descends_from(10, 41, &processes), Some(false));
        assert_eq!(descends_from(10, 50, &processes), Some(false));
        assert_eq!(
            descends_from(99, 41, &processes),
            Some(false),
            "no such hub"
        );
        assert_eq!(descends_from(10, 31, &processes), None, "unreadable parent");
        assert_eq!(
            descends_from(10, 77, &processes),
            None,
            "unlisted candidate"
        );
    }

    #[test]
    fn process_matching_does_not_use_printed_text_or_arbitrary_arguments() {
        assert_eq!(classify("/opt/codex", &[]), Some("codex"));
        assert_eq!(classify("/opt/sigma", &[]), Some("sigma"));
        assert_eq!(classify("/bin/echo", &args(&["echo", "sigma"])), None);
        assert_eq!(classify("/usr/bin/sleep", &args(&["codex", "50"])), None);
        assert_eq!(classify("/bin/echo", &args(&["echo", "codex"])), None);
        assert_eq!(
            classify("/usr/bin/node", &args(&["node", "-e", "codex"])),
            None
        );
        assert_eq!(
            classify(
                "/usr/bin/node",
                &args(&["node", "/usr/lib/node_modules/@openai/codex/bin/codex.js"])
            ),
            Some("codex")
        );
        assert_eq!(
            classify("/usr/bin/node", &args(&["node", "/x/codex-example.js"])),
            None
        );
        assert_eq!(
            classify(
                "/usr/bin/node",
                &args(&["node", "/x/ordinary.js", "@openai/codex"])
            ),
            None
        );
        assert_eq!(
            kind("agent"),
            None,
            "generic executable names are ambiguous"
        );
    }

    #[test]
    fn antigravity_has_its_own_detected_kind() {
        assert_eq!(kind("agy"), Some("agy"));
        assert_eq!(classify("/opt/agy", &[]), Some("agy"));
        assert_eq!(kind("gemini"), Some("gemini"));
        assert_eq!(kind("agy-example"), None);
        let process = |pid, parent, exe: &str| Process {
            pid,
            parent,
            executable: exe.into(),
            identity: Some(crate::process_tree::fixture(pid, pid as u64, exe)),
        };
        let tree = [process(1, 0, "powershell.exe"), process(2, 1, "agy.exe")];
        assert_eq!(select_descendant(1, &tree).unwrap().agent, "agy");
    }
    #[test]
    fn windows_tree_selection_excludes_unrelated_and_ambiguous_processes() {
        let process = |pid, parent, exe: &str| Process {
            pid,
            parent,
            executable: exe.into(),
            identity: Some(crate::process_tree::fixture(pid, pid as u64, exe)),
        };
        let mut tree = vec![
            process(1, 0, "powershell.exe"),
            process(2, 1, "cmd.exe"),
            process(3, 2, "codex.exe"),
            process(4, 99, "claude.exe"),
        ];
        assert_eq!(select_descendant(1, &tree).unwrap().process_id, 3);
        tree.push(process(5, 1, "claude.exe"));
        assert!(select_descendant(1, &tree).is_none());
        assert!(select_descendant(98, &tree).is_none());
        assert!(
            select_descendant(
                1,
                &[
                    process(1, 0, "cmd.exe"),
                    process(2, 3, "codex.exe"),
                    process(3, 2, "cmd.exe")
                ]
            )
            .is_none()
        );
    }

    use proptest::prelude::*;

    proptest! {
        #![proptest_config(crate::property_tests::config())]

        /// Mixed agent kinds nested below an outer agent preserve the outer
        /// detection, regardless of process-table order (e370d5c, fd2afb0).
        #[test]
        fn prop_agent_detection_keeps_outer_agent_for_nested_mixed_kinds(
            root in 20u32..4000,
            outer in prop::sample::select(vec!["sigma", "claude", "agy"]),
            branches in 1u32..7,
            reverse in any::<bool>(),
        ) {
            let process = |pid, parent, executable: &str| Process {
                pid, parent, executable: executable.into(),
                identity: Some(crate::process_tree::fixture(pid, u64::from(pid), executable)),
            };
            let mut table = vec![process(root, 0, "shell.exe"), process(root + 1, root, &format!("{outer}.exe"))];
            for i in 0..branches {
                table.push(process(root + 2 + i, root + 1, "codex.exe"));
            }
            table.push(process(root + 20, root + 19, "codex.exe"));
            if reverse {
                table.reverse();
            }
            let found = select_descendant(root, &table).unwrap();
            prop_assert_eq!(found.agent, outer);
            prop_assert_eq!(found.process_id, root + 1);
        }

        /// A known survivor anchors a detached branch, but a reused PID cannot
        /// bring that branch under the pane's ownership (aba12af).
        #[test]
        fn prop_process_tree_keeps_orphans_only_for_an_unchanged_identity(
            pid in 100u32..5000,
            created in 100u64..5000,
            reused in any::<bool>(),
        ) {
            let root = crate::process_tree::fixture(pid - 2, created - 2, "C:/fixtures/root.exe");
            let old = crate::process_tree::fixture(pid, created, "C:/fixtures/child.exe");
            let new = crate::process_tree::fixture(pid, created + u64::from(reused), "C:/fixtures/child.exe");
            let leaf = crate::process_tree::fixture(pid + 1, created + 2, "C:/fixtures/leaf.exe");
            let known = Survivor { identity: old, executable: "child.exe".into() };
            let table = [
                Process { pid, parent: pid - 1, executable: "child.exe".into(), identity: Some(new) },
                Process { pid: pid + 1, parent: pid, executable: "leaf.exe".into(), identity: Some(leaf) },
            ];
            let got: Vec<_> = tree_from(&root, &[known], &table).unwrap().into_iter().map(|p| p.identity.pid).collect();
            let expected = if reused { Vec::new() } else { vec![pid, pid + 1] };
            prop_assert_eq!(got, expected);
        }
    }

    #[test]
    fn windows_sigma_detection_prefers_parent_over_its_subagents() {
        let process = |pid, parent, executable: &str| Process {
            pid,
            parent,
            executable: executable.into(),
            identity: Some(crate::process_tree::fixture(pid, pid as u64, executable)),
        };
        let tree = [
            process(55868, 66516, "crew.exe"),
            process(32964, 55868, "powershell.exe"),
            process(58192, 32964, "SIGMA.EXE"),
            process(60000, 58192, "sigma.exe"),
            process(60001, 99999, "sigma.exe"),
        ];
        let detected = select_descendant(55868, &tree).unwrap();
        assert_eq!(detected.agent, "sigma");
        assert_eq!(detected.process_id, 58192);
        assert_eq!(detected.executable, "SIGMA.EXE");
        assert_eq!(detected.evidence, "windows-descendant-process");
        assert!(select_descendant(66516, &tree).is_none());
        // A nested agent of another kind (sigma launching codex): the outer agent owns the pane.
        let mixed = [
            process(55868, 66516, "crew.exe"),
            process(58192, 55868, "sigma.exe"),
            process(58200, 58192, "codex.exe"),
        ];
        let detected = select_descendant(55868, &mixed).unwrap();
        assert_eq!(detected.agent, "sigma");
        assert_eq!(detected.process_id, 58192);
    }

    #[test]
    fn nested_agent_of_another_kind_does_not_hide_the_outer_agent() {
        let process = |pid, parent, executable: &str| Process {
            pid,
            parent,
            executable: executable.into(),
            identity: Some(crate::process_tree::fixture(pid, pid as u64, executable)),
        };
        // claude -> cmd -> codex: the outer claude wins.
        let nested = [
            process(1, 0, "pwsh.exe"),
            process(2, 1, "claude.exe"),
            process(3, 2, "cmd.exe"),
            process(4, 3, "codex.exe"),
        ];
        let detected = select_descendant(1, &nested).unwrap();
        assert_eq!(
            (detected.agent.as_str(), detected.process_id),
            ("claude", 2)
        );
        // Same-depth siblings of different kinds stay ambiguous.
        let siblings = [
            process(1, 0, "pwsh.exe"),
            process(2, 1, "claude.exe"),
            process(3, 1, "codex.exe"),
        ];
        assert!(select_descendant(1, &siblings).is_none());
        // A shallower agent that does not own the deeper one stays ambiguous.
        let apart = [
            process(1, 0, "pwsh.exe"),
            process(2, 1, "claude.exe"),
            process(3, 1, "cmd.exe"),
            process(4, 3, "codex.exe"),
        ];
        assert!(select_descendant(1, &apart).is_none());
    }

    #[test]
    fn windows_detection_prefers_the_real_cli_under_a_crewdesk_shim() {
        let process = |pid, parent, executable: &str| Process {
            pid,
            parent,
            executable: executable.into(),
            identity: Some(crate::process_tree::fixture(pid, pid as u64, executable)),
        };
        let tree = [
            process(1, 0, "pwsh.exe"),
            process(2, 1, "claude.exe"),
            process(3, 2, "claude.exe"),
            process(4, 3, "claude.exe"),
        ];
        let shim = |p: &Process| p.pid == 2;
        assert_eq!(
            select_descendant_with(1, &tree, &shim).unwrap().process_id,
            3
        );
        // Without a shim the shallowest process still wins (a CLI over its own children).
        assert_eq!(
            select_descendant_with(1, &tree, &|_| false)
                .unwrap()
                .process_id,
            2
        );
        // A shim whose real CLI is not a same-kind process (node.exe) is still a hint.
        let npm = [
            process(1, 0, "pwsh.exe"),
            process(2, 1, "claude.exe"),
            process(3, 2, "node.exe"),
        ];
        assert_eq!(
            select_descendant_with(1, &npm, &shim).unwrap().process_id,
            2
        );
    }

    #[test]
    fn ownership_requires_birth_path_and_parent_age() {
        let root = crate::process_tree::fixture(10, 100, "C:/owned/root.exe");
        let known = Survivor {
            identity: crate::process_tree::fixture(30, 150, "C:/owned/ping.exe"),
            executable: "ping.exe".into(),
        };
        let process = |pid, parent, born: Option<u64>, path: &str| Process {
            pid,
            parent,
            executable: path.rsplit('/').next().unwrap().into(),
            identity: born.map(|created| crate::process_tree::fixture(pid, created, path)),
        };
        let cases = [
            (vec![process(20, 10, Some(99), "C:/old/daemon.exe")], vec![]),
            (vec![process(30, 4, Some(151), "C:/owned/ping.exe")], vec![]),
            (vec![process(30, 4, Some(150), "C:/other/ping.exe")], vec![]),
            (
                vec![
                    process(10, 1, Some(100), "C:/owned/root.exe"),
                    process(11, 10, Some(110), "C:/owned/cmd.exe"),
                ],
                vec![10, 11],
            ),
            (
                vec![process(50, 50, Some(200), "C:/owned/cycle.exe")],
                vec![],
            ),
            (
                vec![
                    process(30, 99, Some(150), "C:/owned/ping.exe"),
                    process(31, 30, Some(160), "C:/owned/child.exe"),
                ],
                vec![30, 31],
            ),
        ];
        for (table, expected) in cases {
            let found: Vec<_> = tree_from(&root, std::slice::from_ref(&known), &table)
                .unwrap()
                .iter()
                .map(|p| p.identity.pid)
                .collect();
            assert_eq!(found, expected);
        }
        assert!(tree_from(&root, &[], &[process(31, 10, None, "C:/owned/cmd.exe")]).is_none());
    }
}
