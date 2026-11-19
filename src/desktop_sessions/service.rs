//! `SessionService`: scan scheduling, listing cache and snapshots.
use super::*;

pub struct SessionService {
    pub(super) config: SessionConfig,
    pub(super) codex_titles: HashMap<String, String>,
    pub(super) resolver: Box<dyn NativeResolver>,
    pub(super) scans: Vec<SourceScan>,
    pub(super) entries: Vec<Entry>,
    pub(super) seen: HashMap<SessionKey, u64>,
    pub(super) availability: HashMap<SessionKey, Option<SafeReason>>,
    pub(super) owners: HashMap<SessionKey, Owner>,
    pub(super) files: HashMap<(usize, PathBuf), CachedFile>,
    pub(super) listings: HashMap<usize, CachedListing>,
    /// Sources whose visit in this generation failed transiently (cancelled, stale,
    /// unreadable or out of budget); their unseen rows are retained.
    pub(super) transient: HashSet<(usize, PathBuf)>,
    pub(super) generation: u64,
    pub(super) next_source: usize,
    pub(super) last_tick: Option<u64>,
    pub(super) last_completed: Option<u64>,
    pub(super) scanning: bool,
    pub(super) partial: bool,
    pub(super) diagnostics: Vec<SafeDiagnostic>,
    pub(super) previous: Vec<SessionRow>,
}
impl SessionService {
    /// Inert: even filesystem/native installation discovery is delayed.
    pub fn new(config: SessionConfig) -> Self {
        Self::with_resolver(config, Box::new(InstalledNativeResolver::default()))
    }
    pub fn with_resolver(config: SessionConfig, resolver: Box<dyn NativeResolver>) -> Self {
        Self {
            config,
            codex_titles: HashMap::new(),
            resolver,
            scans: Vec::new(),
            entries: Vec::new(),
            seen: HashMap::new(),
            availability: HashMap::new(),
            owners: HashMap::new(),
            files: HashMap::new(),
            listings: HashMap::new(),
            transient: HashSet::new(),
            generation: 0,
            next_source: 0,
            last_tick: None,
            last_completed: None,
            scanning: false,
            partial: false,
            diagnostics: Vec::new(),
            previous: Vec::new(),
        }
    }
    fn record(&mut self, reason: SafeReason) {
        self.partial = true;
        if let Some(item) = self.diagnostics.iter_mut().find(|d| d.reason == reason) {
            item.count = item.count.saturating_add(1);
        } else {
            self.diagnostics.push(SafeDiagnostic { reason, count: 1 });
        }
    }
    pub fn snapshot(&self, privacy: bool) -> SessionSnapshot {
        let rows = self
            .entries
            .iter()
            .take(MAX_ROWS)
            .map(|entry| {
                let id = opaque_key(entry);
                let title = self
                    .owners
                    .get(&entry.key)
                    .filter(|_| entry.agent == Agent::Codex)
                    .and_then(|owner| filename_id(entry.agent, &owner.path))
                    .and_then(|id| self.codex_titles.get(&id))
                    .filter(|title| title.as_str() != core::GENERIC_TITLE)
                    .unwrap_or(&entry.title);
                SessionRow {
                    stale: self.seen.get(&entry.key) != Some(&self.generation),
                    id,
                    generic_title: privacy || title == core::GENERIC_TITLE,
                    title: if privacy {
                        core::GENERIC_TITLE.into()
                    } else {
                        title.clone()
                    },
                    agent: agent_label(entry.agent).into(),
                    project: if privacy {
                        "Project".into()
                    } else {
                        core::safe_title(
                            entry
                                .cwd
                                .as_ref()
                                .and_then(|p| p.file_name())
                                .and_then(|n| n.to_str()),
                            false,
                        )
                    },
                    activity: entry.activity.clone().unwrap_or_default(),
                    activity_at: entry.activity_epoch_ms(),
                    activity_source: if entry.activity.is_none() {
                        ActivitySource::Unknown
                    } else if entry.agent == Agent::OpenCode {
                        ActivitySource::StoreUpdated
                    } else {
                        ActivitySource::RecordTimestamp
                    },
                    message_count: entry.message_count,
                    resume_unavailable: self.availability.get(&entry.key).copied().flatten(),
                }
            })
            .collect();
        let sources = self
            .config
            .roots
            .iter()
            .enumerate()
            .map(|(i, root)| SourceStatus {
                agent: agent_label(root.agent).into(),
                profile: profile_label(root.profile),
                partial: self.scans.get(i).is_none_or(|s| s.partial || !s.done),
                reason: self.scans.get(i).and_then(|s| s.reason),
            })
            .collect();
        SessionSnapshot {
            generation: self.generation,
            rows,
            sources,
            partial: self.partial || self.scanning,
            scanning: self.scanning,
            diagnostics: self.diagnostics.clone(),
            ..Default::default()
        }
    }
    /// Serialized mutable access coalesces refresh triggers. Each source gets at
    /// most 64 discovery records before rotation; candidate parsing also rotates.
    /// A source whose `(len, modified)` is unchanged is re-applied from cache and
    /// spends no parse budget.
    /// The deadline is cooperative, not a claim about arbitrary OS I/O latency.
    pub fn refresh(
        &mut self,
        request: RefreshRequest,
        clock: &dyn Clock,
        cancel: &dyn Cancel,
    ) -> SessionSnapshot {
        let now = clock.now_ms();
        let due = request.force
            || if self.scanning {
                self.last_tick
                    .is_none_or(|last| now.saturating_sub(last) >= BURST_MS)
            } else {
                self.last_completed
                    .is_none_or(|last| now.saturating_sub(last) >= POLL_MS)
            };
        if due {
            self.last_tick = Some(now);
            if !self.scanning {
                // Names only enrich verified rollout entries. Explicit source roots
                // never implicitly read a sibling index or the user's real home.
                self.codex_titles.clear();
                if let Some(path) = self.config.codex_titles_path.as_ref()
                    && discovery::approved_local(path)
                    && let Ok(bytes) = bounded_tail(path, MAX_BYTES)
                {
                    // The index is append-only: read its newest lines first and keep
                    // the first name seen per id, so the latest rename wins even when
                    // the deadline stops the loop early.
                    let lines = bytes
                        .split(|b| *b == b'\n')
                        .rev()
                        .filter(|line| !line.is_empty())
                        .take(MAX_RECORDS);
                    for line in lines {
                        if cancel.cancelled() || clock.now_ms() >= now.saturating_add(TICK_MS) {
                            break;
                        }
                        if line.len() <= LINE_LIMIT
                            && let Ok(record) = serde_json::from_slice::<CodexTitleRecord>(line)
                            && core::valid_id(Agent::Codex, &record.id)
                        {
                            self.codex_titles.entry(record.id).or_insert_with(|| {
                                core::safe_title(Some(&record.thread_name), false)
                            });
                        }
                    }
                }
                self.generation = self.generation.saturating_add(1);
                self.partial = false;
                self.diagnostics.clear();
                self.scans.clear();
                self.transient.clear();
                for (i, root) in self.config.roots.iter().enumerate() {
                    // A walk that starts from a cached listing owns it until completion.
                    let cached = self.listings.remove(&i).filter(|l| !l.dirs.is_empty());
                    if !discovery::approved_local(&root.path) {
                        self.scans.push(SourceScan {
                            done: true,
                            partial: true,
                            incomplete: true,
                            reason: Some(if root.path.exists() {
                                SafeReason::Denied
                            } else {
                                SafeReason::Unavailable
                            }),
                            ..SourceScan::idle()
                        });
                    } else if root.path.is_file() {
                        self.scans.push(SourceScan {
                            pending: VecDeque::from([root.path.clone()]),
                            ..SourceScan::idle()
                        });
                    } else if let Some(listing) = cached {
                        self.scans.push(SourceScan {
                            checking: Some(ListingCheck { listing, next: 0 }),
                            ..SourceScan::idle()
                        });
                    } else {
                        self.scans.push(SourceScan::walk(&root.path));
                    }
                }
                let unavailable: Vec<_> = self.scans.iter().filter_map(|s| s.reason).collect();
                for reason in unavailable {
                    self.record(reason);
                }
                self.scanning = true;
            }
            let tick_deadline = now.saturating_add(TICK_MS);
            let mut parses = 0;
            for _ in 0..MAX_STEPS {
                if parses >= MAX_FILES || self.scans.is_empty() || self.scans.iter().all(|s| s.done)
                {
                    break;
                }
                if clock.now_ms() >= tick_deadline {
                    break;
                }
                if cancel.cancelled() {
                    self.record(Diagnostic::Cancelled.into());
                    break;
                }
                let index = self.next_source % self.scans.len();
                self.next_source = (index + 1) % self.scans.len();
                if self.scans[index].done {
                    continue;
                }
                if let Some(check) = self.scans[index].checking.as_mut() {
                    match check_listing(check, tick_deadline, clock) {
                        ListingState::Pending => continue,
                        ListingState::Unchanged => {
                            let scan = &mut self.scans[index];
                            if let Some(check) = scan.checking.take() {
                                scan.pending = check.listing.files.iter().cloned().collect();
                                scan.reused = Some(check.listing);
                            }
                        }
                        ListingState::Changed => {
                            let root = self.config.roots[index].path.clone();
                            self.scans[index] = SourceScan::walk(&root);
                        }
                    }
                }
                if self.scans[index].pending.is_empty()
                    && let Some(cursor) = self.scans[index].cursor.as_mut()
                {
                    let mut quantum = Budget {
                        bytes_left: MAX_BYTES,
                        records_left: 64,
                        line_limit: LINE_LIMIT,
                        deadline_ms: tick_deadline,
                        clock,
                        cancel,
                    };
                    let page = cursor.next_page(&mut quantum, 1);
                    for reason in page.diagnostics {
                        // Quantum exhaustion is normal continuation, not a source failure.
                        if reason != Diagnostic::Budget || !page.has_more {
                            self.scans[index].partial = true;
                            self.scans[index].incomplete = true;
                            self.scans[index].uncacheable = true;
                            self.scans[index].reason = Some(reason.into());
                            self.record(reason.into());
                        }
                    }
                    if page.completeness == Completeness::Partial && !page.has_more {
                        self.partial = true;
                        self.scans[index].partial = true;
                        self.scans[index].incomplete = true;
                        self.scans[index].uncacheable = true;
                    }
                    let candidate_paths: Vec<PathBuf> = page
                        .candidates
                        .into_iter()
                        .map(|c| c.path().to_owned())
                        .collect();
                    let scan = &mut self.scans[index];
                    if !scan.uncacheable {
                        if scan.discovered_files.len() + candidate_paths.len() > MAX_LISTING_FILES {
                            scan.uncacheable = true;
                            scan.discovered_files = Vec::new();
                        } else {
                            scan.discovered_files
                                .extend(candidate_paths.iter().cloned());
                        }
                    }
                    scan.pending.extend(candidate_paths);
                    if !page.has_more
                        && let Some(cursor) = scan.cursor.take()
                    {
                        match cursor.into_visited_dirs() {
                            Some(dirs) => scan.discovered_dirs = dirs,
                            None => scan.uncacheable = true,
                        }
                    }
                }
                if let Some(path) = self.scans[index].pending.pop_front() {
                    let mut file_budget = Budget {
                        bytes_left: MAX_BYTES,
                        records_left: MAX_RECORDS,
                        line_limit: LINE_LIMIT,
                        deadline_ms: tick_deadline,
                        clock,
                        cancel,
                    };
                    let key = (index, path.clone());
                    if self.visit(index, path.clone(), &mut file_budget, clock) {
                        parses += 1;
                        // Retry a deadline-cut parse once with a fresh tick; a file
                        // that always outlasts a tick must not stall the generation.
                        if clock.now_ms() >= tick_deadline
                            && !self.files.contains_key(&key)
                            && self.scans[index].retried.insert(path.clone())
                        {
                            self.scans[index].pending.push_front(path);
                        }
                    }
                }
                let scan = &mut self.scans[index];
                scan.done =
                    scan.cursor.is_none() && scan.pending.is_empty() && scan.checking.is_none();
            }
            if self.scans.iter().all(|s| s.done) {
                // Only a complete walk may remove unseen entries. An incomplete walk,
                // or a transient failure of the owning file, retains them with
                // stale=true, and activation rechecks the source. A per-file
                // diagnostic elsewhere in the source does not block pruning.
                self.entries.retain(|e| {
                    self.seen.get(&e.key) == Some(&self.generation)
                        || self.owners.get(&e.key).is_none_or(|o| {
                            self.scans[o.source].incomplete
                                || self.transient.contains(&(o.source, o.path.clone()))
                        })
                });
                self.prune();
                // Cache only paths that the last complete generation still reached.
                self.files
                    .retain(|_, cached| cached.visited == self.generation);
                // Cache a listing only from a traversal that saw the whole tree: a walk
                // stopped by the depth limit, an unreadable directory or a discovery
                // diagnostic must re-walk. A malformed session file makes the source
                // partial but says nothing about the tree, so it does not block caching.
                for (index, scan) in self.scans.iter_mut().enumerate() {
                    let listing = match scan.reused.take() {
                        Some(listing) => Some(listing),
                        None if !scan.uncacheable && !scan.discovered_dirs.is_empty() => {
                            Some(CachedListing {
                                dirs: std::mem::take(&mut scan.discovered_dirs),
                                files: std::mem::take(&mut scan.discovered_files),
                            })
                        }
                        None => None,
                    };
                    match listing {
                        Some(listing) => self.listings.insert(index, listing),
                        None => self.listings.remove(&index),
                    };
                }
                self.scanning = false;
                self.last_completed = Some(now);
            }
        }
        let mut snapshot = self.snapshot(request.privacy);
        snapshot.changed_ids = snapshot
            .rows
            .iter()
            .filter(|row| self.previous.iter().find(|old| old.id == row.id) != Some(*row))
            .map(|r| r.id.clone())
            .collect();
        snapshot.removed_ids = self
            .previous
            .iter()
            .filter(|old| !snapshot.rows.iter().any(|row| row.id == old.id))
            .map(|r| r.id.clone())
            .collect();
        self.previous = snapshot.rows.clone();
        snapshot
    }
    pub fn prepare_resume(
        &self,
        key: &str,
        clock: &dyn Clock,
        cancel: &dyn Cancel,
    ) -> Result<NativeResumePlan, SafeReason> {
        if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(SafeReason::Stale);
        }
        let entry = self
            .entries
            .iter()
            .find(|entry| opaque_key(entry) == key)
            .ok_or(SafeReason::Stale)?;
        let native = self.resolver.resolve(entry.agent, entry.profile)?;
        let mut budget = Budget {
            bytes_left: MAX_BYTES,
            records_left: MAX_RECORDS,
            line_limit: LINE_LIMIT,
            deadline_ms: clock.now_ms().saturating_add(TICK_MS),
            clock,
            cancel,
        };
        let spec = core::prepare_resume(
            entry,
            &core::ResumeEvidence {
                source_unchanged: true,
                installed_profile: native.profile,
                native_executable_verified: true,
            },
            &mut budget,
        )
        .map_err(SafeReason::from)?;
        Ok(NativeResumePlan {
            program: native.program,
            args: spec.args,
            cwd: spec.cwd,
        })
    }
}

