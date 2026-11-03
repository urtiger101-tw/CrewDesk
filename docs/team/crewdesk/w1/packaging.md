# CrewDesk Windows packaging source handoff

Status: **source candidate; packaging build, installation, uninstall, upgrade, autostart and runtime acceptance NOT_RUN.** The lead must independently review the source and inspect the built artifacts before any separately authorized installation. This does not establish GUI or daemon acceptance.

`scripts/package_crewdesk.ps1` builds a new, versioned local directory containing a ZIP, an Inno Setup installer, `SHA256SUMS.txt`, and the retained payload. It requires Inno Setup's `ISCC.exe`; no search or fallback to Crew's installer is performed. Each invocation requires an existing output parent and refuses an existing version directory. Failures after the first write may leave partial files in that directory; inspect them and select a new empty output location or explicitly remove only those files under a separately authorized cleanup. Output under `D:\Crew` or the Windows KnownFolder roaming/local `crew` and `tmuxlike` data roots is refused, and `USERPROFILE` must match the Windows profile folder. All inputs and path ancestors must be real, non-reparse files/directories. The script does not change PATH, register the app, or start or stop any process or service other than running the explicitly provided Inno compiler.

Inputs are explicit and flat directories:

* `-BinaryDirectory`: exactly `crewdesk.exe`, `crewdesk-cli.exe`, and the refusal-only `crew.exe` guard. The script checks names and hashes the payload; the lead must independently establish their source, identity and behavior before packaging.
* `-RuntimeDirectory`: exactly the matching licensed `conpty.dll` and `OpenConsole.exe`, which will be adjacent to the executables.
* `-DependencyDirectory`: exactly the DLLs listed by the inventory; an empty existing directory is accepted if no additional DLL is required. This inventory must come from the lead's actual dependency/redistribution review, not a guessed list.
* `-NoticeDirectory`: `inventory.json` plus exactly its flat notice files. Notice names must be ASCII and either end in `.txt`, `.md` or `.license`, or begin with `LICENSE`, `NOTICE` or `COPYING`. They contain the complete applicable third-party license and notice texts. No fonts are included.
* `-OutputDirectory`: an existing parent outside the protected original checkout and data roots described above; `-Version` is three numeric components, each at most 65535; `-IsccPath` is the explicit compiler executable.

Inventory schema 1 uses actual SHA-256 values and at least one corresponding notice per runtime/dependency entry. `notices` lists complete notice filenames and hashes, `runtime` lists the two required files, and `dependencies` lists every extra DLL, or `[]`. Names are case-insensitive on Windows and must be unique within each category. Fill the illustrative placeholders with verified 64-hex SHA-256 hashes and actual notices; this is an input contract, not an approved inventory:

```json
{
  "schema": 1,
  "notices": [{ "name": "LICENSE-conpty.txt", "sha256": "<64-hex>" }],
  "runtime": [
    { "name": "conpty.dll", "sha256": "<64-hex>", "notices": ["LICENSE-conpty.txt"] },
    { "name": "OpenConsole.exe", "sha256": "<64-hex>", "notices": ["LICENSE-conpty.txt"] }
  ],
  "dependencies": []
}
```

Example command, after binaries and inventory have been independently prepared and verified:

```powershell
powershell -NoProfile -File .\scripts\package_crewdesk.ps1 `
  -Version 1.2.3 -BinaryDirectory C:\staging\crewdesk-bin `
  -RuntimeDirectory C:\staging\crewdesk-runtime -DependencyDirectory C:\staging\crewdesk-dlls `
  -NoticeDirectory C:\staging\crewdesk-notices -OutputDirectory C:\staging\crewdesk-output `
  -IsccPath 'C:\Program Files (x86)\Inno Setup 7\ISCC.exe'
```

The ZIP and installer contain the same generated payload, including the project's MIT `LICENSE`, bilingual `README.txt`, third-party notices/inventory, and `manifest.json`. The manifest hashes every payload file other than itself; `SHA256SUMS.txt` hashes the final ZIP and installer. Independently inspect archive contents, manifest, binary identity, runtime hashes, dependency notices and installer identity after compiling. Hashes provide integrity, not authenticity or proof that a license inventory is complete. Installer compilation and output containment are unverified until actually exercised.

The installer uses independent AppId `urtiger101-tw.CrewDesk`, HKCU uninstall key, per-user fixed `%LOCALAPPDATA%\Programs\CrewDesk` path, Start menu `CrewDesk\CrewDesk`, and HKCU Run value `CrewDesk` only when the optional task is selected. The task defaults off for a fresh installation; Inno may retain a user's earlier selection on upgrade. It does not edit PATH or control services and disallows close/restart options. Closing the GUI means detach, leaving CrewDesk daemon and panes running. The installer does not stop them; an in-use file may require the user to close the relevant CrewDesk processes themselves before retrying. Existing Crew install identity and data are outside its scope. Actual file-lock behavior, command-line overrides, junction checks, upgrade, autostart and uninstall isolation must be tested in an authorized private environment.

`assets/crewdesk/crewdesk.svg` is an original editable vector source. It is not used as an executable or installer icon; no raster conversion or icon build has been verified. The manifest does not cover this source asset because it is not in the payload. The additional README/screenshots/changelog required for a final product release remain a separate release deliverable.
