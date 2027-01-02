; Installer of the Rust edition. Made by package.ps1: makensis /DVERSION=x.y.z /DSTAGE=folder /DOUT=file installer.nsi
; What the person sees is setup\ (Rust), which carries this one at its end and runs it with /S, also to uninstall (Remove.exe); the
; pages here only show where no other window can be drawn.
; It is also the update of the Electron edition, whose updater runs it with "--updated --force-run": only the progress shows.
Unicode true
!include MUI2.nsh
!include x64.nsh
!include FileFunc.nsh
!include LogicLib.nsh
Name "DarkHub"
OutFile "${OUT}"
RequestExecutionLevel admin
SetCompressor /SOLID lzma
; Fixed folder, with no page to change it: the uninstaller removes it whole, and only administrators may write to it.
; The same one as the Electron edition, so pinned icons and shortcuts keep working.
InstallDir "$PROGRAMFILES64\DarkHub"
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\DarkHubNative"
; the Electron edition: electron-builder makes this identifier from com.darkhub.app
!define OLD "3eea02c0-2d23-57c5-afc2-9067f1c4c03c"
!define OLDKEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\${OLD}"
!define OLDTASK "DarkHub Suite Autostart"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"
!define MUI_ICON "..\build\icon.ico"
!define MUI_UNICON "..\build\icon.ico"
!define MUI_WELCOMEFINISHPAGE_BITMAP "installer-side.bmp"
; as administrator, like this installer: the program would only ask Windows again
!define MUI_FINISHPAGE_RUN "$INSTDIR\DarkHub.exe"
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipOnUpdate
!insertmacro MUI_PAGE_LICENSE "..\LICENSE"
!insertmacro MUI_PAGE_INSTFILES
!define MUI_PAGE_CUSTOMFUNCTION_PRE SkipOnUpdate
!insertmacro MUI_PAGE_FINISH
!define MUI_UNCONFIRMPAGE_TEXT_TOP "$(KEEPS)"
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "PortugueseBR"
!insertmacro MUI_LANGUAGE "English"
LangString SWAP ${LANG_PORTUGUESEBR} "Trocando a versão anterior. Suas configurações e senhas ficam."
LangString SWAP ${LANG_ENGLISH} "Replacing the previous version. Your settings and passwords stay."
LangString BUSY ${LANG_PORTUGUESEBR} "Os arquivos do DarkHub estão em uso. Feche o DarkHub, os navegadores e os jogos e tente de novo."
LangString BUSY ${LANG_ENGLISH} "The files of DarkHub are in use. Close DarkHub, the browsers and the games and try again."

LangString WORKING ${LANG_PORTUGUESEBR} "O DarkHub está no meio de um trabalho, como uma cópia, um download ou uma instalação. Espere terminar e clique em Repetir. Nada foi alterado."
LangString WORKING ${LANG_ENGLISH} "DarkHub is in the middle of some work, such as a copy, a download or an installation. Wait for it to end and click Retry. Nothing was changed."
LangString KEEPS ${LANG_PORTUGUESEBR} "O DarkHub sai deste PC. Senhas, configurações e registros para desfazer ficam em %APPDATA%\DarkHub Native; quarentena e cópias da limpeza, em %ProgramData%, nas pastas DarkHub-. Recupere antes o que quiser e apague-as depois, se não quiser mais nada."
LangString KEEPS ${LANG_ENGLISH} "DarkHub leaves this PC. Passwords, settings and undo records stay in %APPDATA%\DarkHub Native; quarantine and cleaning copies, in %ProgramData%, in the DarkHub- folders. Restore what you want first, and delete them afterwards if you want nothing kept."

Var OldDir
Var OldExe
Var OldUninstaller
Var Updating
; What is out of its place: 0 nothing, 1 the old version (in .old), 2 also pieces of the new one, in the folder of DarkHub
Var Owed

!macro Has FLAG OUT
  ${GetParameters} $R0
  ClearErrors
  ${GetOptions} $R0 "${FLAG}" $R1
  StrCpy ${OUT} 1
  ${If} ${Errors}
    StrCpy ${OUT} 0
  ${EndIf}
  ClearErrors
!macroend

