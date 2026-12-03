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
Name: "{userprograms}\CrewDesk\CrewDesk"; Filename: "{app}\crewdesk.exe"; WorkingDir: "{%USERPROFILE|{app}}"

[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "CrewDesk"; ValueData: """{app}\crewdesk.exe"""; Tasks: autostart; Flags: uninsdeletevalue

[Code]
const
  FileWriteAndDeleteAccess = $40010000; { GENERIC_WRITE or DELETE }
  ShareReadWriteDelete = 7;
  OpenExisting = 3;
  OpenReparsePoint = $00200000;
  InvalidHandle = -1;
  FileNotFound = 2;
  PathNotFound = 3;
  ReparsePoint = $400;

function OpenFileForReplacement(const FileName: String; Access, ShareMode: Cardinal;
  Security: UINT_PTR; Disposition, Flags: Cardinal; TemplateFile: UINT_PTR): INT_PTR;
  external 'CreateFileW@kernel32.dll stdcall';

function CloseFileHandle(Handle: INT_PTR): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';

function GetFileAttributes(const FileName: String): Longint;
  external 'GetFileAttributesW@kernel32.dll stdcall';

function SafeInstallPath(const Directory: String): Boolean;
var
  Current, Parent, Expected: String;
  Attributes: Longint;
begin
  Expected := RemoveBackslashUnlessRoot(ExpandFileName(ExpandConstant('{localappdata}\Programs\CrewDesk')));
  Current := RemoveBackslashUnlessRoot(ExpandFileName(Directory));
  Result := CompareText(Current, Expected) = 0;
  if not Result then Exit;
  repeat
    Attributes := GetFileAttributes(Current);
    if (Attributes <> -1) and ((Attributes and ReparsePoint) <> 0) then begin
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
  Result := SafeOptions and SafeInstallPath(ExpandConstant('{app}'));
  if not Result then
    SuppressibleMsgBox('CrewDesk cannot uninstall from an unexpected or redirected directory.', mbError, MB_OK, IDOK);
end;

function FilesBlockingUpdate(const Directory: String): String;
var
  Files: TStringList;
  I, Error, Attributes: Integer;
  FileName: String;
  Handle: INT_PTR;
begin
  Result := '';
  Files := TStringList.Create;
  try
    Files.CommaText := 'crewdesk.exe,crewdesk-hub.exe,crewdesk-cli.exe,crewdesk-shim.exe,crew.exe,OpenConsole.exe,conpty.dll';
    for I := 0 to Files.Count - 1 do begin
      FileName := AddBackslash(Directory) + Files[I];
      Attributes := GetFileAttributes(FileName);
      if (Attributes <> -1) and ((Attributes and ReparsePoint) <> 0) then begin
        Result := Result + #13#10 + Files[I] + ' (redirected file)';
        Continue;
      end;
      { Probe the image with replacement access, keeping the underlying file intact. }
      Handle := OpenFileForReplacement(FileName, FileWriteAndDeleteAccess,
        ShareReadWriteDelete, 0, OpenExisting, OpenReparsePoint, 0);
      if Handle <> InvalidHandle then
        CloseFileHandle(Handle)
      else begin
        Error := DLLGetLastError;
        if (Error <> FileNotFound) and (Error <> PathNotFound) then
          Result := Result + #13#10 + Files[I] + ' (Windows error ' + IntToStr(Error) + ')';
      end;
    end;
  finally
    Files.Free;
  end;
end;

function InstallBlocker(const Directory: String; var CanRetry: Boolean): String;
var
  ActualDir, PreviousDir, Key, Files: String;
  Registered: Boolean;
begin
  Result := '';
  CanRetry := False;
  ActualDir := RemoveBackslashUnlessRoot(ExpandFileName(Directory));
  if not SafeInstallPath(ActualDir) then begin
    Result := 'CrewDesk must use its own per-user directory without filesystem redirection.';
    Exit;
  end;

  Key := 'Software\Microsoft\Windows\CurrentVersion\Uninstall\urtiger101-tw.CrewDesk_is1';
  Registered := RegKeyExists(HKCU, Key);
  if Registered and
     (not RegQueryStringValue(HKCU, Key, 'InstallLocation', PreviousDir) or
      (CompareText(RemoveBackslashUnlessRoot(ExpandFileName(PreviousDir)), ActualDir) <> 0)) then begin
    Result := 'The registered CrewDesk installation is outside its expected directory.';
    Exit;
  end;

  CanRetry := True;
  Files := FilesBlockingUpdate(ActualDir);
  if Files <> '' then begin
    Result := 'Setup cannot replace these files in ' + ActualDir + ':' + Files + #13#10#13#10 +
      'Save or finish any work first. Closing the CrewDesk window leaves the Hub and its panes running. ' +
      'Close the GUI after finishing pane work. From the installation folder, run crewdesk-hub.exe doctor --json ' +
      'and verify the local daemon executable and socket. Then run crewdesk-hub.exe server stop for that same ' +
      'local Hub and close any other tools holding the listed files. Choose Retry when they have exited.';
    Exit;
  end;

  if not Registered and HasEntries(ActualDir) then
    Result := 'This directory already contains files and has no registered CrewDesk installation:' + #13#10 + ActualDir + #13#10#13#10 +
      'If this is your portable or local CrewDesk copy, rename the whole CrewDesk folder in File Explorer ' +
      'to CrewDesk-backup, or choose another unused name in the same location. The old files stay in that backup. ' +
      'Choose Retry to create a new CrewDesk folder. Choose Cancel if you want to keep the folder in place.';
end;

function NextButtonClick(CurPageID: Integer): Boolean;
var
  Reason: String;
  CanRetry: Boolean;
begin
  Result := True;
  if WizardSilent and (CurPageID = wpReady) then begin
    Reason := InstallBlocker(WizardDirValue, CanRetry);
    if Reason <> '' then begin
      Log('CrewDesk update blocked: ' + Reason);
      { Returning False here makes silent Setup exit before work starts. }
      Result := False;
    end;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  CanRetry: Boolean;
begin
  NeedsRestart := False;
  repeat
    Result := InstallBlocker(ExpandConstant('{app}'), CanRetry);
    if (Result = '') or not CanRetry or WizardSilent then Exit;
    Log('CrewDesk update waiting: ' + Result);
    if MsgBox(Result, mbConfirmation, MB_RETRYCANCEL) <> IDRETRY then begin
      Result := 'CrewDesk setup was canceled before replacing any files.';
      Exit;
    end;
  until False;
end;
