; Removes what "Make it my default browser" (src/default_browser.rs) added.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegKey HKCU "Software\Classes\LeanBrowserURL"
    DeleteRegKey HKCU "Software\Clients\StartMenuInternet\LeanBrowser"
    DeleteRegValue HKCU "Software\RegisteredApplications" "LeanBrowser"
  ${EndIf}
!macroend
