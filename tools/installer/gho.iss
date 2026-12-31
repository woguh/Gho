; Gho's installer (Inno Setup 6.6 or later, for dark mode).
;
;   iscc /DAppVersion=0.4.0 /DArch=x64 /DSourceExe=..\..\dist\gho-0.4.0.exe /O..\..\dist tools\installer\gho.iss
;
; `cargo xtask build` runs this when Inno Setup is installed. Gho installs for the current user, to
; %LOCALAPPDATA%\Programs\Gho, and registers its own uninstall entry. The user can write there, so
; neither installing nor updating asks for administrator approval.
;
; Up to 2.2 Gho installed for all users, to C:\Program Files\Gho. This setup leaves that copy where
; it is (removing it needs approval) and only closes it; the new Gho takes over from it and offers
; to remove it (`old_install.rs`).
;
; Gho's own updater runs a newer setup with /VERYSILENT /SUPPRESSMSGBOXES /NORESTART, and /LAUNCH
; to start Gho again when it is done (with /BACKGROUND: in the background, no window). Without
; /LAUNCH (Gho was quit) nothing starts; the next start is the new version.
; Uninstalling runs `gho.exe --uninstall --quiet` first, which undoes what Gho changed itself
; (the search service, "Open folders in Gho", saved passwords, its data folders). Settings are
; kept or removed as asked; /KEEPSETTINGS or /REMOVESETTINGS answer for the in-app "Remove Gho".

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef Arch
  #define Arch "x64"
#endif
; Previews only: /DWizardMode=light or dark; releases follow Windows (dynamic).
#ifndef WizardMode
  #define WizardMode "dynamic"
#endif
#ifndef SourceExe
  #error Pass /DSourceExe=<path to gho.exe>
#endif
#if Arch == "arm64"
  #define ArchSuffix "-arm64"
  #define ArchAllowed "arm64"
#else
  #define ArchSuffix ""
  #define ArchAllowed "x64compatible"
#endif

