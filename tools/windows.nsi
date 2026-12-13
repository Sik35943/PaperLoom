Unicode True
!include "MUI2.nsh"
Name "PaperLoom"
OutFile "..\target\release\PaperLoom-x64-setup.exe"
InstallDir "$LOCALAPPDATA\Programs\PaperLoomNative"
RequestExecutionLevel user
SetCompressor /SOLID lzma
Icon "..\assets\icons\icon.ico"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"
!insertmacro MUI_LANGUAGE "English"
Section "PaperLoom"
    SetOutPath "$INSTDIR"
    File "..\target\release\paperloom.exe"
    File "..\LICENSE"
    File "..\NOTICE"
    File "..\ui\LICENSE-GPUI"
    File "..\assets\icons\icon.ico"
    WriteUninstaller "$INSTDIR\uninstall.exe"
    CreateShortcut "$SMPROGRAMS\PaperLoom Native.lnk" "$INSTDIR\paperloom.exe" "" "$INSTDIR\icon.ico"
    CreateShortcut "$DESKTOP\PaperLoom Native.lnk" "$INSTDIR\paperloom.exe" "" "$INSTDIR\icon.ico"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\PaperLoomNative" "DisplayName" "PaperLoom Native"
    WriteRegStr HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\PaperLoomNative" "UninstallString" '$\"$INSTDIR\uninstall.exe$\"'
SectionEnd
Section "Uninstall"
    Delete "$SMPROGRAMS\PaperLoom Native.lnk"
    Delete "$DESKTOP\PaperLoom Native.lnk"
    Delete "$INSTDIR\paperloom.exe"
    Delete "$INSTDIR\LICENSE"
    Delete "$INSTDIR\NOTICE"
    Delete "$INSTDIR\LICENSE-GPUI"
    Delete "$INSTDIR\icon.ico"
    Delete "$INSTDIR\uninstall.exe"
    RMDir "$INSTDIR"
    DeleteRegKey HKCU "Software\Microsoft\Windows\CurrentVersion\Uninstall\PaperLoomNative"
SectionEnd
