; The installer: for the current user, no administrator rights. Built by release.ps1.
#ifndef Version
  #error Run tools\release.ps1
#endif
[Setup]
AppId={{6E0B5E0B-7B0A-4C39-9E2D-3F6E3B0E9A41}
AppName=Lettermural
AppVersion={#Version}
AppPublisher=kazei1211
AppPublisherURL=https://github.com/kazei1211/lettermural
VersionInfoVersion={#Version}
PrivilegesRequired=lowest
DefaultDirName={autopf}\Lettermural
DisableDirPage=auto
DisableProgramGroupPage=yes
LicenseFile={#Repo}\LICENSE
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19045
; The settings window: Setup asks to close it. The wallpaper is ended below.
AppMutex=LettermuralSettings
CloseApplications=no
WizardStyle=modern dynamic
SetupIconFile={#Repo}\ui\icon.ico
UninstallDisplayIcon={app}\lettermural.exe
SolidCompression=yes
OutputDir={#Out}
OutputBaseFilename=lettermural-{#Version}-setup

[Files]
Source: "{#Out}\lettermural.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Repo}\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
Source: "{#Out}\THIRD-PARTY.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Lettermural"; Filename: "{app}\lettermural.exe"

[Run]
Filename: "{app}\lettermural.exe"; Parameters: "start"; Flags: nowait; Check: WasPlaying
Filename: "{app}\lettermural.exe"; Description: "{cm:LaunchProgram,Lettermural}"; Flags: nowait postinstall skipifsilent

[Code]
var
  Playing: Boolean;

function WasPlaying: Boolean;
begin
  Result := Playing;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Code: Integer;
begin
  Playing := CheckForMutexes('Lettermural');
  if Playing then begin
    ExtractTemporaryFile('lettermural.exe');
    if not Exec(ExpandConstant('{tmp}\lettermural.exe'), 'quit', '', SW_HIDE, ewWaitUntilTerminated, Code) or (Code <> 0) then
      Result := 'The running wallpaper does not end. Choose Quit in its menu beside the clock, then try again.';
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Order: String;
  Code: Integer;
begin
  if CurUninstallStep = usUninstall then begin
    Order := 'remove';
    // Without an answer, as in a silent run, they stay.
    if SuppressibleMsgBox('Also delete your settings and converted wallpapers? Your original pictures and videos stay in any case.', mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES then
      Order := Order + ' --all';
    Exec(ExpandConstant('{app}\lettermural.exe'), Order, '', SW_HIDE, ewWaitUntilTerminated, Code);
  end;
end;
