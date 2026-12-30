; Stops Windows from opening Nexus Mods links with a Sprout that's gone, unless
; another app has them by now.
Function un.onUninstSuccess
    ReadRegStr $0 HKCU "Software\Classes\nxm\shell\open\command" ""
    StrCmp $0 '"$INSTDIR\sprout.exe" "%1"' 0 done
    DeleteRegKey HKCU "Software\Classes\nxm"
done:
FunctionEnd
