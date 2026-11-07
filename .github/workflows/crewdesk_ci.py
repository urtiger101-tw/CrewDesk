#!/usr/bin/env python3
"""Trusted CrewDesk checks on disposable GitHub-hosted Windows/Linux runners only.

Windows CI has no original Crew daemon. Its guard requires the original namespace
to stay absent; it never connects, serves, starts, stops, or runs an original CLI.
Local engineering must use scripts/crewdesk_guarded_checks.ps1 instead.
"""
import argparse
import ctypes
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib
import uuid


def known_folder(identifier):
    """Read authoritative Windows KnownFolder paths without creating them."""
    folder_id = (ctypes.c_ubyte * 16).from_buffer_copy(uuid.UUID(identifier).bytes_le)
    value = ctypes.c_wchar_p()
    shell = ctypes.windll.shell32
    shell.SHGetKnownFolderPath.argtypes = [ctypes.c_void_p, ctypes.c_uint32,
                                         ctypes.c_void_p, ctypes.POINTER(ctypes.c_wchar_p)]
    shell.SHGetKnownFolderPath.restype = ctypes.c_long
    result = shell.SHGetKnownFolderPath(ctypes.byref(folder_id), 0x4000, None,
                                      ctypes.byref(value))  # KF_FLAG_DONT_VERIFY
    if result != 0 or not value.value:
        raise OSError("Windows KnownFolder is unavailable")
    try:
        return Path(value.value).resolve(strict=True)
    finally:
        ctypes.windll.ole32.CoTaskMemFree.argtypes = [ctypes.c_void_p]
        ctypes.windll.ole32.CoTaskMemFree.restype = None
        ctypes.windll.ole32.CoTaskMemFree(ctypes.cast(value, ctypes.c_void_p))


