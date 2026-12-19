[Setup]
AppId=StreamRecorder.PANDAJSR
AppName=Stream Recorder
AppVersion=0.1.3
AppPublisher=PANDAJSR
DefaultDirName={localappdata}\Programs\Stream Recorder
DefaultGroupName=Stream Recorder
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=Stream-Recorder-Setup-x64
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\stream-recorder.exe

[Files]
Source: "..\dist\portable\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\Stream Recorder"; Filename: "{app}\stream-recorder.exe"
