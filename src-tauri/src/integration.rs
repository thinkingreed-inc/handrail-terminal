//! シェル統合（仕様書 §5.2）。
//!
//! プロンプトに OSC 133（A/B/C/D）と、実行したコマンド文字列（OSC 6973;cmd;<base64>）を出させる。
//! ユーザーの設定ファイル（.bashrc / .zshrc / プロファイル）は書き換えず、起動時に読み込ませる。

use base64::Engine;

/// bash / zsh 用。POSIX sh で `eval "$HRT_SETUP"` して使う。
/// 一時フォルダに bash の rcfile と zsh の ZDOTDIR を作り、ユーザーの設定を読んだ後にフックを足す。
/// 一時フォルダは読み込み後に消す。
const SETUP_SH: &str = r#"
HRT_DIR="$(mktemp -d 2>/dev/null || { d="${TMPDIR:-/tmp}/handrail-$$"; mkdir -p "$d"; echo "$d"; })"
mkdir -p "$HRT_DIR/zsh"
chmod 700 "$HRT_DIR"
export HRT_DIR HRT_LOGIN=1

cat > "$HRT_DIR/bashrc" <<'__HRT_EOF__'
if [ -n "$HRT_LOGIN" ]; then
  [ -f /etc/profile ] && . /etc/profile
  for __hrt_f in "$HOME/.bash_profile" "$HOME/.bash_login" "$HOME/.profile"; do
    if [ -f "$__hrt_f" ]; then . "$__hrt_f"; break; fi
  done
  unset __hrt_f
else
  [ -f "$HOME/.bashrc" ] && . "$HOME/.bashrc"
fi
__hrt_histnum() { HISTTIMEFORMAT= builtin history 1 | sed -n 's/^ *\([0-9][0-9]*\).*/\1/p'; }
__hrt_histcmd() { HISTTIMEFORMAT= builtin history 1 | sed 's/^ *[0-9][0-9]*[* ] *//'; }
__hrt_last="$(__hrt_histnum)"
__hrt_first=1
__hrt_prompt() {
  local __hrt_ec=$?
  if [ -z "$__hrt_first" ]; then
    local __hrt_n
    __hrt_n="$(__hrt_histnum)"
    if [ -n "$__hrt_n" ] && [ "$__hrt_n" != "$__hrt_last" ]; then
      __hrt_last="$__hrt_n"
      printf '\033]6973;cmd;%s\007' "$(__hrt_histcmd | base64 | tr -d '\n\r')"
    fi
    printf '\033]133;D;%s\007' "$__hrt_ec"
  fi
  __hrt_first=
  printf '\033]133;A\007'
  return $__hrt_ec
}
case ";${PROMPT_COMMAND};" in
  *";__hrt_prompt;"*) ;;
  *) PROMPT_COMMAND="__hrt_prompt${PROMPT_COMMAND:+;$PROMPT_COMMAND}" ;;
esac
PS0=$'\033]133;C\007'"${PS0}"
PS1="${PS1}\[\033]133;B\007\]"
rm -rf "$HRT_DIR" 2>/dev/null
unset HRT_DIR HRT_LOGIN HRT_SHELL HRT_SETUP
__HRT_EOF__

cat > "$HRT_DIR/zsh/.zshenv" <<'__HRT_EOF__'
HRT_ZDOTDIR="$ZDOTDIR"
ZDOTDIR="${HRT_USER_ZDOTDIR:-$HOME}"
[ -f "$ZDOTDIR/.zshenv" ] && . "$ZDOTDIR/.zshenv"
HRT_USER_ZDOTDIR="$ZDOTDIR"
ZDOTDIR="$HRT_ZDOTDIR"
__HRT_EOF__

cat > "$HRT_DIR/zsh/.zprofile" <<'__HRT_EOF__'
ZDOTDIR="$HRT_USER_ZDOTDIR"
[ -f "$ZDOTDIR/.zprofile" ] && . "$ZDOTDIR/.zprofile"
ZDOTDIR="$HRT_ZDOTDIR"
__HRT_EOF__

cat > "$HRT_DIR/zsh/.zshrc" <<'__HRT_EOF__'
ZDOTDIR="$HRT_USER_ZDOTDIR"
[ -f "$ZDOTDIR/.zshrc" ] && . "$ZDOTDIR/.zshrc"
ZDOTDIR="$HRT_ZDOTDIR"
__hrt_preexec() {
  printf '\033]6973;cmd;%s\007' "$(printf '%s' "$1" | base64 | tr -d '\n\r')"
  printf '\033]133;C\007'
  __hrt_ran=1
}
__hrt_precmd() {
  local __hrt_ec=$?
  if [ -n "$__hrt_ran" ]; then printf '\033]133;D;%s\007' "$__hrt_ec"; fi
  __hrt_ran=
  printf '\033]133;A\007'
  return $__hrt_ec
}
autoload -Uz add-zsh-hook
preexec_functions=(__hrt_preexec $preexec_functions)
precmd_functions=(__hrt_precmd $precmd_functions)
PS1="${PS1}%{$(printf '\033]133;B\007')%}"
__HRT_EOF__