def observe_absence(protected):
    """Read only metadata and pipe names; never open a pipe or protected data."""
    observation = {"at": datetime.now(timezone.utc).isoformat(),
                   "present_roots": [], "original_pipes": [], "errors": []}
    for path in protected:
        try:
            path.lstat()
        except FileNotFoundError:
            continue
        except OSError:
            observation["errors"].append("protected-root-metadata-unreadable")
        else:
            observation["present_roots"].append(str(path))
    try:
        observation["original_pipes"] = sorted(
            name for name in os.listdir(r"\\.\pipe")
            if name.lower().startswith("crew-") and name.lower().endswith(".sock"))
    except OSError:
        observation["errors"].append("pipe-directory-unreadable")
    observation["status"] = "FAIL" if any(observation[key] for key in
        ("present_roots", "original_pipes", "errors")) else "PASS"
    return observation


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--target", required=True, choices=(
        "x86_64-unknown-linux-gnu", "x86_64-pc-windows-msvc"))
    args = parser.parse_args()
    root = Path(__file__).resolve().parents[2]
    logs = root / "ci-logs"
    logs.mkdir(exist_ok=False)
    receipt = {"schema": 1, "status": "NOT_RUN", "source_sha": os.environ.get("GITHUB_SHA"),
               "target": args.target, "guardian": "ephemeral-original-absence",
               "commands": [], "limitations": [
                   "No live original daemon identity exists on the disposable runner.",
                   "Absence snapshots detect a change, not its cause or transient activity.",
                   "No GUI/IME/installer/WSL or installed-agent acceptance is implied.",
                   "Timeout kills only the owned direct command; descendants may survive until host disposal."]}
    receipt_path = logs / "receipt.json"
    receipt_path.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    if (os.environ.get("GITHUB_ACTIONS") != "true"
            or os.environ.get("RUNNER_ENVIRONMENT") != "github-hosted"
            or os.environ.get("GITHUB_EVENT_NAME") != "workflow_dispatch"
            or os.environ.get("GITHUB_REPOSITORY") != "urtiger101-tw/CrewDesk"
            or Path(os.environ["GITHUB_WORKSPACE"]).resolve() != root):
        raise ValueError("Only the private CrewDesk manual workflow on disposable hosted runners is supported")
    event = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))
    if (event["repository"]["private"] is not True
            or event.get("inputs", {}).get("allow_hosted_minutes") not in (True, "true")):
        raise ValueError("CrewDesk CI requires a private repository and explicit hosted-minutes authorization")
    windows = os.name == "nt"
    expected_os = "Windows" if windows else "Linux"
    if (os.environ.get("RUNNER_OS") != expected_os
            or args.target != ("x86_64-pc-windows-msvc" if windows else "x86_64-unknown-linux-gnu")):
        raise ValueError("Runner OS and native target must match")
    toolchain = tomllib.loads((root / "rust-toolchain.toml").read_text(encoding="utf-8"))
    if toolchain["toolchain"]["channel"] != "1.96.1":
        raise ValueError("CrewDesk CI requires the approved Rust 1.96.1 toolchain")
    cargo = shutil.which("cargo")
    if cargo is None:
        raise ValueError("Cargo is unavailable")
    private = Path(tempfile.mkdtemp(prefix="crewdesk-ci-", dir=os.environ["RUNNER_TEMP"])).resolve()
    target = private / "target"
    package_bin = target / "debug"
    child = {key: value for key, value in os.environ.items()
             if not any(key.upper() == prefix or key.upper().startswith(prefix + "_")
                        for prefix in ("CREW", "CREWDESK", "TMUXLIKE"))}
    for name in ("home", "roaming", "local", "plugins", "tmp", "xdg-config", "xdg-data",
                 "xdg-cache", "codex", "claude", "opencode"):
        (private / name).mkdir()
    user = os.environ.get("USER") or os.environ.get("USERNAME") or "default"
    guard_user = "".join(c if c.isascii() and (c.isalnum() or c in "-_") else "_"
                         for c in user)[:96]
    child.update({
        "CREWDESK_HOME": str(private / "home"),
        "CREWDESK_SOCKET": "crewdesk-ci-" + uuid.uuid4().hex + ".sock",
        "CREWDESK_CONFIG": str(private / "config.toml"),
        "CREWDESK_STATE": str(private / "state.json"),
        "CREWDESK_PLUGIN_HOME": str(private / "plugins"),
        "CREWDESK_INBOX_STORE": str(private / "inbox.json"),
        "CREWDESK_MACHINES": str(private / "machines.json"),
        "CREWDESK_LOG": str(private / "crewdesk.log"),
        "CREWDESK_TEST_PACKAGE_BIN": str(package_bin),
        "CREWDESK_SESSION_ROOTS": "[]", "CREWDESK_NATIVE_NPM_BINS": "[]",
        "CREW_SOCKET": "crewdesk-guard-" + guard_user + ".sock",
        "HOME": str(private / "home"), "APPDATA": str(private / "roaming"),
        "LOCALAPPDATA": str(private / "local"), "TMP": str(private / "tmp"),
        "TEMP": str(private / "tmp"), "TMPDIR": str(private / "tmp"),
        "XDG_CONFIG_HOME": str(private / "xdg-config"), "XDG_DATA_HOME": str(private / "xdg-data"),
        "XDG_CACHE_HOME": str(private / "xdg-cache"), "CODEX_HOME": str(private / "codex"),
        "CLAUDE_CONFIG_DIR": str(private / "claude"), "OPENCODE_DB": str(private / "opencode"),
        "CARGO_TARGET_DIR": str(target), "PATH": str(package_bin) + os.pathsep + child["PATH"],
        # Keep the disposable runner's installed Rust tools when HOME is private.
        "CARGO_HOME": os.environ.get("CARGO_HOME", str(Path.home() / ".cargo")),
        "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(Path.home() / ".rustup")),
    })
    protected = []
    if windows:
        profile = known_folder("5E6C858F-0E22-4760-9AFE-EA3317B67173")
        if Path(os.environ["USERPROFILE"]).resolve(strict=True) != profile:
            raise ValueError("USERPROFILE must remain the Windows OS profile")
        child["USERPROFILE"] = str(profile)
        protected = [known_folder("3EB685DB-65F9-4CF6-A03A-E3EF65729F3D") / "crew",
                     known_folder("F1B32785-6FBA-4FCF-9D55-7B8E7F157091") / "crew",
                     Path("D:/Crew/target/releases")]
    receipt.update({"private_root": str(private), "protected_roots": [str(p) for p in protected],
                    "guardian": "ephemeral-original-absence" if windows else "N/A: portable Linux runner",
                    "source_files": {str(p.relative_to(root)): hashlib.sha256(p.read_bytes()).hexdigest()
                                     for p in (root / "Cargo.toml", root / "Cargo.lock",
                                               root / ".github/workflows/ci.yml", Path(__file__).resolve())},
                    "status": "RUNNING"})
    commands = [
        ("format", ["fmt", "--all", "--check"]),
        ("clippy", ["clippy", "--locked", "--workspace", "--all-targets", "--", "-D", "warnings"]),
        ("build-debug-all-bins", ["build", "--locked", "--workspace", "--bins"]),
        ("tests", ["test", "--locked", "--workspace", "--no-fail-fast"]),
        ("build-release-all-bins", ["build", "--locked", "--workspace", "--release", "--bins",
                                    "--target", args.target]),
    ]
    for name, arguments in commands:
        item = {"name": name, "argv": [cargo, "+1.96.1", *arguments], "status": "NOT_RUN"}
        receipt["commands"].append(item)
        if windows:
            item["before"] = observe_absence(protected)
        receipt_path.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
        if windows and item["before"]["status"] != "PASS":
            item["status"] = "BLOCKED"
            break
        command_env = dict(child)
        if windows and name == "build-release-all-bins":
            command_env["RUSTFLAGS"] = "-C target-feature=+crt-static"
        try:
            with (logs / (name + ".log")).open("wb") as output:
                result = subprocess.run(item["argv"], cwd=root, env=command_env,
                                        stdout=output, stderr=subprocess.STDOUT, timeout=1800)
            item["exit_code"] = result.returncode
            item["status"] = "PASS" if result.returncode == 0 else "FAIL"
        except subprocess.TimeoutExpired:
            item["status"] = "TIMEOUT"
        except OSError:
            item["status"] = "START_OR_CAPTURE_ERROR"
        finally:
            if windows:
                item["after"] = observe_absence(protected)
                if item["after"]["status"] != "PASS":
                    item["status"] = "GUARDIAN_FAIL"
            receipt_path.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
        if item["status"] != "PASS":
            break
    receipt["status"] = ("PASS" if len(receipt["commands"]) == len(commands)
                         and all(item["status"] == "PASS" for item in receipt["commands"]) else "FAIL")
    receipt_path.write_text(json.dumps(receipt, indent=2) + "\n", encoding="utf-8")
    print(receipt["status"] + ": inspect ci-logs/receipt.json and command logs")
    return 0 if receipt["status"] == "PASS" else 1


if __name__ == "__main__":
    raise SystemExit(main())
