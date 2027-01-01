# shellcheck shell=bash
# scripts/release.sh 가 순서대로 source 한다. 단독 실행하지 않는다.
# 릴리스 공통 출력 도우미와 minisign 키 ID 추출.

# --- 출력 도우미 ---
step() { printf '\n\033[1;34m▸ %s\033[0m\n' "$*"; }
info() { printf '  %s\n' "$*"; }
warn() { printf '\033[1;33m  ! %s\033[0m\n' "$*"; }
die()  { printf '\n\033[1;31m✗ %s\033[0m\n' "$*" >&2; exit 1; }

# Tauri 형식 minisign 공개키/서명에서 8바이트 키 ID를 추출한다(서명 수학 검증이 아닌 키 일치 확인용).
minisign_keyid() {
  base64 -d 2>/dev/null | sed -n '2p' | base64 -d 2>/dev/null | od -An -tx1 -j2 -N8 2>/dev/null | tr -d ' \n'
}

# 업데이트 서명. env 의 인자로 넘기면 키가 프로세스 목록에 잠깐 보이므로 하위 셸에서 export 한다.
sign_update_file() (
  export TAURI_SIGNING_PRIVATE_KEY="$UPDATER_KEY_VALUE"
  export TAURI_SIGNING_PRIVATE_KEY_PASSWORD="$CRED_UPDATER_PASS"
  npx --no-install tauri signer sign "$1"
)
