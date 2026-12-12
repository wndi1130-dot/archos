[Setup]
AppId=ArchOS-Preview
AppName=ArchOS Preview
AppVersion=0.1.0-preview.2
AppPublisher=ArchOS
AppPublisherURL=https://github.com/wndi1130-dot/archos
DefaultDirName={localappdata}\Programs\ArchOS-Preview
DefaultGroupName=ArchOS
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayIcon={app}\ArchOS.exe
SetupIconFile=..\crates\arch_web\assets\favicon.ico
OutputDir=..\packages
OutputBaseFilename=ArchOS-Setup-x64
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=no

[Files]
Source: "..\portable\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{group}\ArchOS Preview"; Filename: "{app}\ArchOS.exe"; IconFilename: "{app}\ArchOS.ico"

[Run]
Filename: "{app}\ArchOS.exe"; Description: "Open ArchOS"; Flags: nowait postinstall skipifsilent