cat > "$HRT_DIR/zsh/.zlogin" <<'__HRT_EOF__'
ZDOTDIR="$HRT_USER_ZDOTDIR"
[ -f "$ZDOTDIR/.zlogin" ] && . "$ZDOTDIR/.zlogin"
rm -rf "$HRT_DIR" 2>/dev/null
unset HRT_DIR HRT_ZDOTDIR HRT_USER_ZDOTDIR HRT_LOGIN HRT_SHELL HRT_SETUP
__HRT_EOF__

__hrt_sh="${HRT_SHELL:-$SHELL}"
if [ -z "$__hrt_sh" ]; then __hrt_sh="$(getent passwd "$(id -un)" 2>/dev/null | cut -d: -f7)"; fi
[ -z "$__hrt_sh" ] && __hrt_sh=/bin/sh
unset HRT_SETUP
case "$__hrt_sh" in
  *zsh) export HRT_USER_ZDOTDIR="${ZDOTDIR:-$HOME}" ZDOTDIR="$HRT_DIR/zsh"; exec "$__hrt_sh" -l ;;
  *bash) exec "$__hrt_sh" --rcfile "$HRT_DIR/bashrc" -i ;;
  *) rm -rf "$HRT_DIR"; exec "$__hrt_sh" -l ;;
esac
"#;

/// PowerShell 用。プロファイルの読み込み後に prompt 関数を包む
const PS_INIT: &str = r#"
[Console]::OutputEncoding=[Console]::InputEncoding=[System.Text.Encoding]::UTF8
$global:__hrtFirst = $true
$global:__hrtOrigPrompt = $function:prompt
function global:prompt {
  $hrtOk = $global:?
  $hrtCode = $global:LASTEXITCODE
  $e = [char]27; $b = [char]7
  $s = ''
  $h = Get-History -Count 1
  # 最初のプロンプト: この初期化そのものが履歴に入っていることがあるので、コマンドとして送らない
  if ($global:__hrtFirst) {
    $global:__hrtFirst = $false
    $global:__hrtLastId = if ($h) { $h.Id } else { $null }
  } elseif ($h -and $h.Id -ne $global:__hrtLastId) {
    $global:__hrtLastId = $h.Id
    $c = [Convert]::ToBase64String([Text.Encoding]::UTF8.GetBytes($h.CommandLine))
    if ($hrtOk) { $ec = 0 } elseif ($hrtCode) { $ec = $hrtCode } else { $ec = 1 }
    $s += "$e]6973;cmd;$c$b$e]133;D;$ec$b"
  }
  $s += "$e]133;A$b"
  $p = & $global:__hrtOrigPrompt
  $global:LASTEXITCODE = $hrtCode
  "$s$p$e]133;B$b"
}
"#;

/// `sh -c 'eval "$HRT_SETUP"'` の HRT_SETUP に入れるスクリプト
pub fn setup_script() -> &'static str {
    SETUP_SH
}

/// `-EncodedCommand` に渡す PowerShell の初期化（UTF-16LE の base64）
pub fn powershell_encoded() -> String {
    let utf16: Vec<u8> = PS_INIT
        .encode_utf16()
        .flat_map(|u| u.to_le_bytes())
        .collect();
    base64::engine::general_purpose::STANDARD.encode(utf16)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn powershell_is_utf16le_base64() {
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(powershell_encoded())
            .unwrap();
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| u16::from_le_bytes(*c))
            .collect();
        assert_eq!(String::from_utf16(&units).unwrap(), PS_INIT);
    }

    /// 最初のプロンプトでは、初期化スクリプトを実行したコマンドとして送らない
    #[test]
    fn powershell_skips_first_prompt_history() {
        assert!(PS_INIT.contains("$global:__hrtFirst = $true"));
        let first = PS_INIT.find("if ($global:__hrtFirst)").unwrap();
        let emit = PS_INIT.find("6973;cmd;").unwrap();
        assert!(first < emit);
    }

    #[test]
    fn heredocs_are_balanced() {
        let opens = SETUP_SH.matches("<<'__HRT_EOF__'").count();
        let closes = SETUP_SH.lines().filter(|l| *l == "__HRT_EOF__").count();
        assert_eq!(opens, 5);
        assert_eq!(opens, closes);
    }
}