; The program holds this object while it does something that closing would cut (core/src/proc.rs), also when another
; person who is signed in opened it. One that may not be opened (error 5) exists too. The first alpha had it as Local.
!macro WaitWork
  ${Do}
    System::Call 'kernel32::OpenMutexW(i 0x100000, i 0, w "Global\DarkHubNative.Busy") p.R8 ?e'
    Pop $R9
    ${If} $R8 P= 0
    ${AndIf} $R9 != 5
      System::Call 'kernel32::OpenMutexW(i 0x100000, i 0, w "Local\DarkHubNative.Busy") p.R8 ?e'
      Pop $R9
    ${EndIf}
    ${If} $R8 P<> 0
      System::Call 'kernel32::CloseHandle(p R8)'
    ${ElseIf} $R9 != 5
      ${ExitDo}
    ${EndIf}
    ${If} ${Cmd} `MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(WORKING)" /SD IDCANCEL IDCANCEL`
      SetErrorLevel 2
      Abort
    ${EndIf}
  ${Loop}
!macroend

Function .onInit
  !insertmacro WaitWork
  !insertmacro Has "--updated" $Updating
  ${If} $Updating == 1
    SetAutoClose true
  ${EndIf}
FunctionEnd

Function SkipOnUpdate
  ${If} $Updating == 1
    Abort
  ${EndIf}
FunctionEnd

; Only what runs from this folder. It is asked to close and gets SECONDS to leave by itself: the program gives back the
; temporary settings of low latency on the way out, the file explorer ends the copy it is making, and the helper of the
; sensors gives the fans back to the motherboard.
!macro Close DIR SECONDS
  System::Call 'kernel32::OpenEventW(i 2, i 0, w "Local\DarkHubNative.Quit") p.R8'
  ${If} $R8 P<> 0
    System::Call 'kernel32::SetEvent(p R8)'
    System::Call 'kernel32::CloseHandle(p R8)'
  ${EndIf}
  ; sysnative: this installer is 32-bit, and the 32-bit PowerShell cannot see where a 64-bit program runs from
  nsExec::Exec `$WINDIR\sysnative\WindowsPowerShell\v1.0\powershell.exe -NoProfile -NonInteractive -Command "$$d='${DIR}\'; function Get-Ours { Get-Process | Where-Object { $$_.Path -and $$_.Path.StartsWith($$d, 'OrdinalIgnoreCase') } }; Get-Ours | Where-Object Name -eq 'DarkHubFiles' | ForEach-Object { $$null = $$_.CloseMainWindow() }; for ($$i=0; $$i -lt ${SECONDS} -and (Get-Ours | Where-Object Name -in 'DarkHub','DarkHubFiles','DarkHub.HwSensors'); $$i++) { Start-Sleep 1 }; Get-Ours | Stop-Process -Force"`
  Pop $0
  Sleep 500
!macroend

; What is in folder $4 goes to folder $5. $6 is 1 when something did not.
Function MoveAll
  StrCpy $6 0
  CreateDirectory "$5"
  FindFirst $7 $8 "$4\*.*"
  ${DoWhile} $8 != ""
    ${If} $8 != "."
    ${AndIf} $8 != ".."
      ClearErrors
      Rename "$4\$8" "$5\$8"
      ${If} ${Errors}
        StrCpy $6 1
        ${ExitDo}
      ${EndIf}
    ${EndIf}
    FindNext $7 $8
  ${Loop}
  FindClose $7
FunctionEnd
!macro MoveAll FROM TO
  StrCpy $4 "${FROM}"
  StrCpy $5 "${TO}"
  Call MoveAll
!macroend
; The old version goes back to its place. What did not go now is tried again: until then .old is the only copy of it.
Function GoBack
  ${If} $Owed == 2
    !insertmacro MoveAll "$INSTDIR" "$INSTDIR.new"
    ${If} $6 == 0
      StrCpy $Owed 1
    ${EndIf}
  ${EndIf}
  ${If} $Owed == 1
    !insertmacro MoveAll "$INSTDIR.old" "$INSTDIR"
    ${If} $6 == 0
      RMDir "$INSTDIR.old"
      StrCpy $Owed 0
    ${EndIf}
  ${EndIf}
FunctionEnd

