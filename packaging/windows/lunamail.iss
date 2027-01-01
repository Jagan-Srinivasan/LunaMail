; Inno Setup script for the LunaMail Windows installer.
; Build after `cargo build --release -p lunamail`:
;   iscc /DAppVersion=0.0.1 packaging\windows\lunamail.iss
; Output: dist\lunamail-0.0.1-setup.exe
;
; Uninstalling removes only installed application files. User settings, mail
; cache and credentials in %APPDATA%\lunamail and Windows Credential Manager
; are deliberately left in place.

#ifndef AppVersion
  #define AppVersion "0.0.1"
#endif

#define AppName "LunaMail"
#define AppExe "lunamail.exe"
#define AppRepo "https://github.com/Jagan-Srinivasan/LunaMail"
#define SourceRoot "..\.."

[Setup]
AppId={{8F3C2A54-2B7B-4C1E-9A55-6E2E4F7B4C11}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=LunaMail contributors
AppPublisherURL={#AppRepo}
AppSupportURL={#AppRepo}/issues
AppUpdatesURL={#AppRepo}/releases
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir={#SourceRoot}\dist
OutputBaseFilename=lunamail-{#AppVersion}-setup
SetupIconFile={#SourceRoot}\assets\lunamail.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=force
VersionInfoVersion={#AppVersion}.0
VersionInfoProductName={#AppName}
VersionInfoProductVersion={#AppVersion}
VersionInfoCompany=LunaMail contributors
VersionInfoDescription={#AppName} Setup

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked
Name: "startup"; Description: "Start LunaMail when I sign in"; GroupDescription: "Startup:"; Flags: unchecked

[Files]
Source: "{#SourceRoot}\target\release\{#AppExe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceRoot}\LICENSE.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceRoot}\assets\lunamail-256.png"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{group}\Uninstall {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon
Name: "{userstartup}\{#AppName}"; Filename: "{app}\{#AppExe}"; Parameters: "--hidden"; Tasks: startup

[Run]
Filename: "{app}\{#AppExe}"; Description: "Launch {#AppName}"; Flags: nowait postinstall skipifsilent
