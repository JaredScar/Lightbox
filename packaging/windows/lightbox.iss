#ifndef AppVersion
  #define AppVersion "0.1.2"
#endif

[Setup]
AppId={{8F4E2A1C-6B7D-4E9A-9C31-5A2D7F0B4E18}
AppName=Lightbox
AppVersion={#AppVersion}
AppVerName=Lightbox {#AppVersion}
AppPublisher=Lightbox contributors
AppPublisherURL=https://github.com/JaredScar/Lightbox
AppSupportURL=https://github.com/JaredScar/Lightbox
VersionInfoDescription=Immich v3.4.2 compatible server
VersionInfoProductName=Lightbox
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\Lightbox
DefaultGroupName=Lightbox
DisableProgramGroupPage=no
OutputDir=..\..\dist
OutputBaseFilename=Lightbox-Setup-{#AppVersion}-windows-x64
Compression=lzma2
SolidCompression=yes
ArchitecturesAllowed=x64
ArchitecturesInstallIn64BitMode=x64
PrivilegesRequired=admin
LicenseFile=..\..\LICENSE
InfoBeforeFile=INSTALL.txt
WizardStyle=modern
UninstallDisplayIcon={app}\lightbox-server.exe
UninstallDisplayName=Lightbox
ChangesEnvironment=yes

[Tasks]
Name: modifypath; Description: "Add the Lightbox install directory to the system PATH"

[Dirs]
Name: "{commonappdata}\Lightbox\library"; Permissions: users-modify

[Files]
Source: "..\..\target\release\lightbox-server.exe"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Lightbox Server"; Filename: "{app}\lightbox-server.exe"; WorkingDir: "{app}"; Comment: "Immich v3.4.2 compatible server"
Name: "{group}\Lightbox configuration"; Filename: "{sys}\notepad.exe"; Parameters: """{app}\.env"""
Name: "{group}\Uninstall Lightbox"; Filename: "{uninstallexe}"

[Code]
const
  EnvironmentKey = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';

function InstallPath: string;
begin
  Result := ExpandConstant('{app}');
end;

procedure WriteEnvFile;
var
  EnvPath, Media, Body: string;
begin
  EnvPath := ExpandConstant('{app}\.env');
  if FileExists(EnvPath) then
    exit;
  Media := ExpandConstant('{commonappdata}\Lightbox\library');
  Body :=
    '# Written by the Lightbox installer. Edit the database password before exposing this server.' + #13#10 +
    'DB_HOSTNAME=localhost' + #13#10 +
    'DB_PORT=5432' + #13#10 +
    'DB_USERNAME=postgres' + #13#10 +
    'DB_PASSWORD=postgres' + #13#10 +
    'DB_DATABASE_NAME=immich' + #13#10 +
    'IMMICH_HOST=0.0.0.0' + #13#10 +
    'IMMICH_PORT=2283' + #13#10 +
    'IMMICH_MEDIA_LOCATION=' + Media + #13#10 +
    'IMMICH_ENV=production' + #13#10 +
    'IMMICH_LOG_LEVEL=log' + #13#10 +
    'IMMICH_ALLOW_SETUP=true' + #13#10;
  if not SaveStringToFile(EnvPath, Body, False) then
    RaiseException('Could not write ' + EnvPath);
end;

procedure AddToPath;
var
  Paths, Target: string;
begin
  Target := InstallPath;
  if not RegQueryStringValue(HKLM, EnvironmentKey, 'Path', Paths) then
    Paths := '';
  if Pos(';' + Uppercase(Target) + ';', ';' + Uppercase(Paths) + ';') > 0 then
    exit;
  if (Paths <> '') and (Paths[Length(Paths)] <> ';') then
    Paths := Paths + ';';
  Paths := Paths + Target;
  RegWriteExpandStringValue(HKLM, EnvironmentKey, 'Path', Paths);
end;

procedure RemoveFromPath;
var
  Paths, Piece, ResultPath, Target: string;
begin
  Target := Uppercase(InstallPath);
  if not RegQueryStringValue(HKLM, EnvironmentKey, 'Path', Paths) then
    exit;
  ResultPath := '';
  while Paths <> '' do
  begin
    if Pos(';', Paths) > 0 then
    begin
      Piece := Copy(Paths, 1, Pos(';', Paths) - 1);
      Delete(Paths, 1, Pos(';', Paths));
    end
    else
    begin
      Piece := Paths;
      Paths := '';
    end;
    if (Piece <> '') and (Uppercase(Piece) <> Target) then
    begin
      if ResultPath <> '' then
        ResultPath := ResultPath + ';';
      ResultPath := ResultPath + Piece;
    end;
  end;
  RegWriteExpandStringValue(HKLM, EnvironmentKey, 'Path', ResultPath);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
  begin
    WriteEnvFile;
    if WizardIsTaskSelected('modifypath') then
      AddToPath;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    RemoveFromPath;
end;