impl SessionService {
    /// Records one source-level diagnostic exactly as a fresh parse does.
    fn report(&mut self, index: usize, reason: Diagnostic) {
        self.scans[index].partial = true;
        self.scans[index].reason = Some(reason.into());
        self.record(reason.into());
    }

    /// Visits one discovered source. Returns true only when the parser actually ran.
    fn visit(
        &mut self,
        index: usize,
        path: PathBuf,
        budget: &mut Budget<'_>,
        clock: &dyn Clock,
    ) -> bool {
        let key = (index, path);
        let identity = std::fs::metadata(&key.1)
            .ok()
            .and_then(|m| m.modified().ok().map(|t| (m.len(), t)));
        if let Some(identity) = identity
            && self.reuse(&key, identity)
        {
            return false;
        }
        self.files.remove(&key);
        // A budget cut is a property of the file only when this visit started with a
        // whole tick budget and ended before the deadline; otherwise it depends on
        // what earlier sources in the same tick consumed.
        let full_tick = budget.bytes_left >= MAX_BYTES;
        let parsed = parse_source(&self.config.roots[index], &key.1, budget, clock);
        let full_tick = full_tick && clock.now_ms() < budget.deadline_ms;
        for reason in &parsed.errors {
            self.report(index, *reason);
        }
        if parsed.errors.iter().any(transient_failure) {
            self.transient.insert(key.clone());
        }
        if let Some((len, modified)) = identity
            && parsed.reusable
            && cacheable(&parsed.errors, len, full_tick)
            && self.files.len() < MAX_CACHED_FILES
        {
            let cached = CachedFile {
                len,
                modified,
                entries: parsed.entries.clone(),
                diagnostics: parsed.errors.clone(),
                visited: self.generation,
            };
            self.files.insert(key.clone(), cached);
        }
        self.apply_entries(index, &key.1, parsed.entries);
        true
    }