[Setup]
AppId={{F718A1A2-3A5E-422E-B87B-55CD9FD57EF6}
AppName=Gho
AppVersion={#AppVersion}
AppVerName=Gho {#AppVersion}
AppPublisher=Gho contributors
VersionInfoVersion={#Copy(AppVersion, 1, Pos("-", AppVersion + "-") - 1)}
VersionInfoProductTextVersion={#AppVersion}
VersionInfoProductName=Gho
VersionInfoDescription=Gho setup
DefaultDirName={localappdata}\Programs\Gho
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed={#ArchAllowed}
ArchitecturesInstallIn64BitMode={#ArchAllowed}
MinVersion=10.0.17763
OutputBaseFilename=gho-{#AppVersion}{#ArchSuffix}-setup
SetupIconFile=..\..\crates\app\assets\brand\gho.ico
UninstallDisplayIcon={app}\gho.exe
UninstallDisplayName=Gho
WizardStyle=modern {#WizardMode}
WizardSizePercent=100
Compression=lzma2/max
SolidCompression=yes
; Gho is asked to quit first (PrepareToInstall); whatever is left is closed by Windows.
CloseApplications=force
CloseApplicationsFilter=gho.exe
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[Messages]
; The tasks page starts the install (no Ready page), and its button says so.
en.SelectTasksLabel2=Select the additional tasks you would like Setup to perform while installing [name], then click Install.

[CustomMessages]
en.KeepSettings=Keep your Gho settings, pinned folders and workspaces for next time?

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "Gho.exe"; Flags: ignoreversion
Source: "..\..\licenses\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\licenses\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\licenses\Liquid-Glass-MIT.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\licenses\Allo-OFL.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\licenses\Inter-OFL.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Gho"; Filename: "{app}\gho.exe"
Name: "{autodesktop}\Gho"; Filename: "{app}\gho.exe"; Tasks: desktopicon
; The all-users copy's desktop shortcut goes with that copy: this one takes its place.
Name: "{autodesktop}\Gho"; Filename: "{app}\gho.exe"; Check: ReplacesDesktopIcon

[Run]
Filename: "{app}\gho.exe"; Description: "{cm:LaunchProgram,Gho}"; Flags: nowait postinstall skipifsilent
; After an update Gho reopens the tabs that were open (`--after-update`; 0: the old process is
; already gone, there is nothing to wait for).
Filename: "{app}\gho.exe"; Parameters: "--after-update 0"; Check: LaunchAfterUpdate; Flags: nowait
; Updated while Gho ran in the background with no window open: back in the background.
Filename: "{app}\gho.exe"; Parameters: "--background"; Check: LaunchInBackground; Flags: nowait

[Code]
const
  { Gho's entry in Settings > Apps: in HKLM for an all-users copy, in HKCU for this user's. }
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{F718A1A2-3A5E-422E-B87B-55CD9FD57EF6}_is1';

var
  KeepSettings: Boolean;
  HadDesktopIcon: Boolean;

{ The exe of a Gho installed for all users (2.2 and older), or '' when there is none. }
function AllUsersExe: String;
var
  Dir: String;
begin
  Result := '';
  if RegQueryStringValue(HKLM64, UninstallKey, 'InstallLocation', Dir) and (Dir <> '') then
  begin
    Result := AddBackslash(Dir) + 'gho.exe';
    if not FileExists(Result) then
      Result := '';
  end;
end;

function InitializeSetup: Boolean;
begin
  { Only on the move: a shortcut deleted later stays deleted. }
  HadDesktopIcon := (AllUsersExe <> '') and not RegKeyExists(HKCU, UninstallKey) and
    FileExists(ExpandConstant('{commondesktop}\Gho.lnk'));
  Result := True;
end;

function ReplacesDesktopIcon: Boolean;
begin
  Result := HadDesktopIcon;
end;

function HasParam(Name: String): Boolean;
begin
  Result := Pos(Uppercase(Name), Uppercase(GetCmdTail)) > 0;
end;

{ Gho's updater passes /LAUNCH so the new version starts when the silent update is done. }
function LaunchAfterUpdate: Boolean;
begin
  Result := WizardSilent and HasParam('/LAUNCH') and not HasParam('/BACKGROUND');
end;

{ /LAUNCH /BACKGROUND: Gho ran in the background with no window, and goes back to that. }
function LaunchInBackground: Boolean;
begin
  Result := WizardSilent and HasParam('/LAUNCH') and HasParam('/BACKGROUND');
end;

{ Without the Ready page, the page before it starts the install: say so on its button. }
procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpSelectTasks then
    WizardForm.NextButton.Caption := SetupMessage(msgButtonInstall);
end;

{ Asks a running Gho to quit. Returns once it is gone (up to 10 s); nothing happens when none is
  running. }
procedure QuitGho(Exe: String);
var
  Code: Integer;
begin
  if (Exe <> '') and FileExists(Exe) then
    Exec(Exe, '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
end;

{ Ask a running Gho to quit before its exe is replaced, or before this copy takes over from the
  all-users one. Whatever is left is closed by Windows. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  QuitGho(ExpandConstant('{app}\gho.exe'));
  QuitGho(AllUsersExe);
end;

{ Nothing in the all-users copy is replaced, so Windows has to be told to close it too. }
procedure RegisterExtraCloseApplicationsResources;
begin
  if AllUsersExe <> '' then
    RegisterExtraCloseApplicationsResource(False, AllUsersExe);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Params: String;
  Code, I: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    if HasParam('/KEEPSETTINGS') then
      KeepSettings := True
    else if HasParam('/REMOVESETTINGS') then
      KeepSettings := False
    else if UninstallSilent then
      KeepSettings := False
    else
      KeepSettings := MsgBox(CustomMessage('KeepSettings'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES;
    Params := '--uninstall --quiet';
    if KeepSettings then
      Params := Params + ' --keep-settings';
    Exec(ExpandConstant('{app}\gho.exe'), Params, '', SW_HIDE, ewWaitUntilTerminated, Code);
    { Gho has quit, but Windows may hold its exe a moment longer: wait until it can go. }
    for I := 1 to 30 do
    begin
      if not FileExists(ExpandConstant('{app}\gho.exe')) then
        Break;
      if DeleteFile(ExpandConstant('{app}\gho.exe')) then
        Break;
      Sleep(500);
    end;
  end;
end;
