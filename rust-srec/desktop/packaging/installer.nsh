; Additions to electron-builder's installer (`nsis.include`). The uninstaller is
; compiled from this file too, with BUILD_UNINSTALLER defined.
!include LogicLib.nsh

!define SHELL_FILE "rust-srec-desktop.exe"
!define HOST_FILE "resources\rust-srec-desktop-host.exe"
!define AUTOSTART_KEY "Software\Microsoft\Windows\CurrentVersion\Run"
!define AUTOSTART_NAME "rust-srec"
!define LINK_KEY "Software\Classes\rust-srec"
; The app gives its recordings two minutes. In half seconds.
!define QUIT_LIMIT 270

; Versions up to 0.9 came with two other installers, one of them per user. The
; other one's product code is found by the upgrade code that this app's MSI has
; as well.
!define OLD_KEY "Software\hua0512\rust-srec"
!define OLD_UNINSTALL_KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\rust-srec"
!define MSI_UPGRADE_CODE "{BB411D4A-88A4-50A6-A338-4F68D719A276}"

Var appDir
Var appRuns
!ifndef BUILD_UNINSTALLER
  Var isUpgrade
  Var hadDesktopLink
  Var autostart
!endif

!macro failSetup
  SetErrorLevel 2
  Quit
!macroend

; Comes after the languages and the folders of the plugins, which the texts and
; `nsProcess` need.
!macro customHeader
  LangString quitApp ${LANG_ENGLISH} "Rust-Srec is running. Click OK to quit it. It finishes its recordings first, which can take two minutes."
  LangString quitApp ${LANG_SIMPCHINESE} "Rust-Srec 正在运行。点击“确定”退出它。它会先完成录制，最多需要两分钟。"
  LangString quitWait ${LANG_ENGLISH} "Rust-Srec is finishing its recordings..."
  LangString quitWait ${LANG_SIMPCHINESE} "Rust-Srec 正在完成录制..."
  LangString quitFailed ${LANG_ENGLISH} "Rust-Srec is still running. Quit it from its tray icon, then click Retry."
  LangString quitFailed ${LANG_SIMPCHINESE} "Rust-Srec 仍在运行。请从托盘图标退出它，然后点击“重试”。"
  !ifndef BUILD_UNINSTALLER
    LangString replaceMsi ${LANG_ENGLISH} "Rust-Srec is already installed for all users of this computer. Setup removes that version first, and Windows asks for your permission. Your settings and recordings stay."
    LangString replaceMsi ${LANG_SIMPCHINESE} "此计算机上已为所有用户安装了 Rust-Srec。安装程序会先移除该版本，Windows 会请求您的许可。您的设置和录像会保留。"
    LangString removeFailed ${LANG_ENGLISH} "The installed version of Rust-Srec could not be removed. Uninstall it in the Windows settings, then run Setup again. Keep the box for deleting the app data unchecked."
    LangString removeFailed ${LANG_SIMPCHINESE} "无法移除已安装的 Rust-Srec。请在 Windows 设置中卸载它，然后重新运行安装程序。请勿勾选删除应用数据的选项。"

    ; Next to one for all users, this one would be a second app.
    Function removeMsiVersion
      System::Call 'msi::MsiEnumRelatedProducts(t "${MSI_UPGRADE_CODE}", i 0, i 0, t .R1) i .R0'
      ${If} $R0 <> 0
        Return
      ${EndIf}
      StrCpy $isUpgrade "1"
      ; Its link is on the desktop of all users.
      SetShellVarContext all
      ${If} ${FileExists} "$DESKTOP\${SHORTCUT_NAME}.lnk"
        StrCpy $hadDesktopLink "1"
      ${EndIf}
      SetShellVarContext current
      MessageBox MB_OKCANCEL|MB_ICONINFORMATION "$(replaceMsi)" /SD IDOK IDOK check
      Quit

      check:
      ${nsProcess::FindProcess} "${SHELL_FILE}" $R0
      ${If} $R0 == 0
        MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(quitFailed)" /SD IDCANCEL IDRETRY check
        !insertmacro failSetup
      ${EndIf}

      ${If} ${Silent}
        StrCpy $R2 "/qn"
      ${Else}
        StrCpy $R2 "/passive"
      ${EndIf}
      ClearErrors
      ExecWait '"$SYSDIR\msiexec.exe" /x $R1 $R2 /norestart' $R0
      ; 3010: some files go at the next start of Windows.
      ${If} ${Errors}
      ${OrIf} $R0 <> 0
      ${AndIf} $R0 <> 3010
        MessageBox MB_OK|MB_ICONSTOP "$(removeFailed)" /SD IDOK
        !insertmacro failSetup
      ${EndIf}
    FunctionEnd
  !endif
!macroend

; RESULT is "1" while the program FILE runs: nobody can write to its file then.
!macro isRunning RESULT FILE
  StrCpy ${RESULT} "0"
  ${If} ${FileExists} "${FILE}"
    ClearErrors
    FileOpen ${RESULT} "${FILE}" a
    ${If} ${Errors}
      StrCpy ${RESULT} "1"
    ${Else}
      FileClose ${RESULT}
      StrCpy ${RESULT} "0"
    ${EndIf}
  ${EndIf}
!macroend