    /// Re-applies an unchanged source's cached result through the same bookkeeping
    /// as a fresh parse. Returns false when the caller must parse the source.
    fn reuse(&mut self, key: &(usize, PathBuf), identity: (u64, SystemTime)) -> bool {
        let (entries, diagnostics) = {
            let Some(cached) = self.files.get(key) else {
                return false;
            };
            if (cached.len, cached.modified) != identity {
                return false;
            }
            (cached.entries.clone(), cached.diagnostics.clone())
        };
        if diagnostics.iter().any(transient_failure) {
            self.transient.insert(key.clone());
        }
        for reason in diagnostics {
            self.report(key.0, reason);
        }
        if entries.is_empty() {
            if let Some(cached) = self.files.get_mut(key) {
                cached.visited = self.generation;
            }
            return true;
        }
        let all_present_and_owned = entries.iter().all(|e| {
            self.owners
                .get(&e.key)
                .is_some_and(|owner| owner.source == key.0 && owner.path == key.1)
                && self.entries.iter().any(|existing| existing.key == e.key)
        });
        if all_present_and_owned {
            for entry in &entries {
                self.availability.insert(entry.key, availability_for(entry));
                self.seen.insert(entry.key, self.generation);
            }
            self.settle();
        } else {
            self.apply_entries(key.0, &key.1, entries);
        }
        if let Some(cached) = self.files.get_mut(key) {
            cached.visited = self.generation;
        }
        true
    }

