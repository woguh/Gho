; Gho's installer (Inno Setup 6.6 or later, for dark mode).
;
;   iscc /DAppVersion=0.4.0 /DArch=x64 /DSourceExe=..\dist\gho-0.4.0.exe /O..\dist installer\gho.iss
;
; `cargo xtask build` runs this when Inno Setup is installed. Gho installs to
; C:\Program Files\Gho by default and registers its own uninstall entry.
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
VersionInfoProductName=Gho
VersionInfoDescription=Gho setup
DefaultDirName={autopf}\Gho
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed={#ArchAllowed}
ArchitecturesInstallIn64BitMode={#ArchAllowed}
MinVersion=10.0.17763
OutputBaseFilename=gho-{#AppVersion}{#ArchSuffix}-setup
SetupIconFile=..\crates\app\assets\brand\gho.ico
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

; Traditional and Simplified Chinese when this Inno Setup has them (they ship as unofficial
; translations in some versions).
#define ZhTw FileExists(CompilerPath + "Languages\ChineseTraditional.isl")
#define ZhCn FileExists(CompilerPath + "Languages\ChineseSimplified.isl")

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
#if ZhTw
Name: "zhtw"; MessagesFile: "compiler:Languages\ChineseTraditional.isl"
#endif
#if ZhCn
Name: "zhcn"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"
#endif

[Messages]
; The tasks page starts the install (no Ready page), and its button says so.
en.SelectTasksLabel2=Select the additional tasks you would like Setup to perform while installing [name], then click Install.

[CustomMessages]
en.KeepSettings=Keep your Gho settings, pinned folders and workspaces for next time?
#if ZhTw
zhtw.KeepSettings=要保留 Gho 的設定、釘選的資料夾和工作區，下次安裝時繼續使用嗎？
#endif
#if ZhCn
zhcn.KeepSettings=要保留 Gho 的设置、固定的文件夹和工作区，下次安装时继续使用吗？
#endif

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "Gho.exe"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD_PARTY_NOTICES.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\crates\app\assets\fonts\Allo-OFL.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Gho"; Filename: "{app}\gho.exe"
Name: "{autodesktop}\Gho"; Filename: "{app}\gho.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\gho.exe"; Description: "{cm:LaunchProgram,Gho}"; Flags: nowait postinstall skipifsilent runasoriginaluser
; After an update Gho reopens the tabs that were open (`--after-update`; 0: the old process is
; already gone, there is nothing to wait for).
Filename: "{app}\gho.exe"; Parameters: "--after-update 0"; Check: LaunchAfterUpdate; Flags: nowait runasoriginaluser
; Updated while Gho ran in the background with no window open: back in the background.
Filename: "{app}\gho.exe"; Parameters: "--background"; Check: LaunchInBackground; Flags: nowait runasoriginaluser

[Code]
const
  LegacyUninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\Gho';

var
  KeepSettings: Boolean;

function LegacyGhoAtInstallPath(): Boolean;
var
  Location, Uninstaller, Version: String;
begin
  Result :=
    RegQueryStringValue(HKLM64, LegacyUninstallKey, 'InstallLocation', Location) and
    RegQueryStringValue(HKLM64, LegacyUninstallKey, 'UninstallString', Uninstaller) and
    RegQueryStringValue(HKLM64, LegacyUninstallKey, 'DisplayVersion', Version) and
    (Pos('0.1.', Version) = 1) and
    (CompareText(RemoveBackslashUnlessRoot(Location), ExpandConstant('{app}')) = 0) and
    (CompareText(Uninstaller, '"' + ExpandConstant('{app}\Uninstall.exe') + '"') = 0);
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

{ Ask a running Gho to quit before its exe is replaced. Nothing happens when none is running. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Result := '';
  if not LegacyGhoAtInstallPath() and FileExists(ExpandConstant('{app}\gho.exe')) then
  begin
    { Returns once Gho is gone (up to 10 s); whatever is left is closed by Windows. }
    Exec(ExpandConstant('{app}\gho.exe'), '--quit', '', SW_HIDE, ewWaitUntilTerminated, Code);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and LegacyGhoAtInstallPath() then
  begin
    { Retire the older uninstaller only after the new installation has succeeded. }
    if RegDeleteKeyIncludingSubkeys(HKLM64, LegacyUninstallKey) then
    begin
      DeleteFile(ExpandConstant('{app}\Uninstall.exe'));
      DeleteFile(ExpandConstant('{app}\version.txt'));
    end;
  end;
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
