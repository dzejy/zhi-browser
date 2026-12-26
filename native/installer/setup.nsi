Unicode true
!include "release.nsh"
!include "MUI2.nsh"
!include "LogicLib.nsh"
!include "FileFunc.nsh"
!include "x64.nsh"

!define PRODUCT "ZhiBrowser5"
!define OWNER "${PRODUCT}|$INSTDIR"
!define DISPLAY "智浏览器"
!define DEFAULTDIR "$LOCALAPPDATA\Programs\${PRODUCT}"
!define MENU "$SMPROGRAMS\智浏览器.lnk"
!define DESKLINK "$DESKTOP\智浏览器.lnk"
!define ARP "Software\Microsoft\Windows\CurrentVersion\Uninstall\${PRODUCT}"
!define CLIENT "Software\Clients\StartMenuInternet\${PRODUCT}"
!define REGISTERED "Software\RegisteredApplications"
!define CAP "${CLIENT}\Capabilities"
!define PROG "Software\Classes\${PRODUCT}"

Name "${DISPLAY}"
Caption "${DISPLAY} 安装  ${VERSION}"
UninstallCaption "${DISPLAY} 卸载"
InstallDir "${DEFAULTDIR}"
OutFile "${OUTPUT}"
RequestExecutionLevel user
ManifestDPIAware true
CRCCheck force
SetCompressor zlib
VIProductVersion "${FILE_VERSION}"
VIAddVersionKey /LANG=2052 "ProductName" "${DISPLAY}"
VIAddVersionKey /LANG=2052 "FileDescription" "${DISPLAY} 安装程序"
VIAddVersionKey /LANG=2052 "FileVersion" "${VERSION}"
VIAddVersionKey /LANG=2052 "ProductVersion" "${VERSION}"
VIAddVersionKey /LANG=2052 "LegalCopyright" "Zhi Browser contributors"

Var Mode
Var Rollback
Var App
Var Args
Var ErrorText
Var Registered

!define MUI_ICON "${APP_ICON}"
!define MUI_UNICON "${APP_ICON}"
!define MUI_ABORTWARNING
!define MUI_WELCOMEPAGE_TITLE "欢迎安装智浏览器"
!define MUI_WELCOMEPAGE_TEXT "这是适用于 Windows x64 的离线安装包（${VERSION}）。升级前请先关闭智浏览器。原有浏览资料会保留。"
!insertmacro MUI_PAGE_WELCOME
!define MUI_COMPONENTSPAGE_TEXT_TOP "仅安装到当前用户。不修改系统默认浏览器和默认打开方式。程序与本地资料分开存放，卸载会保留资料。"
!insertmacro MUI_PAGE_COMPONENTS
!define MUI_DIRECTORYPAGE_TEXT_TOP "请选择单独的本地目录。升级时请使用原安装位置。请勿选择旧版目录、个人资料目录或网络路径。"
!insertmacro MUI_PAGE_DIRECTORY
!insertmacro MUI_PAGE_INSTFILES
!define MUI_FINISHPAGE_TITLE "安装完成"
!define MUI_FINISHPAGE_TEXT "可从开始菜单打开智浏览器。卸载程序时会保留工作区、浏览资料和下载文件。"
!define MUI_FINISHPAGE_RUN "$App"
!define MUI_FINISHPAGE_RUN_TEXT "启动智浏览器"
!insertmacro MUI_PAGE_FINISH
!define MUI_UNCONFIRMPAGE_TEXT_TOP "将移除 ${DISPLAY} 的已核验程序文件。工作区、浏览资料和下载文件会保留。请先关闭正在运行的浏览器。"
!insertmacro MUI_UNPAGE_CONFIRM
!insertmacro MUI_UNPAGE_INSTFILES
!insertmacro MUI_LANGUAGE "SimpChinese"

