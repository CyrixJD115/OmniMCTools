; Per-user installation. Only files shipped here are removed on uninstall.
Unicode true
RequestExecutionLevel user
SetCompressor /SOLID lzma
!include "MUI2.nsh"
!include "x64.nsh"

Name "OmniMCTools"
OutFile "OmniMCTools-windows-x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\OmniMCTools"
!define UninstallKey "Software\Microsoft\Windows\CurrentVersion\Uninstall\OmniMCTools"
VIProductVersion "${VERSION}.0"
VIAddVersionKey "ProductName" "OmniMCTools"
VIAddVersionKey "FileDescription" "OmniMCTools setup"
VIAddVersionKey "FileVersion" "${VERSION}"
VIAddVersionKey "LegalCopyright" "OmniMCTools contributors"
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_PAGE_FINISH
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "English"

Function .onInit
    ${IfNot} ${RunningX64}
        MessageBox MB_ICONSTOP|MB_OK "OmniMCTools requires 64-bit Windows." /SD IDOK
        Abort
    ${EndIf}
FunctionEnd

Section "OmniMCTools"
    SetShellVarContext current
    SetOutPath "$INSTDIR"
    File "payload\omt.exe"
    File "payload\omt-gui.exe"
    File "payload\omt.ico"
    File "payload\README.md"
    File "payload\LICENSE"
    File "payload\NOTICES.txt"
    WriteUninstaller "$INSTDIR\Uninstall.exe"
    CreateShortCut "$SMPROGRAMS\OmniMCTools.lnk" "$INSTDIR\omt-gui.exe" "" "$INSTDIR\omt.ico"
    WriteRegStr HKCU "${UninstallKey}" "DisplayName" "OmniMCTools"
    WriteRegStr HKCU "${UninstallKey}" "DisplayIcon" "$INSTDIR\omt.ico"
    WriteRegStr HKCU "${UninstallKey}" "DisplayVersion" "${VERSION}"
    WriteRegStr HKCU "${UninstallKey}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${UninstallKey}" "UninstallString" '$\"$INSTDIR\Uninstall.exe$\"'
    WriteRegStr HKCU "${UninstallKey}" "QuietUninstallString" '$\"$INSTDIR\Uninstall.exe$\" /S'
    WriteRegDWORD HKCU "${UninstallKey}" "NoModify" 1
    WriteRegDWORD HKCU "${UninstallKey}" "NoRepair" 1
SectionEnd

Section "Uninstall"
    SetShellVarContext current
    Delete "$SMPROGRAMS\OmniMCTools.lnk"
    Delete "$INSTDIR\omt.exe"
    Delete "$INSTDIR\omt-gui.exe"
    Delete "$INSTDIR\omt.ico"
    Delete "$INSTDIR\README.md"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\NOTICES.txt"
    Delete "$INSTDIR\Uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "${UninstallKey}"
SectionEnd
