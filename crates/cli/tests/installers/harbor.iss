; A made-up app for the tests: files, settings, a shortcut, a startup entry and
; a scheduled task made by another program the installer starts.
#ifndef HarborVer
#define HarborVer "1.0"
#endif
[Setup]
AppId=ResidueTestHarbor
AppName=Residue Test Harbor
AppVersion={#HarborVer}
AppPublisher=Residue Test Harbor Works
DefaultDirName={autopf}\Residue Test Harbor
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
PrivilegesRequiredOverridesAllowed=commandline
OutputDir=out
OutputBaseFilename=harbor-{#HarborVer}
DefaultGroupName=Residue Test Harbor
Uninstallable=yes
#ifdef Quick
; Installs without a question, for driving the app itself.
DisableWelcomePage=yes
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
DisableFinishedPage=yes
#endif
[Files]
Source: "app.exe"; DestDir: "{app}"; DestName: "harbor.exe"
Source: "notes.txt"; DestDir: "{app}\docs"
#if HarborVer == "2.0"
Source: "notes.txt"; DestDir: "{autoappdata}\ResidueTestSailor2"
#endif
[Dirs]
Name: "{autoappdata}\ResidueTestSailor"
[Icons]
Name: "{autoprograms}\Residue Test Harbor"; Filename: "{app}\harbor.exe"
[Registry]
Root: HKA; Subkey: "Software\Residue Test Harbor Works\Harbor"; ValueType: string; ValueName: "Port"; ValueData: "8"
Root: HKA; Subkey: "Software\Classes\ResidueTest.Harbor\shell\open\command"; ValueType: string; ValueData: """{app}\harbor.exe"" ""%1"""
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "ResidueTestHarbor"; ValueData: "{app}\harbor.exe"
Root: HKA32; Subkey: "Software\Residue Test Harbor 32"; ValueType: string; ValueName: "Port"; ValueData: "8"
[Run]
Filename: "{cmd}"; Parameters: "/c schtasks /Create /TN ResidueTestHarborTask /SC ONCE /ST 23:59 /F /TR ""\""{app}\harbor.exe\"""""; Flags: runhidden
