; The Windows installer. It installs for the current user only, so it needs no
; administrator. Run it with /S to install without asking anything.
Unicode true
ManifestDPIAware true
!include MUI2.nsh
!include x64.nsh

Name "Halyard"
OutFile "..\dist\halyard-setup-${VERSION}.exe"
RequestExecutionLevel user
InstallDir "$LOCALAPPDATA\Programs\Halyard"
InstallDirRegKey HKCU "Software\Halyard" "Folder"
SetCompressor /SOLID lzma
BrandingText "Halyard ${VERSION}"
!define UNINSTALL "Software\Microsoft\Windows\CurrentVersion\Uninstall\Halyard"

VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Halyard"
VIAddVersionKey "FileDescription" "Halyard installer"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" ""

!define MUI_ICON "..\assets\icon.ico"
!define MUI_UNICON "..\assets\icon.ico"
!define MUI_COMPONENTSPAGE_NODESC
!define MUI_FINISHPAGE_RUN "$INSTDIR\halyard.exe"
!define MUI_FINISHPAGE_RUN_TEXT "Start Halyard"
!define MUI_UNCONFIRMPAGE_TEXT_TOP "This removes Halyard. Your systems, saved queries and SQL log stay in %APPDATA%\Halyard."
!insertmacro MUI_PAGE_COMPONENTS
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Windows won't replace a program while it runs.
!macro CLOSED un
Function ${un}WaitUntilClosed
  again:
  IfFileExists "$INSTDIR\halyard.exe" 0 done
  ClearErrors
  FileOpen $0 "$INSTDIR\halyard.exe" a
  IfErrors 0 free
  MessageBox MB_RETRYCANCEL|MB_ICONEXCLAMATION "Halyard is running. Close it, then choose Retry." /SD IDCANCEL IDRETRY again
  SetErrorLevel 2
  Abort "Halyard is still running."
  free:
  FileClose $0
  done:
FunctionEnd
!macroend
!insertmacro CLOSED ""
!insertmacro CLOSED "un."

Function .onInit
  ${IfNot} ${RunningX64}
    MessageBox MB_OK|MB_ICONSTOP "Halyard needs 64-bit Windows." /SD IDOK
    SetErrorLevel 2
    Quit
  ${EndIf}
FunctionEnd

Section "Halyard" Main
  SectionIn RO
  Call WaitUntilClosed
  SetOutPath "$INSTDIR"
  File "..\dist\halyard.exe"
  File /oname=fonts.txt "..\assets\README.md"
  WriteUninstaller "$INSTDIR\uninstall.exe"
  CreateShortcut "$SMPROGRAMS\Halyard.lnk" "$INSTDIR\halyard.exe"
  WriteRegStr HKCU "Software\Halyard" "Folder" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayName" "Halyard"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayVersion" "${VERSION}"
  WriteRegStr HKCU "${UNINSTALL}" "DisplayIcon" "$INSTDIR\halyard.exe"
  WriteRegStr HKCU "${UNINSTALL}" "InstallLocation" "$INSTDIR"
  WriteRegStr HKCU "${UNINSTALL}" "UninstallString" '"$INSTDIR\uninstall.exe"'
  WriteRegStr HKCU "${UNINSTALL}" "QuietUninstallString" '"$INSTDIR\uninstall.exe" /S'
  WriteRegDWORD HKCU "${UNINSTALL}" "NoModify" 1
  WriteRegDWORD HKCU "${UNINSTALL}" "NoRepair" 1
  SectionGetSize ${Main} $0
  WriteRegDWORD HKCU "${UNINSTALL}" "EstimatedSize" $0
SectionEnd

Section /o "Desktop shortcut"
  CreateShortcut "$DESKTOP\Halyard.lnk" "$INSTDIR\halyard.exe"
SectionEnd

; Removes only what was installed, never the folder's other contents.
Section "Uninstall"
  Call un.WaitUntilClosed
  Delete "$INSTDIR\halyard.exe"
  Delete "$INSTDIR\fonts.txt"
  Delete "$INSTDIR\uninstall.exe"
  RMDir "$INSTDIR"
  Delete "$SMPROGRAMS\Halyard.lnk"
  Delete "$DESKTOP\Halyard.lnk"
  DeleteRegKey HKCU "${UNINSTALL}"
  DeleteRegKey HKCU "Software\Halyard"
SectionEnd
