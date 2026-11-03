# CrewDesk dependency and runtime notices handoff

Status: **static inventory and hash verification PASS; release/legal completeness NOT_RUN**. The package is not a declaration that every tree member is linked or that final binaries and redistributables have been audited.

## Evidence and scope

- `Cargo.lock` SHA-256 `6b0c9a0e4ab2b9be33918a10dd3f749fe9ab4dc9b93ebd31010757bf7fccc682` matches `D:/CrewDesk/Cargo.lock` at this handoff. The supplied product metadata SHA-256 `2ff0660c2e768bc2f7c49eb4a0bf286fcbf95fbe1e17bf6efcdf89c00f8876e1` has the same 427 name/version/source identities. This identity check does not prove every feature or edge of older metadata matches the current source.
- Guardian run 26's Windows `normal,build` package tree, `D:/CrewDesk/target/crewdesk-evidence/w1-guardian/runs/w1b-clippy-build-26/command-4.stdout.log`, SHA-256 `16d067e820a14cc92f04a215c3a90b67bddde3e8e85f29954268298acebdec4d`, supplies 229 selected tree members. The feature tree is `command-5.stdout.log`, SHA-256 `70b322956b9638ca40f05090206f6a4e6f1ef6d2bfd0b4c73275700e6aa4d795`. Build dependencies appear in this tree; membership does not prove code is in a delivered binary. The all-platform metadata is retained separately in `docs/design/dependency-license-inventory.json`; `tree_member` distinguishes the captured target closure.
- The pinned stack includes eframe 0.33.3, wgpu 27.0.1, rusqlite 0.41.1 and vendored vt100 0.16.2. The vendor MIT license SHA-256 is `53a04b0a11073f3d0183c31a4b7bdf9a3f68d453adeec136e59e5a9d9a554370`, matching the separately recorded upstream manifest. Bundled libsqlite3-sys 0.39.1's SQLite 3.54.1 amalgamation SHA-256 is `0c657666d819f261cc4007526ad57e1669de9949df7a8ea847aa284a2bf0ee52`; its source includes SQLite copyright disclaimers. SQLite terms and any included third-party code still require final distribution review.
- All selected external crates have at least one sourced notice or license declaration in the generated index. Nineteen crates had no root license/notice in their crate archive; recovered files are tied to each crate's `.cargo_vcs_info.json` commit in `UPSTREAM-SOURCES.txt`. `hexf-parse` has no upstream license file at its pinned commit: its upstream manifest declares CC0-1.0 and the separate CC0 text comes from Creative Commons. The script also includes egui's pinned upstream MIT/Apache licenses for `epaint_default_fonts` in addition to its four font-specific notices. A source-file search does not guarantee every embedded third-party component has been identified.

## Embedded fonts and runtime

The `epaint_default_fonts` crate includes Hack Regular, Noto Emoji, Ubuntu Light and emoji-icon-font. Its included notices cover Hack/Bitstream Vera, OFL, Ubuntu Font Licence and emoji-icon-font MIT. Full source paths and SHA-256 values are in the inventory. Windows system fallback fonts are read at runtime and are not copied into this package.

The candidate runtime was read from `D:/Crew/target/releases/crew-0.6.0-c9b72d3-windows-x64` only. The separately downloaded official `Microsoft.Windows.Console.ConPTY` NuGet package 1.25.260930003 SHA-256 `02b07b349af66d801159bdf9e440d4a1ce78bb951f37fc8609731665afdae7ee` matched its existing runtime manifest. Its nuspec declares MIT and both x64 file hashes matched the candidate:

| File | SHA-256 |
| --- | --- |
| `conpty.dll` | `feeef341d891643c62d30b6b07800bc70f0bc148f44cb8c3bee84aa557ae805a` |
| `OpenConsole.exe` | `3d66b23d0a71bb8eed2b77edc8b9df9bf54ce6c8fb74c863a30e760997f80586` |

The package had no standalone license file; the existing `ConPTY-LICENSE.txt` notice and MIT text, SHA-256 `6dd79008194bf9d74610d66b32fbb312ea2c2984037049dc6d478e3ee7edfff6a`, are retained. NuGet source: `https://api.nuget.org/v3-flatcontainer/microsoft.windows.console.conpty/1.25.260930003/microsoft.windows.console.conpty.1.25.260930003.nupkg`.

## Reproduction and remaining gates

`notices/crewdesk` contains 159 listed notices plus `inventory.json`, all flat regular files. `inventory.json` schema 1 follows `scripts/package_crewdesk.ps1`; it binds the candidate runtime and currently lists **zero extra DLLs**. That empty list is an assumption until the lead examines final PE imports and actual distributed files. Do not package other DLLs without identifying, hashing and adding their notices. The packager's syntactic/hash checks do not establish licensing completeness.

Rebuild into an empty directory using the supplied static evidence; this invokes no Cargo and reads no user session data:

```powershell
python -X utf8 scripts/crewdesk_notice_inventory.py --metadata D:/CrewDesk/target/crewdesk-evidence/w1b-product-metadata.json --lock Cargo.lock --tree D:/CrewDesk/target/crewdesk-evidence/w1-guardian/runs/w1b-clippy-build-26/command-4.stdout.log --source-root . --runtime-dir D:/Crew/target/releases/crew-0.6.0-c9b72d3-windows-x64 --upstream-sources notices/crewdesk/UPSTREAM-SOURCES.txt --notices <empty-output-directory> --report <output-report.json>
```

The final file/hash check verified the flat file set, all notice and runtime hashes, 427/229 counts, and byte-for-byte regeneration after the `epaint_default_fonts` upstream mapping was added. Packaging, actual final binary linkage/embedded assets, final DLL imports, installer and legal/compliance review are NOT_RUN by this worker. The source inventory lists licenses as declared and does not choose legal alternatives or assert policy acceptance.
