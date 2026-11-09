; Independent per-user CrewDesk installer. No process or service control.
#ifndef CrewDeskVersion
  #error CrewDeskVersion is required
#endif
#ifndef PayloadDir
  #error PayloadDir is required
#endif
#ifndef InstallerOutputDir
  #error InstallerOutputDir is required
#endif
#ifndef InstallerBaseName
  #error InstallerBaseName is required
#endif

[Setup]
AppId=urtiger101-tw.CrewDesk
AppName=CrewDesk
AppVersion={#CrewDeskVersion}
AppPublisher=urtiger101-tw
DefaultDirName={localappdata}\Programs\CrewDesk
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
MinVersion=10.0.17763
UsePreviousAppDir=no
UninstallDisplayIcon={app}\crewdesk.exe
LicenseFile={#PayloadDir}\LICENSE
OutputDir={#InstallerOutputDir}
OutputBaseFilename={#InstallerBaseName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=no
RestartApplications=no
ChangesEnvironment=no
AlwaysRestart=no

[Messages]
FinishedLabel=CrewDesk is installed. LAN access is off by default. Open README.txt in the installation folder for TLS pairing and manual Windows Firewall commands. Setup does not change firewall rules.

[Tasks]
Name: "autostart"; Description: "Start CrewDesk when I sign in"; Flags: unchecked

[Files]
Source: "{#PayloadDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{userprograms}\CrewDesk\CrewDesk"; Filename: "{app}\crewdesk.exe"; WorkingDir: "{userprofile}"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "CrewDesk"; ValueData: """{app}\crewdesk.exe"""; Tasks: autostart; Flags: uninsdeletevalue

[Code]
function GetFileAttributes(const FileName: String): Longint;
  external 'GetFileAttributesW@kernel32.dll stdcall';

function SafeInstallPath: Boolean;
var
  Current, Parent, Expected: String;
  Attributes: Longint;
begin
  Expected := RemoveBackslashUnlessRoot(ExpandFileName(ExpandConstant('{localappdata}\Programs\CrewDesk')));
  Current := RemoveBackslashUnlessRoot(ExpandFileName(ExpandConstant('{app}')));
  Result := CompareText(Current, Expected) = 0;
  if not Result then Exit;
  repeat
    Attributes := GetFileAttributes(Current);
    if (Attributes <> -1) and ((Attributes and $400) <> 0) then begin
      Result := False;
      Exit;
    end;
    Parent := RemoveBackslashUnlessRoot(ExtractFileDir(Current));
    if (Parent = '') or (CompareText(Parent, Current) = 0) then Break;
    Current := Parent;
  until False;
end;

function HasEntries(const Directory: String): Boolean;
var
  Entry: TFindRec;
begin
  Result := False;
  if FindFirst(AddBackslash(Directory) + '*', Entry) then begin
    try
      repeat
        if (Entry.Name <> '.') and (Entry.Name <> '..') then begin
          Result := True;
          Exit;
        end;
      until not FindNext(Entry);
    finally
      FindClose(Entry);
    end;
  end;
end;

function SafeOptions: Boolean;
var
  I: Integer;
  Arg: String;
begin
  Result := True;
  for I := 1 to ParamCount do begin
    Arg := Uppercase(ParamStr(I));
    if (Pos('/DIR=', Arg) = 1) or (Pos('/LOADINF=', Arg) = 1) or
       (Arg = '/ALLUSERS') or (Arg = '/CLOSEAPPLICATIONS') or
       (Arg = '/FORCECLOSEAPPLICATIONS') or (Arg = '/RESTARTAPPLICATIONS') then begin
      SuppressibleMsgBox('CrewDesk uses its own per-user directory and does not close or restart applications. Remove the conflicting option.', mbError, MB_OK, IDOK);
      Result := False;
      Exit;
    end;
  end;
end;

function InitializeSetup: Boolean;
begin
  Result := SafeOptions;
end;

function InitializeUninstall: Boolean;
begin
  Result := SafeOptions and SafeInstallPath;
  if not Result then
    SuppressibleMsgBox('CrewDesk cannot uninstall from an unexpected or redirected directory.', mbError, MB_OK, IDOK);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ExpectedDir, ActualDir, PreviousDir: String;
  Key: String;
begin
  Result := '';
  NeedsRestart := False;
  Key := 'Software\Microsoft\Windows\CurrentVersion\Uninstall\urtiger101-tw.CrewDesk_is1';
  ExpectedDir := RemoveBackslashUnlessRoot(ExpandFileName(ExpandConstant('{localappdata}\Programs\CrewDesk')));
  ActualDir := RemoveBackslashUnlessRoot(ExpandFileName(ExpandConstant('{app}')));
  if (CompareText(ExpectedDir, ActualDir) <> 0) or not SafeInstallPath then begin
    Result := 'CrewDesk must use its own per-user directory without filesystem redirection.';
    Exit;
  end;
  if RegKeyExists(HKCU, Key) then begin
    if not RegQueryStringValue(HKCU, Key, 'InstallLocation', PreviousDir) or
       (CompareText(RemoveBackslashUnlessRoot(ExpandFileName(PreviousDir)), ExpectedDir) <> 0) then
      Result := 'The registered CrewDesk installation is outside its expected directory.';
  end else if HasEntries(ExpectedDir) then
    Result := 'The CrewDesk directory is not empty and is not a registered CrewDesk installation.';
end;