Section
  SetRegView 64
  SetShellVarContext all
  ; everything is on the disk before anything that works is touched
  RMDir /r "$INSTDIR.new"
  SetOutPath "$INSTDIR.new"
  ClearErrors
  File /r "${STAGE}\*"
  WriteUninstaller "$INSTDIR.new\Uninstall.exe"
  ${If} ${Errors}
    SetOutPath "$TEMP"
    RMDir /r "$INSTDIR.new"
    SetErrorLevel 2
    Abort
  ${EndIf}
  SetOutPath "$TEMP"
  ; the commands below only go to the details list
  SetDetailsPrint textonly
  DetailPrint "$(SWAP)"
  SetDetailsPrint listonly

  ; unpacking took a while
  !insertmacro WaitWork

  ; the Electron edition: its uninstaller keeps the user's data, which this edition reads on its first start
  ReadRegStr $OldUninstaller HKLM "${OLDKEY}" "UninstallString"
  ReadRegStr $OldDir HKLM "Software\${OLD}" "InstallLocation"
  StrCpy $OldExe "$OldDir\Uninstall DarkHub.exe"
  ${If} $OldUninstaller != ""
  ${AndIf} $OldDir != ""
  ${AndIf} ${FileExists} "$OldExe"
    DetailPrint "DarkHub (Electron): $OldDir"
    !insertmacro Close "$OldDir" 20
    ; started from a copy, or it could not delete its own folder; --updated keeps the low latency layer
    nsExec::Exec '$WINDIR\sysnative\schtasks.exe /Query /TN "${OLDTASK}"'
    Pop $3
    InitPluginsDir
    CopyFiles /SILENT "$OldExe" "$PLUGINSDIR\old.exe"
    ExecWait '"$PLUGINSDIR\old.exe" /S /KEEP_APP_DATA /allusers --updated _?=$OldDir' $1
    DetailPrint "DarkHub (Electron): $1"
    ; its start with Windows was a task (asked about before the program went away)
    ${If} $3 == 0
      nsExec::Exec '$WINDIR\sysnative\schtasks.exe /Delete /TN "${OLDTASK}" /F'
      Pop $0
      WriteRegStr HKCU "${RUN}" "DarkHub Native" '"$INSTDIR\DarkHub.exe" --tray'
    ${EndIf}
  ${EndIf}

  ; the first builds of this edition had their own folder
  ${If} ${FileExists} "$PROGRAMFILES64\DarkHub Native\DarkHub.exe"
    !insertmacro Close "$PROGRAMFILES64\DarkHub Native" 5
    RMDir /r "$PROGRAMFILES64\DarkHub Native"
    Delete "$SMPROGRAMS\DarkHub (Rust).lnk"
    ReadRegStr $0 HKCU "${RUN}" "DarkHub Native"
    ${If} $0 != ""
      WriteRegStr HKCU "${RUN}" "DarkHub Native" '"$INSTDIR\DarkHub.exe" --tray'
    ${EndIf}
  ${EndIf}

  ; the version in use only steps aside, whole, and comes back if the new one cannot take its place
  StrCpy $2 0
  StrCpy $Owed 0
  ${Do}
    !insertmacro Close "$INSTDIR" 10
    ${If} $Owed != 0
      Call GoBack
    ${EndIf}
    ${If} $Owed == 0
      ${If} ${FileExists} "$INSTDIR\*.*"
        ${If} ${FileExists} "$INSTDIR.old\*.*"
          !insertmacro Close "$INSTDIR.old" 0
          RMDir /r "$INSTDIR.old"
        ${EndIf}
        ClearErrors
        Rename "$INSTDIR" "$INSTDIR.old"
        ${IfNot} ${Errors}
          StrCpy $Owed 1
        ${EndIf}
      ${Else}
        ClearErrors
      ${EndIf}
      ${IfNot} ${Errors}
        Rename "$INSTDIR.new" "$INSTDIR"
        ${IfNot} ${Errors}
          ${ExitDo}
        ${EndIf}
        ${If} $Owed == 1
          ClearErrors
          Rename "$INSTDIR.old" "$INSTDIR"
          ${IfNot} ${Errors}
            StrCpy $Owed 0
          ${EndIf}
        ${EndIf}
      ${EndIf}
    ${EndIf}
    IntOp $2 $2 + 1
    ; a program opened from DarkHub 0.9 (a browser, a game) works in this folder, and it cannot change its name until that
    ; program ends. What is inside can: it goes piece by piece, and comes back if one of them does not
    ${If} $2 >= 2
    ${AndIf} $Owed == 0
    ${AndIf} ${FileExists} "$INSTDIR\*.*"
    ${AndIfNot} ${FileExists} "$INSTDIR.old\*.*"
      StrCpy $Owed 1
      !insertmacro MoveAll "$INSTDIR" "$INSTDIR.old"
      ${If} $6 == 0
        StrCpy $Owed 2
        !insertmacro MoveAll "$INSTDIR.new" "$INSTDIR"
        ${If} $6 == 0
          RMDir "$INSTDIR.new"
          ${ExitDo}
        ${EndIf}
      ${EndIf}
      Call GoBack
    ${EndIf}
    ; there is no version to go back to (the Electron edition has left, or it is the first time): what a program is reading
    ; can be copied, if not moved
    ${If} $2 >= 4
    ${AndIf} $Owed == 0
    ${AndIfNot} ${FileExists} "$INSTDIR\DarkHub.exe"
      ClearErrors
      CreateDirectory "$INSTDIR"
      CopyFiles /SILENT "$INSTDIR.new\*.*" "$INSTDIR"
      ${IfNot} ${Errors}
        RMDir /r "$INSTDIR.new"
        ${ExitDo}
      ${EndIf}
    ${EndIf}
    ; while something of the old version is out of its place, putting it back is worth the wait
    ${If} $2 >= 5
    ${AndIf} $Owed == 0
    ${OrIf} $2 >= 30
      ${If} $Owed != 0
        CreateDirectory "$INSTDIR"
        CopyFiles /SILENT "$INSTDIR.old\*.*" "$INSTDIR"
      ${EndIf}
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(BUSY)" /SD IDCANCEL IDRETRY again
      RMDir /r "$INSTDIR.new"
      SetErrorLevel 2
      Abort
      again:
      StrCpy $2 0
    ${EndIf}
    Sleep 1000
  ${Loop}
  ; Windows may hold the old program for some seconds after it ended
  ${For} $2 1 20
    RMDir /r "$INSTDIR.old"
    ${IfNot} ${FileExists} "$INSTDIR.old\*.*"
      ${ExitFor}
    ${EndIf}
    Sleep 500
  ${Next}

  CreateShortcut "$SMPROGRAMS\DarkHub.lnk" "$INSTDIR\DarkHub.exe"
  CreateShortcut "$SMPROGRAMS\DarkHub Files.lnk" "$INSTDIR\DarkHubFiles.exe"
  ReadRegStr $0 HKLM "${KEY}" "DisplayVersion"
  ; on an update a desktop icon the user deleted does not come back
  ${If} $0 == ""
  ${OrIf} $OldUninstaller != ""
    CreateShortcut "$DESKTOP\DarkHub.lnk" "$INSTDIR\DarkHub.exe"
  ${EndIf}
  WriteRegStr HKLM "${KEY}" "DisplayName" "DarkHub Suite"
  WriteRegStr HKLM "${KEY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKLM "${KEY}" "Publisher" "Pokeralho"
  WriteRegStr HKLM "${KEY}" "DisplayIcon" "$INSTDIR\DarkHub.exe"
  WriteRegStr HKLM "${KEY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKLM "${KEY}" "UninstallString" '"$INSTDIR\Remove.exe" --uninstall'
  WriteRegStr HKLM "${KEY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  ; darkhub:// links, where only administrators write: the program runs as one. The Electron edition registered it per
  ; user, and that place would win
  WriteRegStr HKLM "Software\Classes\darkhub" "" "URL:darkhub"
  WriteRegStr HKLM "Software\Classes\darkhub" "URL Protocol" ""
  WriteRegStr HKLM "Software\Classes\darkhub\shell\open\command" "" '"$INSTDIR\DarkHub.exe" "%1"'
  DeleteRegKey HKCU "Software\Classes\darkhub"
  ; the old uninstaller can stop half way (somebody opened the program): its folder is gone, so its entry goes too
  ${If} $OldDir != ""
  ${AndIfNot} ${FileExists} "$OldExe"
    DeleteRegKey HKLM "${OLDKEY}"
    DeleteRegKey HKLM "Software\${OLD}"
  ${EndIf}
  ; same path, new icon: without this the taskbar keeps showing the old one
  System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0x1000, p 0, p 0)'
