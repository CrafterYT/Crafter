; The installer (build spec, section 33.3). scripts\package.ps1 -Installer builds it.
; Crafter's entries in Windows are made by `bin\crafter.exe --entries`, the same code that
; Settings uses, so both agree on what is there.

#ifndef Version
  #error Give /DVersion=, /DSource= and /DOutput=
#endif

[Setup]
AppId={{6B1B7C55-0E0E-4F0B-9A55-6D0C0C1E4A71}
AppName=Crafter
AppVersion={#Version}
AppPublisher=Crafter
DefaultDirName={localappdata}\Programs\Crafter
; Per user. NextButtonClick offers more rights if a folder needs them.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=commandline
UsePreviousPrivileges=no
MinVersion=10.0.19044
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
DisableDirPage=no
DisableProgramGroupPage=yes
DirExistsWarning=no
AllowRootDirectory=no
UninstallDisplayIcon={app}\crafter.exe
OutputDir={#Output}
OutputBaseFilename=Crafter-{#Version}-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
ChangesEnvironment=no

[Tasks]
Name: "startmenu"; Description: "Shortcut in the Start menu"
Name: "desktop"; Description: "Shortcut on the desktop"; Flags: unchecked
Name: "menu"; Description: "Open with Crafter, in the right-click menu of folders (Windows 11: under Show more options)"
Name: "path"; Description: "The crafter command in terminals (open terminals need to be opened again)"
Name: "autostart"; Description: "Start Crafter with Windows, in the tray"; Flags: unchecked

[Files]
Source: "{#Source}\*"; DestDir: "{app}"; Excludes: "portable.flag"; Flags: ignoreversion recursesubdirs

[Run]
Filename: "{app}\bin\crafter.exe"; Parameters: "--entries {code:Entries}"; Flags: runhidden runasoriginaluser; StatusMsg: "Making shortcuts..."
Filename: "{app}\crafter.exe"; Description: "Start Crafter"; Flags: postinstall nowait skipifsilent runasoriginaluser

[UninstallRun]
Filename: "{app}\bin\crafter.exe"; Parameters: "--entries none"; Flags: runhidden; RunOnceId: "Entries"

[Code]
var
  Again: TInputOptionWizardPage;
  Leaving: Boolean;

{ Closes Setup without asking, because another program goes on. }
procedure Leave;
begin
  Leaving := True;
  WizardForm.Close;
end;

procedure CancelButtonClick(Page: Integer; var Cancel, Confirm: Boolean);
begin
  if Leaving then
    Confirm := False;
end;

function OldFolder: String;
var
  Key: String;
begin
  Key := 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{6B1B7C55-0E0E-4F0B-9A55-6D0C0C1E4A71}_is1';
  if not RegQueryStringValue(HKCU, Key, 'InstallLocation', Result) then
    if not RegQueryStringValue(HKLM64, Key, 'InstallLocation', Result) then
      Result := '';
end;

procedure InitializeWizard;
begin
  Again := CreateInputOptionPage(wpWelcome, 'Crafter is installed already',
    'In ' + OldFolder, 'What do you want to do?', True, False);
  Again.Add('Update to {#Version} with the new changes, and keep my settings');
  Again.Add('Update, and choose shortcuts and other options again');
  Again.Add('Uninstall Crafter');
  Again.SelectedValueIndex := 0;
end;

function ShouldSkipPage(Page: Integer): Boolean;
var
  Installed: Boolean;
begin
  Installed := OldFolder <> '';
  Result := False;
  if Page = Again.ID then
    Result := not Installed
  else if Installed and (Page = wpSelectDir) then
    Result := True
  else if Installed and (Page = wpSelectTasks) then
    Result := Again.SelectedValueIndex = 0;
end;

function HasFiles(Folder: String): Boolean;
var
  Found: TFindRec;
begin
  Result := False;
  if FindFirst(AddBackslash(Folder) + '*', Found) then
  try
    repeat
      if (Found.Name <> '.') and (Found.Name <> '..') then
        Result := True;
    until Result or not FindNext(Found);
  finally
    FindClose(Found);
  end;
end;

{ The folder itself or one above it belongs to a vault. }
function IsInVault(Folder: String): Boolean;
var
  Above: String;
begin
  Result := False;
  Folder := RemoveBackslashUnlessRoot(Folder);
  while not Result do
  begin
    Result := DirExists(AddBackslash(Folder) + '.obsidian')
      or FileExists(AddBackslash(Folder) + '.crafter-vault.json');
    Above := ExtractFileDir(Folder);
    if Above = Folder then
      Break;
    Folder := Above;
  end;
end;

function IsBelow(Folder, Parent: String): Boolean;
begin
  Parent := Lowercase(AddBackslash(Parent));
  Result := Pos(Parent, Lowercase(AddBackslash(Folder))) = 1;
end;

{ Creates nothing that stays. }
function CanWrite(Folder: String): Boolean;
var
  There, Above, Trial: String;
begin
  There := RemoveBackslashUnlessRoot(Folder);
  while not DirExists(There) do
  begin
    Above := ExtractFileDir(There);
    if (Above = There) or (Above = '') then
      Break;
    There := Above;
  end;
  Trial := AddBackslash(There) + 'crafter-setup-trial';
  Result := CreateDir(Trial);
  if Result then
    RemoveDir(Trial);
end;

{ Why Crafter cannot go there. Empty if it can. }
function Problem(Folder: String): String;
begin
  Result := '';
  if ExtractFileDir(RemoveBackslashUnlessRoot(Folder)) = RemoveBackslashUnlessRoot(Folder) then
    Result := 'Choose a folder, not a whole drive.'
  else if IsBelow(Folder, ExpandConstant('{win}')) then
    Result := 'This folder belongs to Windows.'
  else if IsInVault(Folder) then
    Result := 'This folder is in a vault. Crafter keeps programs and notes apart.'
  else if HasFiles(Folder) and not FileExists(AddBackslash(Folder) + 'crafter.exe') then
    Result := 'There are other files in this folder. Choose an empty or a new one.';
end;

{ A program that runs cannot be opened for writing. }
function IsRunning(Folder: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := False;
  Folder := AddBackslash(Folder) + 'crafter.exe';
  if FileExists(Folder) then
  try
    Stream := TFileStream.Create(Folder, fmOpenReadWrite);
    Stream.Free;
  except
    Result := True;
  end;
end;

function NextButtonClick(Page: Integer): Boolean;
var
  Code: Integer;
  Text, Remover: String;
begin
  Result := True;
  if (Page = Again.ID) and (OldFolder <> '') and (Again.SelectedValueIndex = 2) then
  begin
    Remover := AddBackslash(OldFolder) + 'unins000.exe';
    Result := False;
    if Exec(Remover, '', '', SW_SHOW, ewNoWait, Code) then
      Leave
    else
      MsgBox('The uninstaller is missing. Update Crafter first.', mbError, MB_OK);
  end
  else if (Page = Again.ID) and (OldFolder <> '') then
    while Result and IsRunning(OldFolder) do
      Result := MsgBox('Crafter is still open. Right-click its icon beside the clock and choose Exit, then try again.',
        mbError, MB_RETRYCANCEL) = IDRETRY
  else if (Page = wpSelectDir) and not WizardSilent then
  begin
    Text := Problem(WizardDirValue);
    if Text <> '' then
    begin
      MsgBox(Text, mbError, MB_OK);
      Result := False;
    end
    else if not CanWrite(WizardDirValue) then
    begin
      Result := False;
      if IsAdmin then
        MsgBox('This folder cannot be written to.', mbError, MB_OK)
      else if MsgBox('This folder needs admin rights. Go on as admin? With No you can choose another folder.',
        mbConfirmation, MB_YESNO) = IDYES then
        if ShellExec('runas', ExpandConstant('{srcexe}'),
          '/ALLUSERS /DIR="' + WizardDirValue + '"', '', SW_SHOW, ewNoWait, Code) then
          Leave;
    end;
  end;
end;

{ Also for silent installs, which have no pages. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := Problem(WizardDirValue);
  if (Result = '') and not CanWrite(WizardDirValue) then
    Result := 'This folder cannot be written to.';
end;

function Found(Name, Usual: String): Boolean;
begin
  Result := (FileSearch(Name, GetEnv('PATH')) <> '') or FileExists(ExpandConstant(Usual));
end;

function UpdateReadyMemo(Space, NewLine, UserInfo, Dir, SetupType, Components, Group, Tasks: String): String;
begin
  Result := Dir + NewLine + NewLine + Tasks + NewLine + NewLine + 'What Crafter works with:' + NewLine;
  if Found('claude.exe', '{%USERPROFILE}\.local\bin\claude.exe') then
    Result := Result + Space + 'Claude Code: found'
  else
    Result := Result + Space + 'Claude Code: missing. Agents need it: https://code.claude.com/docs/en/setup';
  Result := Result + NewLine;
  if Found('git.exe', '{commonpf64}\Git\cmd\git.exe') then
    Result := Result + Space + 'Git for Windows: found'
  else
    Result := Result + Space + 'Git for Windows: missing. Useful, but not needed: https://git-scm.com/download/win';
end;

function Entries(Param: String): String;
begin
  Result := '';
  if WizardIsTaskSelected('startmenu') then Result := Result + ',start-menu';
  if WizardIsTaskSelected('desktop') then Result := Result + ',desktop';
  if WizardIsTaskSelected('menu') then Result := Result + ',menu';
  if WizardIsTaskSelected('path') then Result := Result + ',path';
  if WizardIsTaskSelected('autostart') then Result := Result + ',autostart';
  if Result = '' then
    Result := 'none'
  else
    Delete(Result, 1, 1);
end;

function InitializeUninstall: Boolean;
begin
  Result := True;
  while Result and IsRunning(ExpandConstant('{app}')) do
    Result := SuppressibleMsgBox('Crafter is still open. Close it, also in the tray, then try again.',
      mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Config: String;
begin
  if (Step <> usPostUninstall)
    or (SuppressibleMsgBox('Also remove Crafter''s settings and data on this PC? Your vault stays in any case.',
      mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) <> IDYES) then
    Exit;
  { Only Crafter's own files: another program may use a folder with this name. }
  Config := ExpandConstant('{userappdata}\Crafter');
  DelTree(Config + '\*.toml', False, True, False);
  DelTree(Config + '\*.json', False, True, False);
  RemoveDir(Config);
  DelTree(ExpandConstant('{localappdata}\Crafter'), True, True, True);
end;
