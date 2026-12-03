"""Native upgrade smoke. Builds and runs only a uniquely named, isolated installer."""
import argparse
from contextlib import contextmanager
import ctypes
from ctypes import wintypes
import hashlib
from pathlib import Path
import shutil
import subprocess
import sys
import time
import uuid

if sys.platform != "win32" or not __debug__:
    raise SystemExit("Run the native smoke test on Windows without Python optimization.")

kernel = ctypes.WinDLL("kernel32", use_last_error=True)
kernel.CreateFileW.argtypes = (
    wintypes.LPCWSTR, wintypes.DWORD, wintypes.DWORD, ctypes.c_void_p,
    wintypes.DWORD, wintypes.DWORD, wintypes.HANDLE,
)
kernel.CreateFileW.restype = wintypes.HANDLE
kernel.CloseHandle.argtypes = (wintypes.HANDLE,)
user = ctypes.WinDLL("user32", use_last_error=True)
window_callback = ctypes.WINFUNCTYPE(wintypes.BOOL, wintypes.HWND, wintypes.LPARAM)
user.EnumWindows.argtypes = (window_callback, wintypes.LPARAM)
user.EnumChildWindows.argtypes = (wintypes.HWND, window_callback, wintypes.LPARAM)
user.IsWindowVisible.argtypes = (wintypes.HWND,)
user.IsWindowEnabled.argtypes = (wintypes.HWND,)
user.GetWindowTextW.argtypes = (wintypes.HWND, wintypes.LPWSTR, ctypes.c_int)
user.GetClassNameW.argtypes = (wintypes.HWND, wintypes.LPWSTR, ctypes.c_int)
user.GetDlgCtrlID.argtypes = (wintypes.HWND,)
user.GetWindowThreadProcessId.argtypes = (wintypes.HWND, ctypes.POINTER(wintypes.DWORD))
user.SendMessageTimeoutW.argtypes = (
    wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM,
    wintypes.UINT, wintypes.UINT, ctypes.POINTER(ctypes.c_size_t),
)
user.PostMessageW.argtypes = (wintypes.HWND, wintypes.UINT, wintypes.WPARAM, wintypes.LPARAM)

ROOT = Path(__file__).resolve().parent.parent
FIXTURE_NAMES = ("crewdesk.exe", "crewdesk-hub.exe")
TIMEOUT = 20
FIXTURE = r'''
#![windows_subsystem = "windows"]

fn main() -> std::io::Result<()> {
    let mut paths = std::env::args_os().skip(1);
    let ready = std::path::PathBuf::from(paths.next().unwrap());
    let release = std::path::PathBuf::from(paths.next().unwrap());
    std::fs::write(ready, b"ready")?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    while !release.exists() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    Ok(())
}
'''


def wait_for(action, description, seconds=TIMEOUT):
    deadline = time.monotonic() + seconds
    while time.monotonic() < deadline:
        result = action()
        if result:
            return result
        time.sleep(0.05)
    raise RuntimeError(f"Timed out: {description}")


def snapshot(directory):
    return {
        str(path.relative_to(directory)): hashlib.sha256(path.read_bytes()).hexdigest()
        for path in directory.rglob("*")
        if path.is_file()
    }


def build(iscc, work, release, version):
    payload = work / f"payload-{version}"
    payload.mkdir()
    shutil.copyfile(ROOT / "LICENSE", payload / "LICENSE")
    image = (work / "fixture.exe").read_bytes() + version.encode("ascii")
    for name in FIXTURE_NAMES:
        (payload / name).write_bytes(image)
    (payload / "release.txt").write_text(version, encoding="ascii")
    name = f"fixture-setup-{version}"
    subprocess.run([
        str(iscc), "/Q", f"/DCrewDeskVersion={version}", f"/DPayloadDir={payload}",
        f"/DInstallerOutputDir={work}", f"/DInstallerBaseName={name}", str(release),
    ], check=True, timeout=TIMEOUT)
    return work / f"{name}.exe"


