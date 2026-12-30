; Bracer installer (Inno Setup 6). Build with installer\build.ps1.
; Installs for the current user only (no admin prompt) to %LOCALAPPDATA%\Programs\Bracer.

#define AppName "Bracer"
#ifndef AppVersion
  #error Run installer\build.ps1: it passes the version from Cargo.toml
#endif
#define AppExe "bracer.exe"

[Setup]
AppId={{6E1B7C52-3F0A-4D1E-9C55-4F0B7A2E8D31}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=Bracer
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; Up to 0.2.0 this was Forge, with the same AppId: installing over it is an upgrade that keeps its folder and choices,
; but the Start menu entry goes in a Bracer group.
UsePreviousGroup=no
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..\dist
OutputBaseFilename=Bracer-Setup-{#AppVersion}
SetupIconFile=..\assets\bracer.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ChangesEnvironment=yes
ChangesAssociations=yes
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "contextfiles"; Description: "Add ""Open with Bracer"" action to the file context menu"; GroupDescription: "Other:"
Name: "contextfolders"; Description: "Add ""Open with Bracer"" action to the folder context menu"; GroupDescription: "Other:"
Name: "addtopath"; Description: "Add to PATH (so you can run ""bracer ."" from a terminal)"; GroupDescription: "Other:"

[Files]
Source: "..\target\release\bracer.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\bracer.ico"; DestDir: "{app}"; Flags: ignoreversion

; What a Forge installation (up to 0.2.0) leaves behind, so no shortcut keeps opening the old version.
[InstallDelete]
Type: files; Name: "{app}\forge.exe"
Type: files; Name: "{app}\forge.ico"
Type: files; Name: "{autodesktop}\Forge.lnk"
Type: files; Name: "{autoprograms}\Forge\Forge.lnk"
Type: dirifempty; Name: "{autoprograms}\Forge"

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; Entries of a Forge installation (up to 0.2.0)
Root: HKA; Subkey: "Software\Classes\*\shell\OpenWithForge"; ValueType: none; Flags: deletekey
Root: HKA; Subkey: "Software\Classes\Directory\shell\OpenWithForge"; ValueType: none; Flags: deletekey
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\OpenWithForge"; ValueType: none; Flags: deletekey
Root: HKA; Subkey: "Software\Classes\Applications\forge.exe"; ValueType: none; Flags: deletekey
; Right-click a file: Open with Bracer
Root: HKA; Subkey: "Software\Classes\*\shell\OpenWithBracer"; ValueType: string; ValueName: ""; ValueData: "Open with Bracer"; Flags: uninsdeletekey; Tasks: contextfiles
Root: HKA; Subkey: "Software\Classes\*\shell\OpenWithBracer"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\{#AppExe}"""; Tasks: contextfiles
Root: HKA; Subkey: "Software\Classes\*\shell\OpenWithBracer\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""; Tasks: contextfiles
; Right-click a folder: Open with Bracer
Root: HKA; Subkey: "Software\Classes\Directory\shell\OpenWithBracer"; ValueType: string; ValueName: ""; ValueData: "Open with Bracer"; Flags: uninsdeletekey; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\shell\OpenWithBracer"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\{#AppExe}"""; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\shell\OpenWithBracer\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""; Tasks: contextfolders
; Right-click the empty space inside a folder window
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\OpenWithBracer"; ValueType: string; ValueName: ""; ValueData: "Open with Bracer"; Flags: uninsdeletekey; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\OpenWithBracer"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\{#AppExe}"""; Tasks: contextfolders
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\OpenWithBracer\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%V"""; Tasks: contextfolders
; Listed in the "Open with" dialog for any file
Root: HKA; Subkey: "Software\Classes\Applications\{#AppExe}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#AppName}"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Applications\{#AppExe}\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""
; PATH
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: NeedsPath(ExpandConstant('{app}')); Tasks: addtopath

; Bracer is opened by Explorer, not by the setup. Since 6.7.0 Inno Setup runs with Windows' RedirectionGuard, which programs it
; starts inherit (with PrivilegesRequired=lowest even in 7.1.1), and so would every terminal and tool in Bracer. Under it, links made
; without admin rights do not open, so Node.js from nvm (C:\nvm4w\nodejs) and the tools in WinGet\Links look as if not installed.
; It has to be the shortcut: given the program itself, Explorer starts it in System32.
[Run]
Filename: "{win}\explorer.exe"; Parameters: """{group}\{#AppName}.lnk"""; Description: "{cm:LaunchProgram,{#StringChange(AppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
; Help > Check for Updates runs the setup silently with /relaunch=1 and expects Bracer back afterwards.
Filename: "{win}\explorer.exe"; Parameters: """{group}\{#AppName}.lnk"""; Flags: nowait runasoriginaluser; Check: Relaunch

[Code]
function Relaunch: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:relaunch|0}') = '1');
end;

function NeedsPath(Dir: string): Boolean;
var
  Current: string;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Current) then
  begin
    Result := True;
    Exit;
  end;
  Result := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Current) + ';') = 0;
end;

// Take the install folder back out of PATH when uninstalling.
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Current, Dir, Wrapped: string;
  P: Integer;
begin
  if CurUninstallStep <> usPostUninstall then Exit;
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Current) then Exit;
  Dir := ExpandConstant('{app}');
  Wrapped := ';' + Current + ';';
  P := Pos(';' + Uppercase(Dir) + ';', Uppercase(Wrapped));
  if P = 0 then Exit;
  Delete(Wrapped, P, Length(Dir) + 1);
  // Wrapped is ";a;b;" again: strip the added outer separators.
  Current := Copy(Wrapped, 2, Length(Wrapped) - 2);
  RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Current);
end;