!macro Fail CODE REASON
    SetErrorLevel ${CODE}
    DetailPrint "${REASON}"
    ${If} ${Silent}
        Quit
    ${Else}
        MessageBox MB_OK|MB_ICONSTOP "${REASON}"
    ${EndIf}
    Abort
!macroend

!macro Initialize
    SetRegView 64
    SetShellVarContext current
    ${IfNot} ${RunningX64}
        !insertmacro Fail 11 "此版本需要 Windows x64。"
    ${EndIf}
    StrCpy $Mode "user"
    StrCpy $Rollback "0"
    ${GetParameters} $Args
    ClearErrors
    ${GetOptions} $Args "/ISOLATED" $1
    ${IfNot} ${Errors}
        ${If} $1 != ""
            !insertmacro Fail 12 "隔离参数无效。"
        ${EndIf}
        StrCpy $Mode "isolated"
    ${ElseIf} ${Silent}
        !insertmacro Fail 12 "静默操作仅用于明确指定的隔离目录。"
    ${EndIf}
    ${If} $Mode == "isolated"
        ${IfNot} ${Silent}
            !insertmacro Fail 13 "隔离操作必须使用独立的静默验收驱动。"
        ${EndIf}
        ${If} $INSTDIR == "${DEFAULTDIR}"
        ${OrIf} $INSTDIR == ""
            !insertmacro Fail 14 "隔离操作缺少独立的非默认目录。"
        ${EndIf}
    ${EndIf}
    ClearErrors
    ${GetOptions} $Args "/ROLLBACK" $1
    ${IfNot} ${Errors}
        ${If} $Mode != "isolated"
        ${OrIf} $1 != ""
            !insertmacro Fail 15 "仅允许对隔离副本显式回退。"
        ${EndIf}
        StrCpy $Rollback "1"
    ${EndIf}
    ClearErrors
!macroend

!macro Guard REST
    nsExec::ExecToStack '"$PLUGINSDIR\zhi-install-guard.exe" ${REST}'
    Pop $0
    Pop $ErrorText
    ${If} $0 != "0"
        !insertmacro Fail 31 "操作未完成。请检查目录、空间、占用及安装来源，修复后用原安装包重试。$\r$\n$ErrorText"
    ${EndIf}
!macroend

!macro LocalDrive
    ; Reject network drive letters as well as UNC and device prefixes.
    ; The guard checks the full path and each existing ancestor separately.
    StrCpy $4 "$INSTDIR" 3
    StrCpy $5 "$4" 2 1
    ${If} $5 != ":\"
        !insertmacro Fail 17 "请选择盘符开头的本地目录。"
    ${EndIf}
    System::Call 'kernel32::GetDriveTypeW(w r4) i.r5'
    ${If} $5 != 2
    ${AndIf} $5 != 3
    ${AndIf} $5 != 6
        !insertmacro Fail 18 "请选择可用的本机磁盘。网络映射盘和只读光盘不适用于安装。"
    ${EndIf}
!macroend

; Reject a pre-existing key unless this installation owns it. Empty keys
; contain no user value. Never replace another application's shell registration.
!macro CheckOwner KEY
    ReadRegStr $0 HKCU "${KEY}" "InstallLocation"
    ReadRegStr $2 HKCU "${KEY}" "ZhiOwner"
    ${If} $2 == "${OWNER}"
        ${If} $0 != ""
        ${AndIf} $0 != $INSTDIR
            !insertmacro Fail 41 "此版本已安装在其他位置。请先核对原位置。"
        ${EndIf}
    ${Else}
        ClearErrors
        EnumRegValue $1 HKCU "${KEY}" 0
        ${IfNot} ${Errors}
            !insertmacro Fail 42 "检测到同名注册信息，为保护原有设置，未覆盖。"
        ${EndIf}
        ClearErrors
        EnumRegKey $1 HKCU "${KEY}" 0
        ${IfNot} ${Errors}
            !insertmacro Fail 42 "检测到同名注册信息，为保护原有设置，未覆盖。"
        ${EndIf}
        ClearErrors
    ${EndIf}
