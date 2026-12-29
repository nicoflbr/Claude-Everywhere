; Windows installer and uninstaller for Claude Everywhere (Inno Setup 6).
; Build: installer\build.ps1 (reads the version from Cargo.toml, output in target\installer).
; Installs per user without admin rights to %LOCALAPPDATA%\Programs\Claude Everywhere.
; Settings and quick chats stay in Documents\Claude-Everywhere (the program's data folder).

#ifndef AppVersion
  #define AppVersion "0.0.0-dev"
#endif
#define AppExe "claude-everywhere.exe"
#define DataDir "{%USERPROFILE}\Documents\Claude-Everywhere"
#define RunKey "Software\Microsoft\Windows\CurrentVersion\Run"
#define ApprovedKey "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"

[Setup]
AppId={{B3C9D6A1-52E7-4F0B-8A4D-91E6F7C2D835}
AppName=Claude Everywhere
AppVersion={#AppVersion}
AppVerName=Claude Everywhere {#AppVersion}
AppPublisher=nicoflbr
AppPublisherURL=https://github.com/nicoflbr/Claude-Everywhere
AppSupportURL=https://github.com/nicoflbr/Claude-Everywhere/issues
AppUpdatesURL=https://github.com/nicoflbr/Claude-Everywhere/releases
DefaultDirName={autopf}\Claude Everywhere
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\target\installer
OutputBaseFilename=claude-everywhere-{#AppVersion}-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName=Claude Everywhere
SetupIconFile=..\assets\claude-everywhere.ico
WizardSmallImageFile=..\assets\wizard-small.bmp,..\assets\wizard-small-2x.bmp
LicenseFile=..\LICENSE
CloseApplications=no
; The tasks below look at the current state instead.
UsePreviousTasks=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
en.Autostart=Always run along: start hidden with Windows and report as soon as Claude is done or asks
en.LaunchNow=Start Claude Everywhere now
en.AskData=Also delete the settings and quick question chats?%n%nFolder: %1%n(and the copies of these chats kept by Claude Code)%n%nChoose No to keep them, for example for a later reinstall. Your chats in the Claude app stay in any case.

[Tasks]
Name: "autostart"; Description: "{cm:Autostart}"; Check: AutostartWanted
; An update after the user switched it off in the options: offered, but not ticked.
Name: "autostartoff"; Description: "{cm:Autostart}"; Flags: unchecked; Check: not AutostartWanted
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "..\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "..\THIRD_PARTY_LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Claude Everywhere"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\Claude Everywhere"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; The same value that the program's own option writes.
Root: HKCU; Subkey: "{#RunKey}"; ValueType: string; ValueName: "ClaudeEverywhere"; ValueData: """{app}\{#AppExe}"" --background"; Tasks: autostart autostartoff

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchNow}"; Flags: postinstall nowait skipifsilent
Filename: "{app}\{#AppExe}"; Parameters: "--background"; Flags: nowait skipifnotsilent; Check: StartAgain

[UninstallDelete]
; Loaded updates
Type: filesandordirs; Name: "{localappdata}\Claude-Everywhere\updates"
Type: dirifempty; Name: "{localappdata}\Claude-Everywhere"

[Code]
function OpenProcess(Access: Cardinal; Inherit: Boolean; Id: Cardinal): THandle; external 'OpenProcess@kernel32.dll stdcall';
function OpenEvent(Access: Cardinal; Inherit: Boolean; Name: String): THandle; external 'OpenEventW@kernel32.dll stdcall';
function WaitForSingleObject(Handle: THandle; Milliseconds: Cardinal): Cardinal; external 'WaitForSingleObject@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): Boolean; external 'CloseHandle@kernel32.dll stdcall';

var
  Wanted, WasRunning, Installed: Boolean;

{ On for a new installation; an update keeps what the user chose last. }
function InitializeSetup(): Boolean;
begin
  Wanted := RegValueExists(HKCU, '{#RunKey}', 'ClaudeEverywhere')
    or not FileExists(ExpandConstant('{autopf}\Claude Everywhere\{#AppExe}'));
  Result := True;
end;

function AutostartWanted(): Boolean;
begin
  Result := Wanted;
end;

{ The program holds this event as long as it runs. }
function IsRunning(): Boolean;
var
  Handle: THandle;
begin
  Handle := OpenEvent($00100000, False, 'Local\ClaudeEverywhereOpen');
  Result := Handle <> 0;
  if Result then
    CloseHandle(Handle);
end;

{ An update starts the setup while the program is about to end. }
procedure WaitForProgram();
var
  Handle: THandle;
begin
  Handle := OpenProcess($00100000, False, StrToIntDef(ExpandConstant('{param:WAITPID|0}'), 0));
  if Handle <> 0 then begin
    WaitForSingleObject(Handle, 30000);
    CloseHandle(Handle);
  end;
end;

{ After a silent installation. Not if the user had quit the program, unless it was started again meanwhile. }
function StartAgain(): Boolean;
begin
  Result := WasRunning or (ExpandConstant('{param:RELAUNCH|1}') <> '0');
end;

{ An update that did not work must not leave the user without the program. }
procedure DeinitializeSetup();
var
  Code: Integer;
  Exe: String;
begin
  Exe := ExpandConstant('{autopf}\Claude Everywhere\{#AppExe}');
  if not Installed and WizardSilent() and (WasRunning or (ExpandConstant('{param:RELAUNCH|0}') = '1')) and FileExists(Exe) and not IsRunning() then
    Exec(Exe, '--background', '', SW_HIDE, ewNoWait, Code);
end;

{ The new program ends a running copy cleanly: a borrowed Claude window goes back first. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Result := '';
  WaitForProgram();
  WasRunning := IsRunning();
  ExtractTemporaryFile('{#AppExe}');
  Exec(ExpandConstant('{tmp}\{#AppExe}'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    Installed := True;
  if (CurStep = ssPostInstall) and not WizardIsTaskSelected('autostart') and not WizardIsTaskSelected('autostartoff') then
    RegDeleteValue(HKCU, '{#RunKey}', 'ClaudeEverywhere');
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Code: Integer;
  DataDir: String;
begin
  if CurUninstallStep <> usUninstall then
    Exit;
  { Has to run before the program files are removed. }
  Exec(ExpandConstant('{app}\{#AppExe}'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
  RegDeleteValue(HKCU, '{#RunKey}', 'ClaudeEverywhere');
  RegDeleteValue(HKCU, '{#ApprovedKey}', 'ClaudeEverywhere');
  DataDir := ExpandConstant('{#DataDir}');
  if DirExists(DataDir) and not UninstallSilent() then
    if MsgBox(FmtMessage(CustomMessage('AskData'), [DataDir]), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
      Exec(ExpandConstant('{app}\{#AppExe}'), '--remove-data', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;
