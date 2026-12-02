; Build with Inno Setup 6 after `cargo build --profile dist -p omamic` (MSVC) and
; `packaging/fetch-model.sh target/model`. CI passes /DAppVersion=X.Y.Z.
#ifndef AppVersion
  #define AppVersion "0.5.0"
#endif
#ifndef BinDir
  #define BinDir "..\..\target\dist"
#endif
#ifndef DriverDir
  #define DriverDir "..\..\drivers\windows\omamic-vad\dist"
#endif
[Setup]
AppId=omamic
AppName=omamic
AppVersion={#AppVersion}
DefaultDirName={autopf}\omamic
UsePreviousAppDir=no
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\..\dist
OutputBaseFilename=omamic-setup-{#AppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
CloseApplications=no
RestartApplications=no
ChangesEnvironment=yes
UninstallDisplayIcon={app}\omamic.exe
[Files]
Source: "{#BinDir}\omamic.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\omamicw.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#BinDir}\omamic-drvinst.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#DriverDir}\omamic-vad.sys"; DestDir: "{app}\driver"; Flags: ignoreversion
Source: "{#DriverDir}\omamic-vad.inf"; DestDir: "{app}\driver"; Flags: ignoreversion
Source: "{#DriverDir}\omamic-vad.cat"; DestDir: "{app}\driver"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\..\target\model\DeepFilterNet3_onnx.tar.gz"; DestDir: "{app}"
Source: "..\..\fastlane\metadata\android\en-US\images\icon.png"; DestDir: "{app}"; DestName: "omamic.png"
Source: "..\..\LICENSE"; DestDir: "{app}"
Source: "..\..\THIRD_PARTY_NOTICES"; DestDir: "{app}"
Source: "..\..\licenses\desktop.txt"; DestDir: "{app}"; DestName: "THIRD_PARTY_LICENSES.txt"
[Registry]
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "omamic"; ValueData: """{app}\omamicw.exe"""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\omamic"; Flags: uninsdeletekey dontcreatekey
Root: HKCU; Subkey: "Software\Classes\CLSID\{{BFD99F34-90AE-4D6D-A33A-6EB4D6FCC2A4}"; Flags: uninsdeletekey dontcreatekey
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Check: NotOnPath
[Run]
Filename: "{app}\omamic-drvinst.exe"; Parameters: "install ""{app}\driver\omamic-vad.inf"""; Flags: runhidden waituntilterminated skipifdoesntexist
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall add rule name=""omamic (UDP 47165)"" dir=in action=allow program=""{app}\omamic.exe"" protocol=UDP localport=47165 profile=private,domain"; Flags: runhidden waituntilterminated
Filename: "{app}\omamicw.exe"; Parameters: "--first-run"; Flags: nowait postinstall runasoriginaluser
[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/IM omamic.exe /F"; Flags: runhidden waituntilterminated; RunOnceId: "Stopomamicd"
Filename: "{app}\omamic-drvinst.exe"; Parameters: "uninstall"; Flags: runhidden waituntilterminated skipifdoesntexist; RunOnceId: "UninstallomamicVad"
Filename: "{sys}\netsh.exe"; Parameters: "advfirewall firewall delete rule name=""omamic (UDP 47165)"""; Flags: runhidden waituntilterminated; RunOnceId: "RemoveomamicFirewall"
[Code]
function PathPosition(Paths: String): Integer;
begin
  Result := Pos(';' + Uppercase(ExpandConstant('{app}')) + ';', ';' + Uppercase(Paths) + ';');
end;

function NotOnPath: Boolean;
var
  Paths: String;
begin
  Result := not RegQueryStringValue(HKCU, 'Environment', 'Path', Paths) or (PathPosition(Paths) = 0);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Paths: String;
  Position: Integer;
begin
  if (CurUninstallStep <> usUninstall) or not RegQueryStringValue(HKCU, 'Environment', 'Path', Paths) then
    exit;
  Position := PathPosition(Paths);
  if Position = 0 then
    exit;
  Paths := ';' + Paths + ';';
  Delete(Paths, Position, Length(ExpandConstant('{app}')) + 1);
  RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Copy(Paths, 2, Length(Paths) - 2));
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/IM omamic.exe /F', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  if ResultCode = 0 then
    Sleep(500);
  Result := '';
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if CurPageID = wpFinished then
    WizardForm.FinishedLabel.Caption :=
      'omamic is installed with the omamic Microphone virtual audio driver and starts in the background at sign-in.' + Chr(13) + Chr(10) + Chr(13) + Chr(10) +
      'To pair a phone, open omamic on the phone and scan the QR code shown on screen (or tap Pair new phone (QR)... from the system tray).' + Chr(13) + Chr(10) + Chr(13) + Chr(10) +
      'Select omamic Microphone in Discord, Google Meet, OBS, or any calling app.';
end;