!macroend

!macro DeclareProgram TYPE
    WriteRegStr HKCU "${PROG}.${TYPE}" "ZhiOwner" "${OWNER}"
    WriteRegStr HKCU "${PROG}.${TYPE}" "InstallLocation" "$INSTDIR"
    WriteRegStr HKCU "${PROG}.${TYPE}" "" "${DISPLAY} (${TYPE})"
    WriteRegStr HKCU "${PROG}.${TYPE}\DefaultIcon" "" '"$App",0'
    WriteRegStr HKCU "${PROG}.${TYPE}\shell\open\command" "" '"$App" -- "%1"'
!macroend

Section "${DISPLAY} 与开始菜单入口" SEC_MAIN
    SectionIn RO
    !insertmacro LocalDrive
    StrCpy $App "$INSTDIR\versions\${VERSION}\zhi5.exe"
    ${If} $Mode == "user"
        !insertmacro CheckOwner "${ARP}"
    ${EndIf}
    InitPluginsDir
    SetOutPath "$PLUGINSDIR"
    File /oname=zhi-install-guard.exe "${GUARD}"
    ${If} $Rollback == "1"
        !insertmacro Guard 'rollback "$INSTDIR" "${EDITION}" "$Mode" "${VERSION}" "${SHA}" "${PREVIOUS}" "${PREVIOUS_SHA}"'
    ${Else}
        WriteUninstaller "$PLUGINSDIR\Uninstall.exe"
        SetOutPath "$PLUGINSDIR\payload"
        File /r "${RUNTIME}\*"
        SetOutPath "$PLUGINSDIR"
        !insertmacro Guard 'install "$INSTDIR" "${EDITION}" "$Mode" "${VERSION}" "${SHA}" "${PREVIOUS}" "${PREVIOUS_SHA}" "$PLUGINSDIR\payload" "$PLUGINSDIR\Uninstall.exe"'
    ${EndIf}
    ${If} $Mode == "user"
        ClearErrors
        WriteRegStr HKCU "${ARP}" "ZhiOwner" "${OWNER}"
        WriteRegStr HKCU "${ARP}" "InstallLocation" "$INSTDIR"
        WriteRegStr HKCU "${ARP}" "DisplayName" "${DISPLAY}"
        WriteRegStr HKCU "${ARP}" "DisplayVersion" "${VERSION}"
        WriteRegStr HKCU "${ARP}" "Publisher" "Zhi Browser"
        WriteRegStr HKCU "${ARP}" "DisplayIcon" '"$App",0'
        WriteRegStr HKCU "${ARP}" "UninstallString" '"$INSTDIR\Uninstall.exe"'
        WriteRegDWORD HKCU "${ARP}" "NoModify" 1
        WriteRegDWORD HKCU "${ARP}" "NoRepair" 1
        SetOutPath "$INSTDIR\versions\${VERSION}"
        CreateShortcut "$PLUGINSDIR\Menu.lnk" "$App" "" "$App" 0
        SetOutPath "$PLUGINSDIR"
        ${If} ${Errors}
            !insertmacro Fail 43 "程序完整，但登记或开始菜单入口未成功。请修复当前用户权限后重试。"
        ${EndIf}
        !insertmacro Guard 'link "$INSTDIR" "${EDITION}" "$Mode" "${VERSION}" "$PLUGINSDIR\Menu.lnk" "${MENU}" "${DESKLINK}"'
    ${EndIf}
SectionEnd

