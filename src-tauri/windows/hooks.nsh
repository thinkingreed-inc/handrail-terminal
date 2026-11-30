; アンインストール時に URL スキーム handrail-terminal:// の登録（HKCU）を消す
!macro NSIS_HOOK_PREUNINSTALL
  DeleteRegKey HKCU "Software\Classes\handrail-terminal"
!macroend
