; Extra steps of the Windows installer (NSIS). Tauri calls these macros.

; Before the program files are deleted: ask the program itself to take its
; entry out of Claude Desktop's settings (added by Settings > AI), so Claude
; Desktop does not keep pointing to a program that no longer exists.
; Skipped while updating: the update keeps the same program path.
!macro NSIS_HOOK_PREUNINSTALL
  ${If} $UpdateMode <> 1
    IfFileExists "$INSTDIR\${MAINBINARYNAME}.exe" 0 +2
    ExecWait '"$INSTDIR\${MAINBINARYNAME}.exe" --remove-claude'
  ${EndIf}
!macroend