Section /o "列为 Windows 浏览器与文件打开方式候选" SEC_ASSOC
    ${If} $Mode == "user"
        !insertmacro CheckOwner "${CLIENT}"
        !insertmacro CheckOwner "${PROG}.URL"
        !insertmacro CheckOwner "${PROG}.HTML"
        ReadRegStr $0 HKCU "${REGISTERED}" "${PRODUCT}"
        ${If} $0 != ""
            ReadRegStr $2 HKCU "${CLIENT}" "ZhiOwner"
            ${If} $0 != "${CAP}"
            ${OrIf} $2 != "${OWNER}"
                !insertmacro Fail 44 "存在同名候选项，保留原设置。"
            ${EndIf}
        ${EndIf}
        ClearErrors
        WriteRegStr HKCU "${CLIENT}" "ZhiOwner" "${OWNER}"
        WriteRegStr HKCU "${CLIENT}" "InstallLocation" "$INSTDIR"
        WriteRegStr HKCU "${CLIENT}" "" "${DISPLAY}"
        WriteRegStr HKCU "${CLIENT}\DefaultIcon" "" '"$App",0'
        WriteRegStr HKCU "${CLIENT}\shell\open\command" "" '"$App"'
        WriteRegStr HKCU "${CAP}" "ApplicationName" "${DISPLAY}"
        WriteRegStr HKCU "${CAP}" "ApplicationDescription" "浏览网页和本地文档"
        WriteRegStr HKCU "${CAP}" "ApplicationIcon" '"$App",0'
        !insertmacro DeclareProgram "URL"
        WriteRegStr HKCU "${PROG}.URL" "URL Protocol" ""
        !insertmacro DeclareProgram "HTML"
        WriteRegStr HKCU "${CAP}\URLAssociations" "http" "${PRODUCT}.URL"
        WriteRegStr HKCU "${CAP}\URLAssociations" "https" "${PRODUCT}.URL"
        WriteRegStr HKCU "${CAP}\URLAssociations" "zhi" "${PRODUCT}.URL"
        WriteRegStr HKCU "${CAP}\FileAssociations" ".html" "${PRODUCT}.HTML"
        WriteRegStr HKCU "${CAP}\FileAssociations" ".htm" "${PRODUCT}.HTML"
        WriteRegStr HKCU "${CAP}\FileAssociations" ".mhtml" "${PRODUCT}.HTML"
        WriteRegStr HKCU "${CAP}\FileAssociations" ".mht" "${PRODUCT}.HTML"
        WriteRegStr HKCU "${CAP}\FileAssociations" ".svg" "${PRODUCT}.HTML"
        WriteRegStr HKCU "${REGISTERED}" "${PRODUCT}" "${CAP}"
        ${If} ${Errors}
            !insertmacro Fail 45 "候选项登记不完整。浏览器仍可从开始菜单启动。"
        ${EndIf}
        System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
    ${EndIf}
SectionEnd

Section -RetirePrevious
    ${If} $Mode == "user"
        nsExec::ExecToStack '"$PLUGINSDIR\zhi-install-guard.exe" retire "$INSTDIR" "${EDITION}" "user" "${VERSION}" "${SHA}" "${MENU}"'
        Pop $0
        Pop $1
        ${If} $0 != 0
            DetailPrint "新版已经安装，暂时无法清理的旧文件将保留。$1"
        ${EndIf}
    ${EndIf}
SectionEnd

!insertmacro MUI_FUNCTION_DESCRIPTION_BEGIN
    !insertmacro MUI_DESCRIPTION_TEXT ${SEC_MAIN} "为当前用户安装智浏览器。升级保留浏览资料，校验成功后清理旧程序。"
    !insertmacro MUI_DESCRIPTION_TEXT ${SEC_ASSOC} "登记 http、https、zhi 以及 HTML、MHTML、SVG 候选程序。实际默认项由你在系统中选择。升级会保留已登记项。"
!insertmacro MUI_FUNCTION_DESCRIPTION_END

