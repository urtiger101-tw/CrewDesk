1. **HIGH — [src/clipboard.rs:184](/D:/CrewDesk/src/clipboard.rs:184) — Invalid clipboard ownership.**  
   **Verified against the Win32 contract; runtime NOT_RUN.** `OpenClipboard(NULL)` followed by `EmptyClipboard()` leaves a NULL owner, which Microsoft documents causes `SetClipboardData()` to fail. A normal OSC 52 copy can therefore erase the previous clipboard without replacing it. Use a valid clipboard-owner HWND, such as a hidden window owned by the clipboard worker. Add a Windows round-trip test. [Microsoft documentation](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-openclipboard).

2. **HIGH — [src/server.rs:1298](/D:/CrewDesk/src/server.rs:1298) — Background panes can modify the global clipboard.**  
   **Verified call path; abuse scenario inferred.** Every pane’s OSC 52 output reaches this function without checking its origin or focus. `osc52=false` disables forwarding but still invokes the Windows clipboard writer. Untrusted output from a hidden or detached pane can consequently clear or replace clipboard content while the user works elsewhere. Carry the originating pane ID, enforce a focused-terminal policy, and provide an application-write opt-out. Windows Terminal has adopted a focus gate for this exact risk. [Microsoft’s merged change](https://github.com/microsoft/terminal/pull/19357).

3. **HIGH — [src/server.rs:1310](/D:/CrewDesk/src/server.rs:1310) — Unbounded clipboard threads and unordered writes.**  
   **Inferred from source; not stress-tested.** Each delivered write spawns another thread, with no queue bound or ordering. An app continuously emitting OSC 52 can accumulate workers while the clipboard is busy; each worker retries for approximately 200 ms. Independent scheduling also permits an older copy to overwrite a newer one. Use one serialized worker with bounded pending work or latest-value coalescing, and report worker-dispatch failures.

4. **HIGH — [src/server.rs:1305](/D:/CrewDesk/src/server.rs:1305) — Clipboard forwarding can block the entire daemon.**  
   **Verified locking/I/O path; blocking scenario inferred.** The pane reader calls this function while holding the shared server mutex at line 645. `write_msg()` synchronously writes and flushes every client connection. A suspended client receiving a near-limit OSC 52 payload can block that write, retaining the mutex and stopping other pane readers and control requests. Dispatch client output through bounded writers outside the server lock.

5. **MEDIUM — [src/desktop_acme/app.rs:426](/D:/CrewDesk/src/desktop_acme/app.rs:426) — Stale application-drag state intercepts later local selection.**  
   **Verified control flow; interaction NOT_RUN.** Start a drag in mode 1002, then hold Shift or disable mouse reporting before releasing. The release takes the early local-selection branch, bypassing `mouse_drag.take()`. A subsequent local drag enters this stale branch, suppressing selection updates; if mode 1002 remains enabled, Shift-drag even sends application motion events. Track the gesture owner from its press and clear application-drag state on every release/cancellation. Add mode-change and Shift-transition regressions.

6. **LOW — [src/desktop_acme/app.rs:454](/D:/CrewDesk/src/desktop_acme/app.rs:454) — Hover deduplication retains a cell from before a drag.**  
   **Inferred from source; interaction NOT_RUN.** In mode 1003, hover cell A, drag to B, release, then move back to A. `mouse_hover` still contains A, so the return motion is dropped even though the application last received B. Reset or update hover tracking during button gestures, and test interleaved hover/drag/release events.

Validation passed on the current sources: Clippy with warnings denied, `desktop_acme` tests **134 passed**, `osc52` **1 passed**, and `copy::` **3 passed**. Live GUI/clipboard and flood/backpressure checks were **NOT_RUN**. Full `cargo test` was not run, as instructed. No files were edited.

BLOCK
