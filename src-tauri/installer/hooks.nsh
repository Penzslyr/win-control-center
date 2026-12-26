; Uninstalling does not undo changes, and afterwards there is no app left to undo them with.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    MessageBox MB_OKCANCEL|MB_ICONINFORMATION "Changes that you made to Windows with this app stay in place.$\n$\nTo undo them, choose Cancel, open the app, and use Revert My Changes on the Dashboard first." /SD IDOK IDOK continue_uninstall
      Abort
    continue_uninstall:
  ${EndIf}
!macroend

; The app's own sign-in entry would point to a missing file.
!macro NSIS_HOOK_POSTUNINSTALL
  ${If} $UpdateMode <> 1
    DeleteRegValue HKCU "Software\Microsoft\Windows\CurrentVersion\Run" "WinControlCenter"
  ${EndIf}
!macroend
