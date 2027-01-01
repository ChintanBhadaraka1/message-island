; The setup file for Windows. It installs for this person only, without an administrator password. Build: makensis -DAPP=<message-island.exe> -DLICENCES=<Licences.txt> -DVERSION=<1.0.0> -DOUT=<setup.exe> windows.nsi
Unicode true
ManifestDPIAware true
ManifestSupportedOS Win10
RequestExecutionLevel user
SetCompressor /SOLID lzma
!include LogicLib.nsh
!include x64.nsh
!include MUI2.nsh

!define NAME "Message Island"
!define EXE "Message Island.exe"
!define ENTRY "Software\Microsoft\Windows\CurrentVersion\Uninstall\MessageIsland"
!define RUN "Software\Microsoft\Windows\CurrentVersion\Run"
!define RUN_NAME "local.message.island"
!define RUN_OK "Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run"

Name "${NAME}"
OutFile "${OUT}"
InstallDir "$LOCALAPPDATA\Programs\message-island"
BrandingText "${NAME} ${VERSION}"
AutoCloseWindow true
ShowInstDetails nevershow
ShowUninstDetails nevershow

!define MUI_ICON "icon.ico"
!define MUI_UNICON "icon.ico"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "${NAME}"
VIAddVersionKey "FileDescription" "${NAME} setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "MIT licence"

; Asks a running island to save its settings and quit, and waits until its file is free.
!macro CloseIsland
  StrCpy $1 0
  ${Do}
    FindWindow $0 "MessageIslandWindow"
    ${If} $0 = 0
      ${ExitDo}
    ${EndIf}
    SendMessage $0 ${WM_CLOSE} 0 0 /TIMEOUT=1000
    Sleep 250
    IntOp $1 $1 + 1
  ${LoopUntil} $1 > 24
  Sleep 400
!macroend

Section
  ${IfNot} ${RunningX64}
    MessageBox MB_ICONSTOP "Message Island needs 64-bit Windows 10 or 11." /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
  !insertmacro CloseIsland
  SetOutPath "$INSTDIR"
  ClearErrors
  File "/oname=${EXE}" "${APP}"
  ${If} ${Errors}
    MessageBox MB_ICONSTOP "The old version is still in use. Quit Message Island and open this file again." /SD IDOK
    SetErrorLevel 3
    Quit
  ${EndIf}
  File "/oname=Licences.txt" "${LICENCES}"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortcut "$SMPROGRAMS\${NAME}.lnk" "$INSTDIR\${EXE}" "" "$INSTDIR\${EXE}" 0 SW_SHOWNORMAL "" "Teams messages in a small island (unofficial)"
  WriteRegStr HKCU "${ENTRY}" "DisplayName" "${NAME}"
  WriteRegStr HKCU "${ENTRY}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${ENTRY}" "DisplayIcon" "$INSTDIR\${EXE}"
  WriteRegStr HKCU "${ENTRY}" "Publisher" "ChintanBhadaraka1"
  WriteRegStr HKCU "${ENTRY}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${ENTRY}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKCU "${ENTRY}" "QuietUninstallString" '"$INSTDIR\Uninstall.exe" /S'
  WriteRegStr HKCU "${ENTRY}" "URLInfoAbout" "https://chintanbhadaraka1.github.io/message-island/"
  WriteRegDWORD HKCU "${ENTRY}" "NoModify" 1
  WriteRegDWORD HKCU "${ENTRY}" "NoRepair" 1
  SectionGetSize 0 $0
  WriteRegDWORD HKCU "${ENTRY}" "EstimatedSize" $0
  ${IfNot} ${Silent}
    Exec '"$INSTDIR\${EXE}"'
  ${EndIf}
SectionEnd

; The settings go too: they hold nothing but choices.
Section Uninstall
  !insertmacro CloseIsland
  Delete "$INSTDIR\${EXE}"
  Delete "$INSTDIR\Licences.txt"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$APPDATA\message-island\settings.txt"
  Delete "$APPDATA\message-island\chosen.txt"
  Delete "$APPDATA\message-island\report.txt"
  RMDir "$APPDATA\message-island"
  Delete "$SMPROGRAMS\${NAME}.lnk"
  DeleteRegValue HKCU "${RUN}" "${RUN_NAME}"
  DeleteRegValue HKCU "${RUN_OK}" "${RUN_NAME}"
  DeleteRegKey HKCU "${ENTRY}"
SectionEnd
