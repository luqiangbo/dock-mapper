!macro DOCKMAPPER_DEPLOY_CRT_DLL DLL_NAME
  ${If} ${FileExists} "$INSTDIR\resources\runtime\${DLL_NAME}"
    Delete "$INSTDIR\${DLL_NAME}"
    Rename "$INSTDIR\resources\runtime\${DLL_NAME}" "$INSTDIR\${DLL_NAME}"
  ${EndIf}
!macroend

!macro DOCKMAPPER_REMOVE_CRT_DLL DLL_NAME
  Delete "$INSTDIR\${DLL_NAME}"
!macroend

!macro NSIS_HOOK_POSTINSTALL
  ; Deploy App-local MSVC x64 CRT DLLs beside dock-mapper.exe so the app starts
  ; without bundling the 24.5 MB vc_redist.x64.exe installer.
  !insertmacro DOCKMAPPER_DEPLOY_CRT_DLL "vcruntime140.dll"
  !insertmacro DOCKMAPPER_DEPLOY_CRT_DLL "vcruntime140_1.dll"
  !insertmacro DOCKMAPPER_DEPLOY_CRT_DLL "vcruntime140_threads.dll"
  !insertmacro DOCKMAPPER_DEPLOY_CRT_DLL "msvcp140.dll"
  !insertmacro DOCKMAPPER_DEPLOY_CRT_DLL "msvcp140_1.dll"
  !insertmacro DOCKMAPPER_DEPLOY_CRT_DLL "msvcp140_2.dll"
  !insertmacro DOCKMAPPER_DEPLOY_CRT_DLL "msvcp140_atomic_wait.dll"
  !insertmacro DOCKMAPPER_DEPLOY_CRT_DLL "msvcp140_codecvt_ids.dll"
  !insertmacro DOCKMAPPER_DEPLOY_CRT_DLL "concrt140.dll"

  Delete "$INSTDIR\resources\runtime\vc_redist.x64.exe"
  Delete "$INSTDIR\resources\runtime\README.txt"
  RMDir "$INSTDIR\resources\runtime"
  ; User data is preserved across installs and updates. Reset is an explicit app action.
!macroend

!macro NSIS_HOOK_PREUNINSTALL
  !insertmacro DOCKMAPPER_REMOVE_CRT_DLL "vcruntime140.dll"
  !insertmacro DOCKMAPPER_REMOVE_CRT_DLL "vcruntime140_1.dll"
  !insertmacro DOCKMAPPER_REMOVE_CRT_DLL "vcruntime140_threads.dll"
  !insertmacro DOCKMAPPER_REMOVE_CRT_DLL "msvcp140.dll"
  !insertmacro DOCKMAPPER_REMOVE_CRT_DLL "msvcp140_1.dll"
  !insertmacro DOCKMAPPER_REMOVE_CRT_DLL "msvcp140_2.dll"
  !insertmacro DOCKMAPPER_REMOVE_CRT_DLL "msvcp140_atomic_wait.dll"
  !insertmacro DOCKMAPPER_REMOVE_CRT_DLL "msvcp140_codecvt_ids.dll"
  !insertmacro DOCKMAPPER_REMOVE_CRT_DLL "concrt140.dll"
!macroend
