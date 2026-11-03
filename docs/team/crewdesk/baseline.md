# CrewDesk baseline evidence

Base a56b20d22ca88ed13ad1c8427b989092502dfa5a, cloned from local Crew main with full history and no hardlinks, before product edits. Source has no new runtime or dependencies. GUI contracts await Claude review.

Extra compatibility run on Rust1.91.1 PASS (not the project-pinned CI baseline): cargo fmt --all -- --check; cargo clippy --all-targets --locked -- -D warnings; cargo test --locked. Receipts target/crewdesk-evidence/baseline-a56b20d/{fmt,clippy,test}.log and result.json. 665 passed,0 failed,4 existing ignored. Original command exits all0. The zero-output initial git status was empty; PowerShell pipeline did not create start-status.txt for an empty stream, so no nonexistent file is claimed as evidence.

All runtime tests ran with unique crewdesk-baseline socket, explicit temporary config/state/HOME/APPDATA/LOCALAPPDATA; inherited CREW/CREWDESK/TMUXLIKE settings were removed in the child command. No use of live crew-eda.sock or APPDATA/crew, no live pane input, no production daemon lifecycle. environment.json records nonsecret paths only. This isolates the unchanged Crew binary before the product namespace split.

This PASS covers the explicit required Rust gates, not the full scripts/validate_local.py release/installer lifecycle matrix. Installer lifecycle for the original Crew branding is NOT_RUN: installing Crew before the namespace split could collide with the protected original installation/state. No hosted minutes used and no complete hosted CI claim. CrewDesk packaging/lifecycle remains W4 with distinct product identifiers.

The actual project pin is Rust1.96.1 (rust-toolchain.toml), already installed on Windows and WSL; no toolchain file/default changed. Required pinned Windows checks and WSL Ubuntu-24.04 portable-core build/tests are running in new baseline-pinned-a56b20d evidence directories. The first Linux1.91 compatibility build passed but tests exited101: tests/pane_autofocus.rs:29 calls python, while Ubuntu exposes python3 only. Preserve this failure. The pinned Linux run adds a private PATH-only python->/usr/bin/python3 symlink, with private HOME/XDG/socket/state/config; no global alias/package or test changes. Inspect actual receipts before claiming pinned PASS.

Dropped-file inventory: dropped-files.md. LICENSE retained byte-for-byte (SHA256 5D9C36D9B962B564630B58ACF79CC9AAC490423CA030F3DEBD64EDC1E1C549AA); no tracked NOTICE existed in the base. Product docs and compiled contract fixtures are retained. Full Git history keeps all original log entries, as explicitly requested; the working tree drops115 copied project relay files only. Origin points exclusively to PRIVATE urtiger101-tw/CrewDesk. Repository creation is authorized; initial push waits gates+nonauthor review.

## Correct pinned baseline (authoritative)

The original project pin1.96.1 is unchanged and installed on both hosts. Windows required fmt/clippy-Dwarnings/cargo test --locked all exit0 at a56b20d:665passed/0failed/4existingignored. Actual receipts target/crewdesk-evidence/baseline-pinned-a56b20d/{result.json,toolchain.txt,fmt.log,clippy.log,test.log}. Product src/Cargo.toml/Cargo.lock/rust-toolchain.toml are byte-unchanged.

WSL Ubuntu-24.04 ext4 /home/steven/crewdesk-ci at a56b20d: cargo build --locked and cargo test --locked both exit0,656passed/0failed/2existingignored. Copies target/crewdesk-evidence/linux-baseline-pinned-a56b20d/{tested-sha.txt,toolchain.txt,checks.tsv,build.log,test.log,environment.txt}. Private PATH python3 alias fixes the proven missing launch dependency without global changes or weakened tests. The first Linux1.91.1 test failure and original build success remain separately under linux-extra-1.91.1-a56b20d. No overwritten/recycled evidence bundle.

The earlier extra1.91 run and correction are explicitly retained above. Only the1.96.1 receipts satisfy the original pinned baseline. Full hosted/release/installer matrix remains NOT_RUN for reasons stated above; no Cargo dependency or product namespace implementation has started before spec review.

## Review148 correction: runtime protection not established

The baseline exit codes/counts remain actual results, but the runner lacked an immediate post-test protected-daemon probe. The09:03:50 observation was before the pinned Windows test (clippy began09:06:52; test.log09:07:22–09:09:31). Review148 reports original daemon absent by09:10:06. Its disappearance overlaps the test window; cause remains UNPROVEN. Neither test PASS nor a before-only CIM check proves live-daemon survival. The earlier broad “no use of live endpoint/user data” wording is not a measured zero-connect/read attestation.

Source audit found the profile-bearing real-PTY test, PID/PPID-only survivor adoption plus raw taskkill/T, conditional build-child guard removal, and KnownFolder/plugin reads not covered by simple environment-home changes. See audits/a56-rust-tests.md and a56-smokes.md. No root-cause reproduction was attempted. W1 safety foundation and guardian are prerequisites to further Windows runtime tests; no test is permitted on crew-eda.sock. Owner restart/reboot invalidates old PID baselines. All post-review work through spec revision is document/source inspection only, apart from explicitly requested peer/worker messages and read-only doctor observations.