SectionEnd

Function .onInstSuccess
  !insertmacro Has "--force-run" $0
  ${If} $0 == 1
    Exec '"$INSTDIR\DarkHub.exe"'
  ${EndIf}
FunctionEnd
; the program closed itself for the update: the version that stayed opens again
Function .onInstFailed
  !insertmacro Has "--force-run" $0
  ${If} $0 == 1
  ${AndIf} ${FileExists} "$INSTDIR\DarkHub.exe"
    Exec '"$INSTDIR\DarkHub.exe"'
  ${EndIf}
FunctionEnd

Section Uninstall
  SetRegView 64
  SetShellVarContext all
  !insertmacro WaitWork
  !insertmacro Close "$INSTDIR" 10
  ; the files step aside whole before anything leaves Windows: with one in use DarkHub stays as it was, entry included
  SetOutPath "$TEMP"
  StrCpy $2 0
  ${DoWhile} ${FileExists} "$INSTDIR\*.*"
    RMDir /r "$INSTDIR.old"
    ClearErrors
    Rename "$INSTDIR" "$INSTDIR.old"
    ${IfNot} ${Errors}
      ${ExitDo}
    ${EndIf}
    IntOp $2 $2 + 1
    ${If} $2 >= 5
      MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(BUSY)" /SD IDCANCEL IDRETRY +3
      SetErrorLevel 2
      Abort
      StrCpy $2 0
    ${EndIf}
    !insertmacro Close "$INSTDIR.old" 0
    !insertmacro Close "$INSTDIR" 0
    Sleep 1000
  ${Loop}
  ; low latency may have been on: its temporary settings go back. The browsers also stop calling the vault, which would
  ; not come back by itself: only now, when nothing stops the removal any more
  nsExec::Exec /TIMEOUT=150000 '"$INSTDIR.old\DarkHub.exe" --give-back'
  Pop $0
  Delete "$SMPROGRAMS\DarkHub.lnk"
  Delete "$SMPROGRAMS\DarkHub Files.lnk"
  Delete "$DESKTOP\DarkHub.lnk"
  DeleteRegKey HKLM "${KEY}"
  DeleteRegValue HKCU "${RUN}" "DarkHub Native"
  DeleteRegValue HKCU "${RUN}" "DarkHub Desk"
  ; one for each account of the PC that asked for it (app/src/shell.rs)
  nsExec::Exec `$WINDIR\sysnative\WindowsPowerShell\v1.0\powershell.exe -NoProfile -NonInteractive -Command "Get-ScheduledTask -TaskName 'DarkHub Autostart*' | Unregister-ScheduledTask -Confirm:$$false"`
  Pop $0
  DeleteRegKey HKLM "Software\Classes\darkhub"
  DeleteRegValue HKLM "SOFTWARE\Khronos\Vulkan\ImplicitLayers" "$PROGRAMFILES64\DarkHubVkLayer\VkLayer_KORTHOS_LowLatency.json"
  RMDir /r "$PROGRAMFILES64\DarkHubVkLayer"
  RMDir /r /REBOOTOK "$PROGRAMFILES64\DarkHubPointer"
  ; what the installer asked (core/src/choices.rs) goes, so that a new installation asks again and nobody gets the answers of
  ; another time. Only here: an update never runs this section. $APPDATA is the ProgramData with "all" (above). Not with /r,
  ; and not through a link: before the installer made the folder, anybody could have left one there that points elsewhere
  System::Call 'kernel32::GetFileAttributesW(w "$APPDATA\DarkHub-Choices") i.R0'
  IntOp $R0 $R0 & 0x400
  ${If} $R0 = 0
    Delete "$APPDATA\DarkHub-Choices\choices.json"
  ${EndIf}
  RMDir "$APPDATA\DarkHub-Choices"
  ; settings, vault and undo records in %APPDATA% stay
  ${For} $2 1 20
    RMDir /r "$INSTDIR.old"
    ${IfNot} ${FileExists} "$INSTDIR.old\*.*"
      ${ExitFor}
    ${EndIf}
    Sleep 500
  ${Next}
  ; what Windows still holds goes when it restarts
  ${If} ${FileExists} "$INSTDIR.old\*.*"
    RMDir /r /REBOOTOK "$INSTDIR.old"
  ${EndIf}
SectionEnd