    /// Applies a freshly parsed source: a same-key row is replaced, then rows are re-sorted.
    fn apply_entries(&mut self, index: usize, path: &Path, entries: Vec<Entry>) {
        for entry in entries {
            let key = entry.key;
            if let Some(old) = self.entries.iter().position(|e| e.key == key) {
                self.entries.remove(old);
            }
            self.availability.insert(key, availability_for(&entry));
            self.owners.insert(
                key,
                Owner {
                    source: index,
                    path: path.to_owned(),
                },
            );
            self.seen.insert(key, self.generation);
            self.entries.push(entry);
        }
        core::sort_entries(&mut self.entries);
        self.settle();
    }

    /// Keeps at most MAX_ROWS current and MAX_ROWS stale rows in sorted order.
    /// Rows are sorted whenever they change, so a trim needs no re-sort.
    fn settle(&mut self) {
        if self.entries.len() <= MAX_ROWS {
            return;
        }
        // Keep the new generation's top rows separately from stale display rows:
        // a deleted recent row must not evict an older valid candidate before final
        // removal can run.
        let mut current = 0;
        let mut stale = 0;
        self.entries.retain(|entry| {
            let count = if self.seen.get(&entry.key) == Some(&self.generation) {
                &mut current
            } else {
                &mut stale
            };
            *count += 1;
            *count <= MAX_ROWS
        });
        if current > MAX_ROWS {
            self.record(SafeReason::Budget);
        }
        self.prune();
    }

    /// Side tables never outlive their entries.
    fn prune(&mut self) {
        let live: HashSet<SessionKey> = self.entries.iter().map(|e| e.key).collect();
        self.seen.retain(|key, _| live.contains(key));
        self.availability.retain(|key, _| live.contains(key));
        self.owners.retain(|key, _| live.contains(key));
    }
}
