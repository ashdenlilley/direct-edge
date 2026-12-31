; Direct-Edge-Setup.exe, the installer that every app links to. build.ps1 makes
; the files it needs and then compiles it.
;
; For another installer to run it without any windows, use Direct-Edge-Setup.exe /S.
; It exits with 0 if the driver is ready, 3010 if Windows has to restart first, or
; 1 if nothing was installed.
Unicode true
ManifestDPIAware true
RequestExecutionLevel admin
!include MUI2.nsh
!include LogicLib.nsh
!include WinVer.nsh
!include x64.nsh

!define NAME "Direct Edge touch driver"
!define PROGRAM "direct-edge-driver.exe"
!define USBIPD "$PROGRAMFILES64\usbipd-win\usbipd.exe"
!define SHORTCUT "$SMPROGRAMS\Direct Edge touch test.lnk"
!define KEY "Software\Microsoft\Windows\CurrentVersion\Uninstall\Direct Edge"

Name "${NAME}"
OutFile "..\dist\Direct-Edge-Setup.exe"
BrandingText "Direct Edge ${VERSION}"
SetCompressor /SOLID lzma
AllowSkipFiles off
ShowInstDetails nevershow
ShowUninstDetails nevershow
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "Direct Edge"
VIAddVersionKey "ProductVersion" "${VERSION}"
VIAddVersionKey "FileDescription" "${NAME} setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "Direct Edge"

!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "Direct Edge ${VERSION}"
!define MUI_WELCOMEPAGE_TEXT "Apps made for Direct Edge can then read touch straight from your XENEON EDGE. Taps on it never move the mouse or take focus from a game or another screen.$\r$\n$\r$\nEverywhere else, the Edge still works as a screen but ignores taps. Uninstall this driver in Windows Settings to get normal touch back.$\r$\n$\r$\nWindows only accepts the driver if its certificate is on this PC's trusted list. Setup adds it, and uninstalling removes it.$\r$\n$\r$\nBefore you continue, connect the Edge's USB cable and close any app that uses its touch."
!insertmacro MUI_PAGE_WELCOME
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "The driver is installed"
!define MUI_FINISHPAGE_TEXT "Open your app and turn on direct touch there."
!define MUI_FINISHPAGE_RUN "$INSTDIR\${PROGRAM}"
!define MUI_FINISHPAGE_RUN_PARAMETERS "test"
!define MUI_FINISHPAGE_RUN_TEXT "Test touch now"
!define MUI_FINISHPAGE_RUN_NOTCHECKED
!insertmacro MUI_PAGE_FINISH
!define MUI_UNCONFIRMPAGE_TEXT_TOP "Direct touch stops working in every app that uses it. The Edge becomes a normal Windows touchscreen again."
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

; Runs the driver program and stops here with its message if it failed.
!macro Driver FOLDER COMMAND
  nsExec::ExecToStack '"${FOLDER}\${PROGRAM}" ${COMMAND}'
  Pop $0
  Pop $1
  ${If} $0 == 3010
    SetRebootFlag true
    SetErrorLevel 3010
  ${ElseIf} $0 != 0
    ${If} $1 == ""
      StrCpy $1 "The driver program couldn't start ($0)."
    ${EndIf}
    MessageBox MB_OK|MB_ICONSTOP "$1" /SD IDOK
    SetErrorLevel 1
    Abort
  ${EndIf}
!macroend

Function .onInit
  ${IfNot} ${IsNativeAMD64}
  ${OrIfNot} ${AtLeastBuild} 15063
    MessageBox MB_OK|MB_ICONSTOP "Direct Edge needs 64-bit Windows 10 or 11 on an Intel or AMD processor." /SD IDOK
    SetErrorLevel 1
    Quit
  ${EndIf}
  ; Always here, because only administrators can change what is in it.
  StrCpy $INSTDIR "$PROGRAMFILES64\Direct Edge"
  SetRegView 64
  SetShellVarContext all
FunctionEnd

Section
  ; Older apps borrowed the Edge through usbipd-win, which could take it away from
  ; this driver. Stop sharing the Edge. Other devices and usbipd-win itself stay.
  ${If} ${FileExists} "${USBIPD}"
    nsExec::Exec '"${USBIPD}" detach --hardware-id 27c0:0859'
    Pop $0
    nsExec::Exec '"${USBIPD}" unbind --hardware-id 27c0:0859'
    Pop $0
    Sleep 3000 ; Until Windows sees the Edge again.
  ${EndIf}

  ; Run it from a temporary folder, so a failure leaves the old version alone.
  InitPluginsDir
  SetOutPath $PLUGINSDIR
  File "..\target\driver\${PROGRAM}"
  File "..\target\driver\direct-edge.inf"
  File "..\target\driver\direct-edge.cat"
  File "..\target\driver\direct-edge.cer"
  DetailPrint "Installing the driver"
  !insertmacro Driver $PLUGINSDIR install

  SetOutPath $INSTDIR
  File "..\target\driver\${PROGRAM}"
  File "..\target\driver\Licences.html"
  WriteUninstaller "$INSTDIR\Uninstall.exe"
  CreateShortCut "${SHORTCUT}" "$INSTDIR\${PROGRAM}" test
  WriteRegStr HKLM "${KEY}" DisplayName "${NAME}"
  WriteRegStr HKLM "${KEY}" DisplayVersion "${VERSION}"
  WriteRegStr HKLM "${KEY}" Publisher "Direct Edge"
  WriteRegStr HKLM "${KEY}" URLInfoAbout "https://github.com/ashdenlilley/direct-edge"
  WriteRegStr HKLM "${KEY}" UninstallString '"$INSTDIR\Uninstall.exe"'
  WriteRegStr HKLM "${KEY}" QuietUninstallString '"$INSTDIR\Uninstall.exe" /S'
  WriteRegDWORD HKLM "${KEY}" NoModify 1
  WriteRegDWORD HKLM "${KEY}" NoRepair 1
SectionEnd

Function un.onInit
  SetRegView 64
  SetShellVarContext all
FunctionEnd

Section Uninstall
  DetailPrint "Removing the driver"
  !insertmacro Driver $INSTDIR uninstall
  Delete "$INSTDIR\${PROGRAM}"
  Delete "$INSTDIR\Licences.html"
  Delete "$INSTDIR\Uninstall.exe"
  RMDir "$INSTDIR"
  Delete "${SHORTCUT}"
  DeleteRegKey HKLM "${KEY}"
SectionEnd