!macro defineQuitApp PREFIX
  Function ${PREFIX}checkApp
    !insertmacro isRunning $appRuns "$appDir\${SHELL_FILE}"
    ${If} $appRuns == "0"
      !insertmacro isRunning $appRuns "$appDir\${HOST_FILE}"
    ${EndIf}
  FunctionEnd

  ; Has the app in $appDir quit. Ending its processes instead would break off
  ; its recordings.
  Function ${PREFIX}quitApp
    Call ${PREFIX}checkApp
    ${If} $appRuns == "0"
      Return
    ${EndIf}
    MessageBox MB_OKCANCEL|MB_ICONINFORMATION "$(quitApp)" /SD IDOK IDOK +2
    Quit
    SetDetailsPrint textonly
    DetailPrint "$(quitWait)"
    SetDetailsPrint none

    ask:
    Exec '"$appDir\${SHELL_FILE}" --quit'
    ${For} $R9 1 ${QUIT_LIMIT}
      Sleep 500
      Call ${PREFIX}checkApp
      ${If} $appRuns == "0"
        Return
      ${EndIf}
    ${Next}
    MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(quitFailed)" /SD IDCANCEL IDRETRY ask
    !insertmacro failSetup
  FunctionEnd
!macroend

!ifdef BUILD_UNINSTALLER
  !insertmacro defineQuitApp "un."

  !macro customCheckAppRunning
    StrCpy $appDir $INSTDIR
    Call un.quitApp
  !macroend

  ; The app itself wrote both of these.
  !macro customUnInstall
    ${IfNot} ${isUpdated}
      ReadRegStr $0 HKCU "${LINK_KEY}\shell\open\command" ""
      ${If} $0 == '"$INSTDIR\${SHELL_FILE}" "%1"'
        DeleteRegKey HKCU "${LINK_KEY}"
      ${EndIf}
      DeleteRegValue HKCU "${AUTOSTART_KEY}" "${AUTOSTART_NAME}"
    ${EndIf}
  !macroend
!else
  !insertmacro defineQuitApp ""

  Function removeOldVersion
    ReadRegStr $appDir HKCU "${OLD_UNINSTALL_KEY}" InstallLocation
    ; It is stored in quotes.
    StrCpy $appDir $appDir -1 1
    ${IfNot} ${FileExists} "$appDir\uninstall.exe"
      Return
    ${EndIf}
    StrCpy $isUpgrade "1"

    ; This version does not know `--quit`, and its uninstaller just ends it.
    ${IfNot} ${Silent}
      check:
      !insertmacro isRunning $appRuns "$appDir\${SHELL_FILE}"
      ${If} $appRuns == "1"
        MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "$(quitFailed)" IDRETRY check
        Quit
      ${EndIf}
    ${EndIf}

    ; From a copy, it can delete its own file and ExecWait waits for it.
    CopyFiles /SILENT "$appDir\uninstall.exe" "$PLUGINSDIR\old-version.exe"
    ClearErrors
    ExecWait '"$PLUGINSDIR\old-version.exe" /S _?=$appDir' $R0
    ${If} ${Errors}
    ${OrIf} $R0 <> 0
    ${OrIf} ${FileExists} "$appDir\${SHELL_FILE}"
      MessageBox MB_OK|MB_ICONSTOP "$(removeFailed)" /SD IDOK
      !insertmacro failSetup
    ${EndIf}
    DeleteRegKey HKCU "${OLD_KEY}"
    DeleteRegKey /ifempty HKCU "Software\hua0512"
  FunctionEnd

  ; Per user only: the MSI is there for all users.
  !macro customInstallMode
    StrCpy $isForceCurrentInstall "1"
  !macroend

  ; The first thing that the installation does.
  !macro customCheckAppRunning
    StrCpy $isUpgrade "0"
    StrCpy $hadDesktopLink "0"
    ${If} ${FileExists} "$newDesktopLink"
      StrCpy $hadDesktopLink "1"
    ${EndIf}
    ; The uninstaller of the old version deletes it.
    ReadRegStr $autostart HKCU "${AUTOSTART_KEY}" "${AUTOSTART_NAME}"

    ${If} $perUserInstallationFolder != ""
      StrCpy $isUpgrade "1"
      StrCpy $appDir $perUserInstallationFolder
      Call quitApp
    ${EndIf}
    Call removeOldVersion
    Call removeMsiVersion
  !macroend

  !macro customInstall
    ${If} $autostart != ""
      StrCpy $0 $autostart "" -12
      ${If} $0 == " --minimized"
        StrCpy $0 '"$appExe" --minimized'
      ${Else}
        StrCpy $0 '"$appExe"'
      ${EndIf}
      WriteRegStr HKCU "${AUTOSTART_KEY}" "${AUTOSTART_NAME}" "$0"
    ${EndIf}

    ; An upgrade does not bring back what the user has deleted.
    ${If} $isUpgrade == "1"
    ${AndIf} $hadDesktopLink == "0"
      WinShell::UninstShortcut "$newDesktopLink"
      Delete "$newDesktopLink"
    ${EndIf}

    ; A copy of this installer, for an updater that the app does not use.
    Delete "$LOCALAPPDATA\${APP_INSTALLER_STORE_FILE}"
    ${StdUtils.GetParentPath} $0 "$LOCALAPPDATA\${APP_INSTALLER_STORE_FILE}"
    RMDir "$0"
  !macroend
!endif