def start_setup(setup, work, case, *, silent=True, extra=()):
    args = [str(setup), "/SP-", "/NORESTART", "/TASKS=", f"/LOG={work / (case + '.log')}"]
    if silent:
        args.append("/VERYSILENT")
    return subprocess.Popen(args + list(extra), cwd=work)


def stop_setup(proc):
    if proc.poll() is None:
        # Setup's loader starts a copy in its temporary directory. Only close this
        # process tree, which belongs to the isolated installer started by this test.
        subprocess.run(
            ["taskkill", "/PID", str(proc.pid), "/T", "/F"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=5,
        )
        proc.wait(timeout=5)


@contextmanager
def interactive_setup(setup, work, case):
    proc = start_setup(setup, work, case, silent=False)
    try:
        yield proc
    finally:
        stop_setup(proc)


def await_setup(proc):
    try:
        return proc.wait(timeout=TIMEOUT)
    except subprocess.TimeoutExpired:
        stop_setup(proc)
        raise


def finish_fixture(proc, release):
    release.touch()
    if await_setup(proc):
        raise RuntimeError(f"Fixture exited unsuccessfully: {proc.returncode}")


def start_fixture(path, work, label):
    ready = work / f"{label}.ready"
    release = work / f"{label}.release"
    proc = subprocess.Popen(
        [str(path), str(ready), str(release)], cwd=work,
        creationflags=subprocess.CREATE_NO_WINDOW,
    )
    try:
        wait_for(lambda: ready.is_file() and proc.poll() is None, f"{label} ready")
    except BaseException:
        finish_fixture(proc, release)
        raise
    return proc, release


def controls(hwnd):
    result = []
    window_class = ctypes.create_unicode_buffer(64)
    user.GetClassNameW(hwnd, window_class, len(window_class))

    @window_callback
    def visit(child, _):
        if user.IsWindowVisible(child) and user.IsWindowEnabled(child):
            value = ctypes.create_unicode_buffer(4096)
            sent = ctypes.c_size_t()
            user.SendMessageTimeoutW(
                child, 0x000D, len(value), ctypes.addressof(value), 2, 100, ctypes.byref(sent),
            )
            caption = value.value.replace("&", "").strip()
            if window_class.value == "#32770":
                # Win32 system buttons are localized independently of Setup's language.
                caption = {2: "Cancel", 4: "Retry", 6: "Yes"}.get(user.GetDlgCtrlID(child), caption)
            if caption:
                result.append((child, caption))
        return True

    user.EnumChildWindows(hwnd, visit, 0)
    return result


def setup_windows(product):
    windows = []
    owners = set()

    @window_callback
    def visit(hwnd, _):
        if user.IsWindowVisible(hwnd):
            caption = ctypes.create_unicode_buffer(256)
            pid = wintypes.DWORD()
            user.GetWindowTextW(hwnd, caption, len(caption))
            user.GetWindowThreadProcessId(hwnd, ctypes.byref(pid))
            if product in caption.value:
                owners.add(pid.value)
            windows.append((hwnd, pid.value))
        return True

    user.EnumWindows(visit, 0)
    return [hwnd for hwnd, pid in windows if pid in owners and user.IsWindowEnabled(hwnd)]


def setup_controls(proc, product):
    if proc.poll() is not None:
        raise RuntimeError(f"Setup exited early: {proc.returncode}")
    return [entry for hwnd in setup_windows(product) for entry in controls(hwnd)]


def click(hwnd):
    if not user.PostMessageW(hwnd, 0x00F5, 0, 0):
        raise ctypes.WinError(ctypes.get_last_error())


def navigate(proc, product, action, required):
    last = set()

    def advance():
        nonlocal last
        entries = setup_controls(proc, product)
        active = {title for _, title in entries}
        if active != last:
            print(f"Wizard controls: {sorted(title for title in active if len(title) < 44)!r}",
                  flush=True)
            last = active
        retry = [hwnd for hwnd, title in entries if title == "Retry"]
        if retry:
            text = " ".join(title for _, title in entries)
            if not all(part in text for part in required):
                raise RuntimeError(f"Update dialog is missing expected text: {required!r}")
            return entries
        for hwnd, title in entries:
            if title in ("I accept the agreement", "Next >", "Next", "Install"):
                click(hwnd)
        return None

    entries = wait_for(advance, "update Retry/Cancel dialog")
    return next(hwnd for hwnd, title in entries if title == action)


def finish_wizard(proc, product):
    def finish():
        for hwnd, title in setup_controls(proc, product):
            if title == "Finish":
                click(hwnd)
                return True
        return False

    wait_for(finish, "Finish button")
    if await_setup(proc):
        raise RuntimeError(f"Interactive update failed: {proc.returncode}")


def silent_case(installer, work, directory, case, expected_files):
    before = snapshot(directory)
    code = await_setup(start_setup(installer, work, case))
    log = (work / f"{case}.log").read_text(encoding="utf-8-sig")
    assert code != 0 and "CrewDesk update blocked:" in log, (case, code)
    assert all(name in log for name in expected_files), case
    assert "Starting the installation process" not in log and snapshot(directory) == before, case
    print(f"PASS {case}: exit {code}, files unchanged", flush=True)


def verify_install(installer, work, directory, case, version):
    code = await_setup(start_setup(installer, work, case))
    assert code == 0, (case, code)
    assert (directory / "release.txt").read_text(encoding="ascii") == version, case
    print(f"PASS {case}: installed {version}", flush=True)


def main(iscc, *, interactive):
    label = "CrewDeskUpdateQA-" + uuid.uuid4().hex[:10]
    work = ROOT / "target" / "terminal-qa" / "installer-smoke" / label
    work.mkdir(parents=True)
    directory = work / "installed"
    release = work / "isolated.iss"
    source = (ROOT / "installer/crewdesk/crewdesk.iss").read_text(encoding="utf-8-sig")
    for original, isolated in [
        (r"{localappdata}\Programs\CrewDesk", str(directory)),
        ("urtiger101-tw.CrewDesk", label),
        ("AppName=CrewDesk", f"AppName={label}"),
        (r"{userprograms}\CrewDesk\CrewDesk", rf"{{userprograms}}\{label}\{label}"),
        ('ValueName: "CrewDesk"', f'ValueName: "{label}"'),
    ]:
        assert original in source
        source = source.replace(original, isolated)
    assert "urtiger101-tw.CrewDesk" not in source
    release.write_text(source, encoding="utf-8-sig")
    (work / "fixture.rs").write_text(FIXTURE, encoding="utf-8")
    subprocess.run([
        "rustc", "+1.96.1-x86_64-pc-windows-msvc", "--edition", "2024",
        str(work / "fixture.rs"), "-o", str(work / "fixture.exe"),
    ], check=True, timeout=TIMEOUT)
    first = build(iscc, work, release, "1.0.0")
    update = build(iscc, work, release, "1.0.1")
    print(f"Isolated artifacts: {work}", flush=True)

    # Create a portable-style unregistered directory and retain its unknown data as a backup.
    directory.mkdir()
    portable_file = directory / "unknown-user-file.txt"
    portable_file.write_text("keep", encoding="ascii")
    silent_case(first, work, directory, "unregistered", ["no registered CrewDesk installation"])
    backup = work / "backup"
    if interactive:
        with interactive_setup(first, work, "interactive-portable-retry") as proc:
            retry = navigate(proc, label, "Retry", ("portable or local CrewDesk copy", "backup"))
            directory.rename(backup)
            click(retry)
            finish_wizard(proc, label)
        print("PASS interactive-portable-retry", flush=True)
    else:
        directory.rename(backup)
        verify_install(first, work, directory, "fresh-install", "1.0.0")
    assert (backup / portable_file.name).read_text(encoding="ascii") == "keep"

    for case, targets in (
        ("gui-only", FIXTURE_NAMES[:1]), ("hub-only", FIXTURE_NAMES[1:]),
        ("both-running", FIXTURE_NAMES),
    ):
        running = []
        try:
            for name in targets:
                running.append(start_fixture(directory / name, work, f"{case}-{name}"))
            silent_case(update, work, directory, case, targets)
            assert all(proc.poll() is None for proc, _ in running)
        finally:
            for proc, stop in running:
                finish_fixture(proc, stop)

    handle = kernel.CreateFileW(str(directory / FIXTURE_NAMES[0]), 0x80000000, 1, None, 3, 0, None)
    if handle == ctypes.c_void_p(-1).value:
        raise ctypes.WinError(ctypes.get_last_error())
    try:
        silent_case(update, work, directory, "locked-file", [FIXTURE_NAMES[0]])
    finally:
        kernel.CloseHandle(handle)

    if interactive:
        before = snapshot(directory)
        gui, stop = start_fixture(directory / FIXTURE_NAMES[0], work, "interactive-cancel-fixture")
        try:
            with interactive_setup(update, work, "interactive-cancel") as proc:
                cancel = navigate(
                    proc, label, "Cancel", ("cannot replace", FIXTURE_NAMES[0], "doctor --json", "server stop")
                )
                click(cancel)
                final_cancel = wait_for(
                    lambda: next((hwnd for hwnd, title in setup_controls(proc, label)
                                  if title == "Cancel"), None),
                    "preparing page Cancel",
                )
                click(final_cancel)
                assert await_setup(proc) != 0
            assert gui.poll() is None and snapshot(directory) == before
            print("PASS interactive-cancel", flush=True)
        finally:
            finish_fixture(gui, stop)

        hub, stop = start_fixture(directory / FIXTURE_NAMES[1], work, "interactive-retry-fixture")
        with interactive_setup(update, work, "interactive-retry") as proc:
            try:
                retry = navigate(proc, label, "Retry", ("cannot replace", FIXTURE_NAMES[1]))
                assert hub.poll() is None and snapshot(directory) == before
            finally:
                finish_fixture(hub, stop)
            click(retry)
            finish_wizard(proc, label)
        assert (directory / "release.txt").read_text(encoding="ascii") == "1.0.1"
        print("PASS interactive-retry after fixture exit", flush=True)

    elsewhere = work / "elsewhere"
    elsewhere.mkdir()
    same_name = elsewhere / FIXTURE_NAMES[0]
    shutil.copyfile(work / "fixture.exe", same_name)
    running, stop = start_fixture(same_name, work, "outside-target")
    try:
        verify_install(update, work, directory, "outside-target-running", "1.0.1")
        assert running.poll() is None
    finally:
        finish_fixture(running, stop)

    residual = directory / "added-after-install.txt"
    residual.write_text("preserve after uninstall", encoding="ascii")
    uninstaller = next(directory.glob("unins*.exe"))
    subprocess.run(
        [str(uninstaller), "/VERYSILENT", "/SUPPRESSMSGBOXES", "/NORESTART"],
        check=True, timeout=TIMEOUT,
    )
    assert residual.read_text(encoding="ascii") == "preserve after uninstall"
    assert not (directory / "release.txt").exists()
    leftovers = work / "uninstall-leftovers"
    directory.rename(leftovers)
    backup.rename(directory)
    assert (leftovers / residual.name).read_text(encoding="ascii") == "preserve after uninstall"
    assert (directory / portable_file.name).read_text(encoding="ascii") == "keep"
    print("PASS isolated uninstall and rollback preserves both folders", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--iscc", required=True, type=Path)
    parser.add_argument("--interactive", action="store_true")
    opts = parser.parse_args()
    main(opts.iscc.resolve(strict=True), interactive=opts.interactive)