Function .onInit
    !insertmacro Initialize
    ${If} $Mode == "user"
        ReadRegStr $0 HKCU "${ARP}" "InstallLocation"
        ReadRegStr $2 HKCU "${ARP}" "ZhiOwner"
        ${If} $0 != ""
        ${AndIf} $2 == "${PRODUCT}|$0"
            StrCpy $INSTDIR $0
        ${EndIf}
        ReadRegStr $Registered HKCU "${CLIENT}" "InstallLocation"
        ReadRegStr $2 HKCU "${CLIENT}" "ZhiOwner"
        ${If} $Registered == $INSTDIR
        ${AndIf} $2 == "${OWNER}"
            SectionSetFlags ${SEC_ASSOC} 17
        ${EndIf}
    ${EndIf}
FunctionEnd

Function un.onInit
    !insertmacro Initialize
    ${If} $Rollback == "1"
        !insertmacro Fail 16 "回退需要经过核验的升级包。"
    ${EndIf}
FunctionEnd

; Values on an owned application key may have been replaced separately.
; Leave replacements and all unknown values intact. The surrounding block
; already requires both our owner marker and the exact installation path.
!macro RemoveMatchingString KEY VALUE EXPECTED
    ClearErrors
    ReadRegStr $4 HKCU "${KEY}" "${VALUE}"
    ${IfNot} ${Errors}
        ${If} $4 == "${EXPECTED}"
            DeleteRegValue HKCU "${KEY}" "${VALUE}"
        ${EndIf}
    ${EndIf}
    ClearErrors
!macroend

!macro RemoveMatchingDword KEY VALUE EXPECTED
    ClearErrors
    ReadRegDWORD $4 HKCU "${KEY}" "${VALUE}"
    ${IfNot} ${Errors}
        ${If} $4 == "${EXPECTED}"
            DeleteRegValue HKCU "${KEY}" "${VALUE}"
        ${EndIf}
    ${EndIf}
    ClearErrors
!macroend

!macro RemoveCommand KEY TITLE OPEN
    !insertmacro RemoveMatchingString "${KEY}" "" "${TITLE}"
    !insertmacro RemoveMatchingString "${KEY}\DefaultIcon" "" "$\"$App$\",0"
    DeleteRegKey /ifempty HKCU "${KEY}\DefaultIcon"
    !insertmacro RemoveMatchingString "${KEY}\shell\open\command" "" "${OPEN}"
    DeleteRegKey /ifempty HKCU "${KEY}\shell\open\command"
    DeleteRegKey /ifempty HKCU "${KEY}\shell\open"
    DeleteRegKey /ifempty HKCU "${KEY}\shell"
    !insertmacro RemoveMatchingString "${KEY}" "InstallLocation" "$INSTDIR"
    !insertmacro RemoveMatchingString "${KEY}" "ZhiOwner" "${OWNER}"
    DeleteRegKey /ifempty HKCU "${KEY}"
!macroend

