; NSIS installer hooks (Tauri v2 `bundle.windows.nsis.installerHooks`).
;
; The wake task SundayRec\Wake-<user> (Task Scheduler, WakeToRun) outlives the
; app. Uninstalling must not leave a task behind that wakes the machine at 10:50
; every Sunday to start a program that is no longer there.
;
; The names are the ones `win_task_name` builds: `SundayRec\Wake-` + the user
; name (a real Windows user name has none of the characters it replaces), plus
; the first build's machine-wide `SundayRec\Wake`. Errors are ignored — a task
; that does not exist is the normal case.
;
; An update runs this hook too. That is harmless: the app re-reads what the OS
; holds on its first pass after the relaunch and re-arms the task when it is gone.
!macro NSIS_HOOK_PREUNINSTALL
  Push $0
  Push $1
  ReadEnvStr $0 USERNAME
  ${If} $0 != ""
    nsExec::Exec 'schtasks /Delete /TN "SundayRec\Wake-$0" /F'
    Pop $1
  ${EndIf}
  nsExec::Exec 'schtasks /Delete /TN "SundayRec\Wake" /F'
  Pop $1
  Pop $1
  Pop $0
!macroend
