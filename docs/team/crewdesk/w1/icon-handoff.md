# CrewDesk executable icon handoff

`assets/crewdesk/crewdesk.ico` is a deterministic 32×32, 32-bit icon made
from the first-party pixel pattern in `src/desktop_ui.rs::crewdesk_icon`. The
runtime source inspected for this handoff had SHA-256
`7df9ef0c07a63bea15ac96896bd1a5b2e675b8a9efe3470e285ef480cc345d26`.
No fonts or external artwork were used. The packaging SVG is not an input.
Regenerate the icon with `python -X utf8 scripts/crewdesk_icon.py`; its SHA-256
is `54db89c8850eb036663a10baf553736d582115ef240d5a10ed20f8ebbae765f7`.
Update both patterns together if the runtime icon changes.

On a Windows host, a Windows MSVC target with the `desktop` feature requires
the Windows 10/11 SDK resource compiler. `build.rs` selects the highest
installed numeric SDK version under the standard `Windows Kits/10/bin` path,
uses the host-architecture `rc.exe`, and links the generated resource only to
the `crewdesk` binary. The generated resource script declares UTF-8 so paths
containing non-ASCII characters are decoded consistently. A missing SDK,
resource compilation failure, non-Windows
host cross-compilation, or Windows GNU target fails with a diagnostic. Other
targets and builds without `desktop` do not invoke the resource compiler.

The icon structure, all 1,024 RGBA pixels and transparency-mask bits were
checked against the runtime pattern with a Python standard-library parser.
The Windows Cargo build, linked PE resource, and Explorer/Start menu display
were not tested in the source-only worker task and require integration checks.