Section "Uninstall"
    StrCpy $App "$INSTDIR\versions\${VERSION}\zhi5.exe"
    !insertmacro LocalDrive
    InitPluginsDir
    SetOutPath "$PLUGINSDIR"
    File /oname=zhi-install-guard.exe "${GUARD}"
    ${If} $Mode == "isolated"
        !insertmacro Guard 'remove "$INSTDIR" "${EDITION}" "$Mode" "${VERSION}" "-"'
    ${Else}
        !insertmacro Guard 'remove "$INSTDIR" "${EDITION}" "$Mode" "${VERSION}" "${MENU}" "${DESKLINK}"'
        ReadRegStr $0 HKCU "${CLIENT}" "InstallLocation"
        ReadRegStr $2 HKCU "${CLIENT}" "ZhiOwner"
        ${If} $0 == $INSTDIR
        ${AndIf} $2 == "${OWNER}"
            ReadRegStr $1 HKCU "${REGISTERED}" "${PRODUCT}"
            ${If} $1 == "${CAP}"
                !insertmacro RemoveMatchingString "${REGISTERED}" "${PRODUCT}" "${CAP}"
            ${EndIf}
            !insertmacro RemoveMatchingString "${CAP}\URLAssociations" "http" "${PRODUCT}.URL"
            !insertmacro RemoveMatchingString "${CAP}\URLAssociations" "https" "${PRODUCT}.URL"
            !insertmacro RemoveMatchingString "${CAP}\URLAssociations" "zhi" "${PRODUCT}.URL"
            !insertmacro RemoveMatchingString "${CAP}\FileAssociations" ".html" "${PRODUCT}.HTML"
            !insertmacro RemoveMatchingString "${CAP}\FileAssociations" ".htm" "${PRODUCT}.HTML"
            !insertmacro RemoveMatchingString "${CAP}\FileAssociations" ".mhtml" "${PRODUCT}.HTML"
            !insertmacro RemoveMatchingString "${CAP}\FileAssociations" ".mht" "${PRODUCT}.HTML"
            !insertmacro RemoveMatchingString "${CAP}\FileAssociations" ".svg" "${PRODUCT}.HTML"
            DeleteRegKey /ifempty HKCU "${CAP}\URLAssociations"
            DeleteRegKey /ifempty HKCU "${CAP}\FileAssociations"
            !insertmacro RemoveMatchingString "${CAP}" "ApplicationName" "${DISPLAY}"
            !insertmacro RemoveMatchingString "${CAP}" "ApplicationDescription" "浏览网页和本地文档"
            !insertmacro RemoveMatchingString "${CAP}" "ApplicationIcon" "$\"$App$\",0"
            DeleteRegKey /ifempty HKCU "${CAP}"
            !insertmacro RemoveCommand "${CLIENT}" "${DISPLAY}" "$\"$App$\""
        ${EndIf}
        ReadRegStr $0 HKCU "${PROG}.URL" "InstallLocation"
        ReadRegStr $2 HKCU "${PROG}.URL" "ZhiOwner"
        ${If} $0 == $INSTDIR
        ${AndIf} $2 == "${OWNER}"
            !insertmacro RemoveMatchingString "${PROG}.URL" "URL Protocol" ""
            !insertmacro RemoveCommand "${PROG}.URL" "${DISPLAY} (URL)" "$\"$App$\" -- $\"%1$\""
        ${EndIf}
        ReadRegStr $0 HKCU "${PROG}.HTML" "InstallLocation"
        ReadRegStr $2 HKCU "${PROG}.HTML" "ZhiOwner"
        ${If} $0 == $INSTDIR
        ${AndIf} $2 == "${OWNER}"
            !insertmacro RemoveCommand "${PROG}.HTML" "${DISPLAY} (HTML)" "$\"$App$\" -- $\"%1$\""
        ${EndIf}
        ReadRegStr $0 HKCU "${ARP}" "InstallLocation"
        ReadRegStr $2 HKCU "${ARP}" "ZhiOwner"
        ${If} $0 == $INSTDIR
        ${AndIf} $2 == "${OWNER}"
            !insertmacro RemoveMatchingString "${ARP}" "InstallLocation" "$INSTDIR"
            !insertmacro RemoveMatchingString "${ARP}" "DisplayName" "${DISPLAY}"
            !insertmacro RemoveMatchingString "${ARP}" "DisplayVersion" "${VERSION}"
            !insertmacro RemoveMatchingString "${ARP}" "Publisher" "Zhi Browser"
            !insertmacro RemoveMatchingString "${ARP}" "DisplayIcon" "$\"$App$\",0"
            !insertmacro RemoveMatchingString "${ARP}" "UninstallString" "$\"$INSTDIR\Uninstall.exe$\""
            !insertmacro RemoveMatchingDword "${ARP}" "NoModify" 1
            !insertmacro RemoveMatchingDword "${ARP}" "NoRepair" 1
            !insertmacro RemoveMatchingString "${ARP}" "ZhiOwner" "${OWNER}"
            DeleteRegKey /ifempty HKCU "${ARP}"
        ${EndIf}
        System::Call 'shell32::SHChangeNotify(i 0x08000000, i 0, p 0, p 0)'
    ${EndIf}
SectionEnd
