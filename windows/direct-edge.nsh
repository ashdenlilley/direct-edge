; Lets your app's NSIS installer install the newest driver. It adds a box to the
; last page. If the user ticks it, the installer downloads the driver's own
; installer from GitHub and opens it.
;
; Include it after MUI2.nsh and before MUI_PAGE_FINISH:
;
;   !include "..\node_modules\direct-edge\windows\direct-edge.nsh"
;
; That path starts at the folder your .nsi file is in. With makensis -NOCD it
; starts at the folder you run makensis in, so leave out the "..\".
;
; The link always leads to the newest driver, so it never needs changing.
!define DIRECT_EDGE_SETUP "https://github.com/ashdenlilley/direct-edge/releases/latest/download/Direct-Edge-Setup.exe"
!define MUI_FINISHPAGE_SHOWREADME ""
!define MUI_FINISHPAGE_SHOWREADME_NOTCHECKED
!define MUI_FINISHPAGE_SHOWREADME_TEXT "Install the latest Direct Edge touch driver"
!define MUI_FINISHPAGE_SHOWREADME_FUNCTION InstallDirectEdge

Function InstallDirectEdge
  Push $0
  Banner::show /set 76 "Downloading the latest touch driver" "Direct Edge"
  ; Windows comes with curl. A 32-bit installer finds it in Sysnative.
  StrCpy $0 "$WINDIR\Sysnative\curl.exe"
  ${IfNot} ${FileExists} $0
    StrCpy $0 "$SYSDIR\curl.exe"
  ${EndIf}
  nsExec::Exec '"$0" --proto =https --connect-timeout 10 --max-time 60 -fsSLo "$TEMP\Direct-Edge-Setup.exe" ${DIRECT_EDGE_SETUP}'
  Pop $0
  Banner::destroy
  ${If} $0 == 0
    ExecShell "open" "$TEMP\Direct-Edge-Setup.exe"
  ${Else}
    ; The browser can still download it, or show what is wrong.
    ExecShell "open" "${DIRECT_EDGE_SETUP}"
  ${EndIf}
  Pop $0
FunctionEnd
