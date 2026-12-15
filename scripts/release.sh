#!/usr/bin/env bash
#
# Kura 배포본 만들기 — 서명(Developer ID) → 공증(notarization) → 스테이플 → 검증
#
#   ./scripts/release.sh                 배포용 DMG 한 개 만들기 (Apple Silicon)
#   ./scripts/release.sh --universal     인텔 맥까지 도는 유니버설 빌드
#   ./scripts/release.sh --no-notarize   서명만 (공증 자격증명 없이 파이프라인 점검용)
#   ./scripts/release.sh --plain-dmg     DMG 안 아이콘 배치 생략 (Finder 권한 없는 환경)
#   ./scripts/release.sh --skip-tests    테스트 건너뛰기 (권장하지 않음)
#   ./scripts/release.sh --publish       빌드·검증이 통과하면 그대로 배포까지
#                                        태그 → 릴리스 업로드 → 업로드본 재검증 → 캐스크 갱신·푸시
#   ./scripts/release.sh --publish --yes 배포 직전 확인 프롬프트를 생략
#   ./scripts/release.sh --publish --replace-assets
#                                        이미 올라간 자산을 이번 빌드로 덮어쓴다 (재실행 복구용)
#   ./scripts/release.sh --resume-publish
#                                        빌드·공증은 건너뛰고 지난 빌드 산출물로 배포 단계만 재실행
#                                        (커밋·버전·sha256 대조 통과 시에만 진행)
#
# 1회 설정과 자격증명 구성은 docs/RELEASE.md 참고.
#
# 공증 통과 후 발급된 티켓을 staple 로 DMG 에 내장해 오프라인에서도
# Gatekeeper 경고 없이 열리게 한다.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

# 릴리스 및 업데이트 엔드포인트의 기준 리포지토리(origin 일치 여부는 사전 점검에서 검증).
GH_REPO_SLUG="dinggi5/kura"
TAP_REPO_SLUG="dinggi5/homebrew-tap"

# --- 출력 도우미 ---
step() { printf '\n\033[1;34m▸ %s\033[0m\n' "$*"; }
info() { printf '  %s\n' "$*"; }
warn() { printf '\033[1;33m  ! %s\033[0m\n' "$*"; }
die()  { printf '\n\033[1;31m✗ %s\033[0m\n' "$*" >&2; exit 1; }

# Tauri 형식 minisign 공개키/서명에서 8바이트 키 ID를 추출한다(서명 수학 검증이 아닌 키 일치 확인용).
minisign_keyid() {
  base64 -d 2>/dev/null | sed -n '2p' | base64 -d 2>/dev/null | od -An -tx1 -j2 -N8 2>/dev/null | tr -d ' \n'
}

# --- 인자 ---
UNIVERSAL=0
NOTARIZE=1
RUN_TESTS=1
ALLOW_DIRTY=0
PLAIN_DMG=0
PUBLISH=0
ASSUME_YES=0
REPLACE_ASSETS=0
RESUME=0
for arg in "$@"; do
  case "$arg" in
    --universal)   UNIVERSAL=1 ;;
    --publish)     PUBLISH=1 ;;
    --resume-publish) PUBLISH=1; RESUME=1 ;;
    --yes|-y)      ASSUME_YES=1 ;;
    --replace-assets) REPLACE_ASSETS=1 ;;
    --no-notarize) NOTARIZE=0 ;;
    --skip-tests)  RUN_TESTS=0 ;;
    --allow-dirty) ALLOW_DIRTY=1 ;;
    --plain-dmg)   PLAIN_DMG=1 ;;
    -h|--help)     sed -n '3,22p' "$0"; exit 0 ;;
    *)             die "모르는 옵션: $arg  (--help 로 사용법 확인)" ;;
  esac
done

[[ $REPLACE_ASSETS -eq 0 || $PUBLISH -eq 1 ]] || die "--replace-assets 는 --publish 와 같이 쓴다"

# --- 0. 자격증명 불러오기 ---
# scripts/release.env 는 .gitignore 대상이라 워크트리에서는 메인 워킹트리 경로로 폴백한다.
ENV_FILE="$REPO_ROOT/scripts/release.env"
if [[ ! -f "$ENV_FILE" ]]; then
  common_dir="$(git rev-parse --git-common-dir 2>/dev/null || true)"
  if [[ -n "$common_dir" ]]; then
    main_root="$(cd "$common_dir/.." 2>/dev/null && pwd || true)"
    if [[ -n "$main_root" && "$main_root" != "$REPO_ROOT" && -f "$main_root/scripts/release.env" ]]; then
      ENV_FILE="$main_root/scripts/release.env"
      info "자격증명을 메인 워킹트리에서 읽는다: $ENV_FILE"
    fi
  fi
fi
if [[ -f "$ENV_FILE" ]]; then
  perms="$(stat -f '%Lp' "$ENV_FILE")"
  # 그룹/타 사용자 접근 비트가 켜져 있으면 정식 공증 배포를 차단한다(400·600 허용).
  if (( 8#$perms & 077 )); then
    if [[ $NOTARIZE -eq 1 ]]; then
      die "$ENV_FILE 권한이 $perms 다. 다른 로컬 계정이 읽을 수 있는 자격증명으로는 정식 배포를 만들지 않는다:  chmod 600 $ENV_FILE"
    fi
    warn "$ENV_FILE 권한이 $perms 다. chmod 600 을 권함"
  fi
  . "$ENV_FILE"
  info "자격증명: $ENV_FILE"
else
  info "release.env 없음(워크트리·메인 양쪽) — 환경변수를 그대로 사용"
fi

# 자격증명은 셸 변수(CRED_*)로 옮기고 환경에서 제거해 테스트·컴파일 단계의 의존성 스크립트 노출을 막는다.
CRED_IDENTITY="${APPLE_SIGNING_IDENTITY:-}"
CRED_API_KEY="${APPLE_API_KEY:-}"
CRED_API_ISSUER="${APPLE_API_ISSUER:-}"
CRED_API_KEY_PATH="${APPLE_API_KEY_PATH:-}"
CRED_APPLE_ID="${APPLE_ID:-}"
CRED_PASSWORD="${APPLE_PASSWORD:-}"
CRED_TEAM_ID="${APPLE_TEAM_ID:-}"
CRED_UPDATER_KEY="${TAURI_SIGNING_PRIVATE_KEY:-}"
CRED_UPDATER_KEY_PATH="${TAURI_SIGNING_PRIVATE_KEY_PATH:-}"
CRED_UPDATER_PASS="${TAURI_SIGNING_PRIVATE_KEY_PASSWORD:-}"
unset APPLE_SIGNING_IDENTITY APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH \
      APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID \
      TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PATH TAURI_SIGNING_PRIVATE_KEY_PASSWORD

# 실패 종료 시 이번 실행이 만든 미완성 DMG 를 *.FAILED.dmg 로 격리해 정상 산출물로 오인하지 않게 한다.
PROBE_DIR=""
NOTARY_ERR=""
UPDATER_DIR=""
BUNDLE_DIR=""
OWNS_OUTPUT=0
RELEASE_OK=0
cleanup() {
  if [[ -n "$PROBE_DIR" ]]; then rm -rf "$PROBE_DIR"; fi
  if [[ -n "$NOTARY_ERR" ]]; then rm -f "$NOTARY_ERR"; fi
  if [[ -n "$UPDATER_DIR" ]]; then rm -rf "$UPDATER_DIR"; fi
  # 이번 실행이 출력 폴더를 비운 뒤(OWNS_OUTPUT=1) 실패한 경우에만 처리한다.
  if [[ $RELEASE_OK -eq 1 || $OWNS_OUTPUT -eq 0 || ! -d "$BUNDLE_DIR/dmg" ]]; then return 0; fi
  local f dest
  for f in "$BUNDLE_DIR"/dmg/*.dmg; do
    [[ -f "$f" ]] || continue
    case "${f##*/}" in rw.*|*.FAILED.dmg) continue ;; esac
    dest="${f%.dmg}.FAILED.dmg"
    # BSD mv -n 은 대상이 존재해도 0을 반환하므로 원본 소멸 여부로 이동을 판정한다.
    if mv -n "$f" "$dest" 2>/dev/null && [[ ! -f "$f" ]]; then
      warn "실패한 산출물을 $dest 로 옮겼다 — 배포하면 안 된다"
    else
      warn "실패한 산출물이 $f 에 그대로 있다 — 배포하면 안 된다"
    fi
  done
}
trap cleanup EXIT

# --- 1. 사전 점검 ---
step "사전 점검"

[[ "$(uname -s)" == "Darwin" ]] || die "macOS 에서만 돈다"

# 기본 배포본은 Homebrew 캐스크(arch: :arm64)와 맞춰 Apple Silicon 전용으로 제한한다.
if [[ $UNIVERSAL -eq 0 && "$(uname -m)" != "arm64" ]]; then
  die "여기는 $(uname -m) 다. 배포본은 Apple Silicon(arm64) 에서 빌드해야 한다 (인텔까지 덮으려면 --universal)"
fi
command -v xcrun >/dev/null || die "xcrun 이 없다. Xcode 또는 Command Line Tools 설치 필요"
xcrun notarytool --version >/dev/null 2>&1 || die "notarytool 이 없다. Xcode 14 이상 필요"
npx --no-install mcpb --version >/dev/null 2>&1 || die \
  "mcpb CLI 가 없다. 의존성을 설치할 것:  npm install"

# 서명 인증서 이름에는 실명이 포함되므로 환경변수로만 받는다.
[[ -n "$CRED_IDENTITY" ]] || die \
  "APPLE_SIGNING_IDENTITY 가 비어 있다. scripts/release.env 에 Developer ID Application 인증서 이름을 넣을 것 (docs/RELEASE.md 참고)"

IDENTITIES="$(security find-identity -v -p codesigning)"
grep -Fq "$CRED_IDENTITY" <<<"$IDENTITIES" || die \
  "키체인에서 인증서를 못 찾음: $CRED_IDENTITY"$'\n'"현재 쓸 수 있는 인증서:"$'\n'"$IDENTITIES"
[[ "$CRED_IDENTITY" == "Developer ID Application:"* ]] || die \
  "배포용 서명에는 'Developer ID Application' 인증서가 필요하다. 'Apple Development' 는 내 맥에서 돌려보는 용도라 남에게 주면 Gatekeeper 가 막는다"
info "서명 인증서 확인됨"

# 공증 필수 조건인 보안 타임스탬프 부착 여부를 빌드 전에 시험 서명으로 확인한다.
if [[ $NOTARIZE -eq 1 ]]; then
  PROBE_DIR="$(mktemp -d)"
  cp /usr/bin/true "$PROBE_DIR/probe"
  if ! PROBE_ERR="$(codesign --force --options runtime -s "$CRED_IDENTITY" "$PROBE_DIR/probe" 2>&1)"; then
    warn "codesign 이 남긴 말:"
    printf '%s\n' "$PROBE_ERR" | sed 's/^/  /'
    die "시험 서명이 실패했다. 키체인이 잠겨 있거나(로그인 키체인 잠금 해제), 인증서에 개인키가 없거나, 키체인 접근 허용 팝업을 놓쳤을 수 있다"
  fi
  grep -q '^Timestamp=' <<<"$(codesign -dvvv "$PROBE_DIR/probe" 2>&1)" || die \
"이 인증서로 서명하면 보안 타임스탬프가 안 붙는다 (Signed Time 만 있고 Timestamp 가 없음).
   그대로 올리면 애플이 공증을 거부한다.
   - timestamp.apple.com 에 닿는지 (VPN·프록시·방화벽) 확인할 것
   - 'Apple Development' 인증서로는 원래 안 붙는다. 'Developer ID Application' 인지 확인할 것"
  info "보안 타임스탬프 확인됨"
fi

# CI 환경변수가 있으면 Tauri 번들러가 Finder 배치를 생략하므로 --plain-dmg 와 동일하게 취급한다.
if [[ $PLAIN_DMG -eq 0 && -n "${CI:-}" ]]; then
  PLAIN_DMG=1
  info "CI 환경변수가 이미 설정돼 있다 — --plain-dmg 와 같이 동작한다"
fi

# DMG 아이콘 배치에 필요한 Finder 자동화 권한을 빌드 전에 확인한다.
if [[ $PLAIN_DMG -eq 0 ]]; then
  osascript -e 'tell application "Finder" to return name of startup disk' >/dev/null 2>&1 || die \
"Finder 제어 권한이 없어 DMG 만드는 마지막 단계에서 실패한다.
   - 방금 뜬 '제어하려고 합니다' 팝업이 있으면 '승인' 을 누르고 다시 실행할 것
   - 이미 거부했다면: 시스템 설정 → 개인정보 보호 및 보안 → 자동화 → (지금 쓰는 터미널 앱) → Finder 켜기
   - 창 배치를 포기하고 그냥 만들려면: ./scripts/release.sh --plain-dmg"
  info "Finder 제어 권한 확인됨"
else
  warn "DMG 안 아이콘 배치를 건너뛴다 (설치 동작은 같고 모양만 밋밋해진다)"
fi

# 공증 자격증명 — App Store Connect API 키(권장) 또는 앱 암호, 둘 중 하나 완비.
NOTARY_AUTH=()
if [[ $NOTARIZE -eq 1 ]]; then
  if [[ -n "$CRED_API_KEY" || -n "$CRED_API_ISSUER" || -n "$CRED_API_KEY_PATH" ]]; then
    [[ -n "$CRED_API_KEY" && -n "$CRED_API_ISSUER" && -n "$CRED_API_KEY_PATH" ]] || die \
      "API 키 방식은 APPLE_API_KEY(키 ID)·APPLE_API_ISSUER·APPLE_API_KEY_PATH 세 개가 다 있어야 한다"
    [[ -r "$CRED_API_KEY_PATH" ]] || die "API 키 파일을 못 읽음: $CRED_API_KEY_PATH"
    NOTARY_AUTH=(--key "$CRED_API_KEY_PATH" --key-id "$CRED_API_KEY" --issuer "$CRED_API_ISSUER")
    info "공증 자격증명: App Store Connect API 키"
  elif [[ -n "$CRED_APPLE_ID" || -n "$CRED_PASSWORD" || -n "$CRED_TEAM_ID" ]]; then
    [[ -n "$CRED_APPLE_ID" && -n "$CRED_PASSWORD" && -n "$CRED_TEAM_ID" ]] || die \
      "앱 암호 방식은 APPLE_ID·APPLE_PASSWORD·APPLE_TEAM_ID 세 개가 다 있어야 한다"
    NOTARY_AUTH=(--apple-id "$CRED_APPLE_ID" --password "$CRED_PASSWORD" --team-id "$CRED_TEAM_ID")
    info "공증 자격증명: 앱 전용 암호"
    warn "앱 암호는 notarytool 실행 중 프로세스 인자로 잠깐 노출된다. 여러 사람이 쓰는 맥이면 API 키 방식을 쓸 것"
  else
    die "공증 자격증명이 없다. docs/RELEASE.md 를 보고 scripts/release.env 를 채울 것 (점검만 하려면 --no-notarize)"
  fi
else
  warn "--no-notarize: 서명만 한다. 이 결과물은 남에게 주면 Gatekeeper 가 막는다"
fi

# --- 배포 준비 점검 (--publish) ---
# 빌드·공증 전에 배포 전제 조건을 모두 검증해 중간 실패로 인한 수동 개입을 방지한다.
CASK_FILE=""
TAP_DIR=""
if [[ $PUBLISH -eq 1 ]]; then
  [[ $NOTARIZE -eq 1 ]] || die "--publish 는 공증한 산출물에만 쓴다 (--no-notarize 와 같이 쓸 수 없다)"
  [[ $REPLACE_ASSETS -eq 0 ]] || warn "--replace-assets: 이미 올라간 자산을 이번 빌드로 덮어쓴다"
  [[ $RUN_TESTS -eq 1 ]] || die "--publish 와 --skip-tests 는 같이 못 쓴다. 배포본은 테스트를 통과한 소스에서 나와야 한다"
  # 캐스크 URL과 아키텍처 조건이 arm64 고정이라 유니버설 배포는 막는다.
  [[ $UNIVERSAL -eq 0 ]] || die \
    "--publish 와 --universal 은 아직 같이 못 쓴다. 캐스크 URL 이 _aarch64.dmg 로 고정돼 있어
   유니버설 산출물을 올리면 받는 쪽에서 404 가 난다 (캐스크를 먼저 고쳐야 한다)"
  command -v gh >/dev/null || die "gh 가 없다:  brew install gh"
  gh auth status >/dev/null 2>&1 || die "gh 로그인이 안 돼 있다:  gh auth login"
  command -v curl >/dev/null || die "curl 이 없다 (업로드본 재검증에 쓴다)"
  command -v brew >/dev/null || die "brew 가 없다 — 캐스크를 갱신할 수 없다"
  TAP_DIR="$(brew --repository dinggi5/homebrew-tap 2>/dev/null || true)"
  [[ -n "$TAP_DIR" && -d "$TAP_DIR/.git" ]] || die \
    "Homebrew tap 이 안 깔려 있다:  brew tap dinggi5/tap"
  CASK_FILE="$TAP_DIR/Casks/kura.rb"
  [[ -f "$CASK_FILE" ]] || die "캐스크 파일이 없다: $CASK_FILE"
  [[ -z "$(git -C "$TAP_DIR" status --porcelain)" ]] || die \
    "tap 에 커밋 안 된 변경이 있다: $TAP_DIR (정리한 뒤 다시 돌릴 것)"
  TAP_BRANCH="$(git -C "$TAP_DIR" rev-parse --abbrev-ref HEAD 2>/dev/null || echo HEAD)"
  [[ "$TAP_BRANCH" == "main" ]] || die "tap 이 main 이 아니라 '$TAP_BRANCH' 다: $TAP_DIR"

  # 태그 푸시 대상과 릴리스 대상 리포가 일치하는지 fetch·push URL 전체를 호스트 경계까지 검증한다.
  check_remote_url() {   # $1 = 이름, $2 = URL, $3 = 기대 슬러그
    case "${2%.git}" in
      "https://github.com/$3"|"http://github.com/$3"|"git@github.com:$3"|"ssh://git@github.com/$3") return 0 ;;
      *) die "$1 이 $3 가 아니다: ${2:-(없음)}
   여기서 멈추지 않으면 밀어 넣는 곳과 릴리스를 만드는 곳이 갈린다." ;;
    esac
  }
  check_remote_urls() {  # $1 = 이름, $2 = 리포 경로, $3 = 기대 슬러그
    # process substitution 은 종료 코드를 숨기므로 fetch/push URL 목록을 각각 변수에 받아 검사한다.
    local fetch_urls push_urls u n=0
    fetch_urls="$(git -C "$2" remote get-url --all origin 2>/dev/null)" \
      || die "$1 의 fetch URL 을 읽지 못했다 ($2)"
    push_urls="$(git -C "$2" remote get-url --push --all origin 2>/dev/null)" \
      || die "$1 의 push URL 을 읽지 못했다 ($2)"
    while read -r u; do
      [[ -n "$u" ]] || continue
      n=$((n+1)); check_remote_url "$1" "$u" "$3"
    done <<<"$fetch_urls"$'\n'"$push_urls"
    [[ $n -gt 0 ]] || die "$1 원격 URL 이 하나도 없다 ($2)"
  }
  check_remote_urls "origin" "$REPO_ROOT" "$GH_REPO_SLUG"
  check_remote_urls "tap" "$TAP_DIR" "$TAP_REPO_SLUG"

  # 원격 tap 최신 정보를 기준으로 롤백 여부와 미푸시 커밋을 사전 검증한다(fail-closed).
  git -C "$TAP_DIR" fetch -q origin main 2>/dev/null \
    || die "tap 원격을 받아오지 못했다: $TAP_DIR (네트워크·권한 확인). 오래된 정보로 배포하지 않는다"
  TAP_AHEAD="$(git -C "$TAP_DIR" rev-list --count origin/main..main 2>/dev/null || echo "?")"
  [[ "$TAP_AHEAD" == "0" ]] || die \
    "tap 에 안 밀린 커밋이 $TAP_AHEAD 개 있다: $TAP_DIR
   먼저 확인하고 밀거나 되돌릴 것:  git -C \"$TAP_DIR\" log origin/main..main"

  UPDATER_ENDPOINT="$(python3 -c 'import json;print((json.load(open("src-tauri/tauri.conf.json")).get("plugins",{}).get("updater",{}).get("endpoints") or [""])[0])')"
  [[ "$UPDATER_ENDPOINT" == "https://github.com/$GH_REPO_SLUG/releases/latest/download/latest.json" ]] || die \
    "tauri.conf.json 의 업데이트 엔드포인트가 $GH_REPO_SLUG 를 안 가리킨다:
   $UPDATER_ENDPOINT"
  info "배포 준비 확인됨 (gh 로그인 · origin/tap 원격 확인 · 엔드포인트 일치)"
fi

# --- 업데이트 서명 ---
# 공개키 누락·불일치는 빌드 단계에서는 드러나지 않고 다음 업데이트 설치 때 실패하므로 사전 차단한다.
UPDATER_PUBKEY="$(python3 -c 'import json;print(json.load(open("src-tauri/tauri.conf.json")).get("plugins",{}).get("updater",{}).get("pubkey",""))')"
[[ -n "$UPDATER_PUBKEY" ]] || die \
  "tauri.conf.json 에 plugins.updater.pubkey 가 없다. 업데이트 서명 키를 만들 것 (docs/RELEASE.md '업데이트 서명 키')"
[[ "$UPDATER_PUBKEY" != "REPLACE_WITH_UPDATER_PUBLIC_KEY" ]] || die \
  "plugins.updater.pubkey 가 아직 자리표시자다. 이대로 내면 앱은 멀쩡히 돌지만 **다음 버전을 아무도 설치할 수 없다**.
   docs/RELEASE.md '업데이트 서명 키' 를 보고 키를 만들어 공개키를 넣을 것."
UPDATER_KEYID="$(printf '%s' "$UPDATER_PUBKEY" | minisign_keyid)"
[[ ${#UPDATER_KEYID} -eq 16 ]] || die \
  "plugins.updater.pubkey 를 minisign 공개키로 해석하지 못했다. 값이 .key.pub 파일 내용 그대로인지 확인할 것"
info "업데이트 공개키 ID $UPDATER_KEYID"

if [[ -n "$CRED_UPDATER_KEY_PATH" ]]; then
  [[ -f "$CRED_UPDATER_KEY_PATH" ]] || die "TAURI_SIGNING_PRIVATE_KEY_PATH 가 가리키는 파일이 없다: $CRED_UPDATER_KEY_PATH"
  updperms="$(stat -f '%Lp' "$CRED_UPDATER_KEY_PATH")"
  if (( 8#$updperms & 077 )); then
    if [[ $NOTARIZE -eq 1 ]]; then
      die "업데이트 서명 키 권한이 $updperms 다. 다른 로컬 계정이 읽을 수 있는 키로는 정식 배포를 만들지 않는다:  chmod 600 $CRED_UPDATER_KEY_PATH"
    fi
    warn "업데이트 서명 키 권한이 $updperms 다. chmod 600 을 권함"
  fi
  info "업데이트 서명 키: $CRED_UPDATER_KEY_PATH"
elif [[ -n "$CRED_UPDATER_KEY" ]]; then
  info "업데이트 서명 키: 환경변수 내용"
else
  die "업데이트 서명 키가 없다. scripts/release.env 에 TAURI_SIGNING_PRIVATE_KEY_PATH 와
   TAURI_SIGNING_PRIVATE_KEY_PASSWORD 를 넣을 것 (docs/RELEASE.md).
   키 없이 빌드하면 서명 없는 업데이트 산출물이 나오고, 그건 아무도 설치할 수 없다."
fi
[[ -n "$CRED_UPDATER_PASS" ]] || warn \
  "TAURI_SIGNING_PRIVATE_KEY_PASSWORD 가 비어 있다. 키에 암호가 걸려 있으면 빌드가 입력을 기다리며 멈춘다"

# 일곱 개 메타데이터 파일의 버전 일치 검증.
crate_version() {
  awk '/^\[package\]/{p=1;next}/^\[/{p=0}p&&/^version *=/{gsub(/[" ]/,"");sub(/^version=/,"");print;exit}' "$1"
}
VERSION_CONF="$(python3 -c 'import json;print(json.load(open("src-tauri/tauri.conf.json"))["version"])')"
VERSION_PKG="$(python3 -c 'import json;print(json.load(open("package.json"))["version"])')"
VERSION_CARGO="$(crate_version src-tauri/Cargo.toml)"
VERSION_MCP="$(crate_version kura-mcp/Cargo.toml)"
VERSION_SHARED="$(crate_version packages/kura-shared/Cargo.toml)"
VERSION_MCPB="$(python3 -c 'import json;print(json.load(open("mcpb/manifest.json"))["version"])')"
VERSION_LOCK="$(python3 -c 'import json
d=json.load(open("package-lock.json"))
v1=d["version"]; v2=d.get("packages",{}).get("",{}).get("version",v1)
print(v1 if v1==v2 else f"{v1}!={v2}")')"
[[ "$VERSION_CONF" == "$VERSION_PKG" && "$VERSION_CONF" == "$VERSION_CARGO" && "$VERSION_CONF" == "$VERSION_MCP" && "$VERSION_CONF" == "$VERSION_SHARED" && "$VERSION_CONF" == "$VERSION_MCPB" && "$VERSION_LOCK" == "$VERSION_CONF" ]] || die \
  "버전 불일치 — tauri.conf.json=$VERSION_CONF / package.json=$VERSION_PKG / src-tauri/Cargo.toml=$VERSION_CARGO / kura-mcp/Cargo.toml=$VERSION_MCP / packages/kura-shared/Cargo.toml=$VERSION_SHARED / mcpb/manifest.json=$VERSION_MCPB / package-lock.json=$VERSION_LOCK"
info "버전 $VERSION_CONF (일곱 파일 일치)"
HOST_TRIPLE="$(rustc -vV | awk '/^host:/{print $2}')" \
  || die "rustc 로 호스트 타깃을 알아내지 못했다"
[[ -n "$HOST_TRIPLE" ]] || die "rustc -vV 에 host 줄이 없다"
for m in packages/kura-shared/Cargo.toml kura-mcp/Cargo.toml src-tauri/Cargo.toml; do
  if ! META_ERR="$(cargo metadata --format-version 1 --locked --offline --filter-platform "$HOST_TRIPLE" --manifest-path "$m" 2>&1 >/dev/null)"; then
    die "Cargo.lock 사전 점검 실패 ($m) — 잠금 파일이 오래됐거나 오프라인 캐시가 부족하다.
$META_ERR
(잠금 파일 갱신: cargo metadata --format-version 1 --offline --filter-platform $HOST_TRIPLE --manifest-path $m >/dev/null)"
  fi
done
info "Cargo.lock 정합 (세 크레이트)"

IS_DIRTY=0
if [[ -n "$(git status --porcelain)" ]]; then
  if [[ $ALLOW_DIRTY -eq 1 ]]; then
    IS_DIRTY=1
    [[ $PUBLISH -eq 0 ]] || die "--publish 와 --allow-dirty 는 같이 못 쓴다. 이 DMG 에는 어느 커밋에도 없는 코드가 들어간다"
    warn "커밋 안 된 변경이 있는 채로 빌드한다 (--allow-dirty)"
  else
    git status --short
    die "커밋 안 된 변경이 있다. 커밋하고 다시 돌리거나 --allow-dirty 를 붙일 것"
  fi
fi
GIT_SHA="$(git rev-parse --short HEAD)"
HEAD_BEFORE="$(git rev-parse HEAD)"
info "커밋 $GIT_SHA"

# 태그와 빌드 소스의 일치 및 릴리스 노트 존재 여부 확인.
VERSION_TAG="v$VERSION_CONF"
if [[ $PUBLISH -eq 1 && ! -f "docs/release-notes/$VERSION_TAG.md" ]]; then
  die "릴리스 노트가 없다: docs/release-notes/$VERSION_TAG.md
   업데이트 승인 화면에 그대로 뜨는 글이라, 배포에는 필수다 (docs/RELEASE.md '릴리스 노트 파일')"
fi

# 원격 tap 기준으로 캐스크 버전이 내려가는 배포를 빌드 전에 차단한다.
if [[ $PUBLISH -eq 1 ]]; then
  CASK_VERSION_REMOTE="$(git -C "$TAP_DIR" show origin/main:Casks/kura.rb 2>/dev/null \
    | sed -n 's/^ *version "\(.*\)"$/\1/p' | head -1 || true)"
  [[ -n "$CASK_VERSION_REMOTE" ]] || die \
    "원격 tap 의 캐스크 버전을 읽지 못했다 (origin/main:Casks/kura.rb).
   버전이 내려가는 배포를 막을 수 없으므로 여기서 멈춘다: $TAP_DIR"
  if [[ "$CASK_VERSION_REMOTE" != "$VERSION_CONF" ]]; then
    LOWER="$(printf '%s\n%s\n' "$CASK_VERSION_REMOTE" "$VERSION_CONF" | sort -V | head -1)"
    [[ "$LOWER" == "$CASK_VERSION_REMOTE" ]] || die \
      "원격 캐스크가 $CASK_VERSION_REMOTE 인데 이번 배포는 $VERSION_CONF 다 — 버전을 되돌리게 된다.
   릴리스를 만들기 전에 멈춘다. 의도한 롤백이면 캐스크를 손으로 고칠 것."
  fi
  info "캐스크 버전 확인: 원격 $CASK_VERSION_REMOTE → $VERSION_CONF"
fi
if git rev-parse -q --verify "refs/tags/$VERSION_TAG" >/dev/null; then
  TAG_SHA="$(git rev-parse "$VERSION_TAG^{commit}")"
  HEAD_SHA="$(git rev-parse HEAD)"
  if [[ "$TAG_SHA" != "$HEAD_SHA" ]]; then
    die "태그 $VERSION_TAG 가 HEAD 가 아닌 커밋($(git rev-parse --short "$TAG_SHA"))을 가리킨다.
     이대로 배포하면 태그를 받아 빌드한 사람이 다른 소스를 얻는다.
     그 커밋을 체크아웃해 빌드하거나, 태그를 이 커밋으로 옮길 것."
  fi
  [[ $IS_DIRTY -eq 0 ]] || die \
    "태그 $VERSION_TAG 가 있는데 커밋 안 된 변경이 있다. --allow-dirty 로는 정식 배포를 만들 수 없다.
     이 DMG 에는 태그에 없는 코드가 들어가는데 서명·공증은 그대로 통과한다."
  info "태그 $VERSION_TAG = HEAD (트리 깨끗)"
fi

# --- 이어 배포 (--resume-publish) ---
# 지난 빌드의 매니페스트와 모든 산출물 sha256·공증 티켓이 일치할 때만 2~7단계를 생략한다.
MANIFEST_REL="src-tauri/target/release/bundle/macos/release-manifest.env"
if [[ $RESUME -eq 1 ]]; then
  step "지난 빌드 산출물 대조 (--resume-publish)"
  [[ $UNIVERSAL -eq 0 ]] || die "--resume-publish 는 --universal 과 같이 못 쓴다"
  [[ -f "$MANIFEST_REL" ]] || die "지난 빌드의 지문 파일($MANIFEST_REL)이 없다 — 이어 할 빌드가 없으니 --publish 로 처음부터"
  # shellcheck disable=SC1090
  source "$MANIFEST_REL"
  [[ "${M_GIT:-}" == "$(git rev-parse HEAD)" ]] || die "지난 빌드는 커밋 ${M_GIT:-?} 의 것이다(지금 HEAD $(git rev-parse --short HEAD)). --publish 로 처음부터"
  [[ "${M_VERSION:-}" == "$VERSION_CONF" ]] || die "지난 빌드는 버전 ${M_VERSION:-?} 이다(지금 $VERSION_CONF). --publish 로 처음부터"
  [[ $IS_DIRTY -eq 0 ]] || die "커밋 안 된 변경이 있다"
  check_art() { # $1=경로 $2=기대 sha256
    [[ -f "$1" ]] || die "산출물이 없다: $1 — --publish 로 처음부터"
    [[ "$(shasum -a 256 "$1" | awk '{print $1}')" == "$2" ]] || die "산출물 지문이 다르다: $1 (빌드 뒤 바뀌었다) — --publish 로 처음부터"
    info "✓ $(basename "$1")"
  }
  check_art "$M_DMG" "$M_DMG_SHA"
  check_art "$M_TAR" "$M_TAR_SHA"
  check_art "$M_SIG" "$M_SIG_SHA"
  check_art "$M_LATEST" "$M_LATEST_SHA"
  check_art "$M_MCPB" "$M_MCPB_SHA"
  check_art "$M_BODY" "$M_BODY_SHA"
  xcrun stapler validate -q "$M_DMG" >/dev/null 2>&1 || die "DMG 에 공증 티켓이 없다: $M_DMG"
  DMG_PATH="$M_DMG"; UPDATER_TAR="$M_TAR"; UPDATER_SIG="$M_SIG"; LATEST_JSON="$M_LATEST"
  MCPB_PATH="$M_MCPB"; RELEASE_BODY="$M_BODY"; SHA256="$M_DMG_SHA"
  info "커밋 $GIT_SHA · 버전 $VERSION_CONF 의 산출물 그대로 — 배포 단계로 간다"
else

# --- 2. 테스트 ---
if [[ $RUN_TESTS -eq 1 ]]; then
  step "테스트"
  # tauri_build 가 externalBin·resources 존재를 컴파일 시 검증하므로 테스트 전에 생성한다.
  if [[ $UNIVERSAL -eq 1 ]]; then
    ./scripts/build-sidecars.sh aarch64-apple-darwin x86_64-apple-darwin || die "사이드카 빌드 실패"
  else
    ./scripts/build-sidecars.sh || die "사이드카 빌드 실패"
  fi
  ./scripts/build-mcpb.sh || die "확장(.mcpb) 빌드 실패"
  (cd packages/kura-shared && cargo test --locked --quiet)
  (cd src-tauri && cargo test --locked --quiet)
  (cd kura-mcp && cargo test --locked --quiet)
  npx tsc --noEmit
  info "통과"
else
  warn "--skip-tests: 테스트를 건너뛴다"
fi

# --- 3. 빌드·서명 ---
step "빌드 · 서명"

# bash 3.2 + set -u 에서 빈 배열 확장을 피하기 위해 초기 원소를 둔다.
COMPILE_ARGS=(--no-bundle)
BUNDLE_ARGS=(--bundles app,dmg)
BUNDLE_DIR="src-tauri/target/release/bundle"
APP_BIN="src-tauri/target/release/kura"
if [[ $UNIVERSAL -eq 1 ]]; then
  INSTALLED_TARGETS="$(rustup target list --installed)"
  for t in x86_64-apple-darwin aarch64-apple-darwin; do
    grep -q "^$t\$" <<<"$INSTALLED_TARGETS" || die \
      "유니버설 빌드에는 $t 타깃이 필요하다:  rustup target add $t"
  done
  COMPILE_ARGS+=(--target universal-apple-darwin)
  BUNDLE_ARGS+=(--target universal-apple-darwin)
  BUNDLE_DIR="src-tauri/target/universal-apple-darwin/release/bundle"
  APP_BIN="src-tauri/target/universal-apple-darwin/release/kura"
fi

# 사이드카와 .mcpb 확장은 자격증명을 주입하기 전에 빌드하고 STRICT 모드로 재빌드를 차단한다.
if [[ $UNIVERSAL -eq 1 ]]; then
  ./scripts/build-sidecars.sh aarch64-apple-darwin x86_64-apple-darwin || die "사이드카 빌드 실패"
else
  ./scripts/build-sidecars.sh || die "사이드카 빌드 실패"
fi

./scripts/build-mcpb.sh || die "확장(.mcpb) 빌드 실패"

# 자격증명 격리: A(컴파일)는 비밀 없이 실행하고, B(번들·서명·공증)에만 자격증명을 주입한다.
# beforeBundleCommand 를 추가할 경우 B 단계에서 실행되어 자격증명에 접근할 수 있으므로 주의한다.

# --- A. 컴파일 (자격증명 없음) ---
rm -rf "$BUNDLE_DIR/macos" "$BUNDLE_DIR/dmg"
OWNS_OUTPUT=1
env KURA_SIDECARS_STRICT=1 npm run tauri build -- "${COMPILE_ARGS[@]}"

[[ -f "$APP_BIN" ]] || die \
  "컴파일은 끝났는데 실행 파일이 없다: $APP_BIN
     tauri build --no-bundle 의 산출 위치가 바뀐 것 같다. 자격증명을 싣기 전에 멈춘다."

# --- B. 번들·서명·공증 ---
BUNDLE_ENV=("APPLE_SIGNING_IDENTITY=$CRED_IDENTITY")
if [[ $NOTARIZE -eq 1 ]]; then
  if [[ -n "$CRED_API_KEY" ]]; then
    BUNDLE_ENV+=("APPLE_API_KEY=$CRED_API_KEY" "APPLE_API_ISSUER=$CRED_API_ISSUER" "APPLE_API_KEY_PATH=$CRED_API_KEY_PATH")
  else
    BUNDLE_ENV+=("APPLE_ID=$CRED_APPLE_ID" "APPLE_PASSWORD=$CRED_PASSWORD" "APPLE_TEAM_ID=$CRED_TEAM_ID")
  fi
fi
if [[ $PLAIN_DMG -eq 1 ]]; then
  BUNDLE_ENV+=("CI=true")
fi
# Tauri 번들러는 TAURI_SIGNING_PRIVATE_KEY_PATH 를 무시하므로 파일 내용을 직접 주입한다.
if [[ -n "$CRED_UPDATER_KEY_PATH" ]]; then
  UPDATER_KEY_VALUE="$(cat "$CRED_UPDATER_KEY_PATH")" \
    || die "업데이트 서명 키 파일을 읽지 못했다: $CRED_UPDATER_KEY_PATH"
else
  UPDATER_KEY_VALUE="$CRED_UPDATER_KEY"
fi
BUNDLE_ENV+=("TAURI_SIGNING_PRIVATE_KEY=$UPDATER_KEY_VALUE")
BUNDLE_ENV+=("TAURI_SIGNING_PRIVATE_KEY_PASSWORD=$CRED_UPDATER_PASS")

env "${BUNDLE_ENV[@]}" npm run tauri bundle -- "${BUNDLE_ARGS[@]}"

# 빌드 도중 작업 트리나 HEAD 가 변경되면 태그·소스 일치를 보증할 수 없으므로 다시 검증한다.
STATUS_AFTER="$(git status --porcelain)" || die "빌드 후 git status 가 실패했다. 트리 상태를 확인하지 못했으므로 이 산출물은 보증할 수 없다"
HEAD_AFTER="$(git rev-parse HEAD)" || die "빌드 후 HEAD 를 읽지 못했다"
[[ "$HEAD_AFTER" == "$HEAD_BEFORE" ]] || die \
  "빌드 도중 HEAD 가 $GIT_SHA → $(git rev-parse --short HEAD) 로 바뀌었다. 이 DMG 가 어느 커밋에서 나온 건지 보증할 수 없다"
if [[ $IS_DIRTY -eq 0 && -n "$STATUS_AFTER" ]]; then
  git status --short
  die "빌드 도중에 작업 트리가 바뀌었다. 이 DMG 가 어느 소스에서 나온 건지 보증할 수 없다"
fi

APP_PATH="$BUNDLE_DIR/macos/Kura.app"
[[ -d "$APP_PATH" ]] || die "앱이 안 나왔다: $APP_PATH"
DMG_PATH="$(find "$BUNDLE_DIR/dmg" -maxdepth 1 -name '*.dmg' -print -quit 2>/dev/null || true)"
[[ -n "$DMG_PATH" && -f "$DMG_PATH" ]] || die "DMG 가 안 나왔다: $BUNDLE_DIR/dmg"
info "앱 $APP_PATH"
info "DMG $DMG_PATH"

# --- 4. 앱 검증 ---
step "앱 검증"

codesign --verify --deep --strict --verbose=2 "$APP_PATH" 2>&1 | sed 's/^/  /' \
  || die "코드 서명 검증 실패 — 위 메시지 참고"

# pipefail 에서 grep -q 조기 종료에 따른 SIGPIPE 를 피하기 위해 서명 정보를 변수에 담는다.
APP_SIG="$(codesign -dvvv "$APP_PATH" 2>&1)"

grep -q 'flags=.*runtime' <<<"$APP_SIG" || die \
  "하드닝 런타임이 안 켜졌다 (tauri.conf.json 의 bundle.macOS.hardenedRuntime 확인)"
info "하드닝 런타임 켜짐"

# README·SECURITY.md 에 공개된 팀 ID·번들 ID 와 실제 서명 신원이 일치하는지 검증한다.
EXPECT_TEAM_ID="74ZAMXKVXN"
EXPECT_BUNDLE_ID="com.dinggi5.kura"
APP_TEAM="$(sed -n 's/^TeamIdentifier=//p' <<<"$APP_SIG" | head -1)"
APP_IDENT="$(sed -n 's/^Identifier=//p' <<<"$APP_SIG" | head -1)"
[[ "$APP_TEAM" == "$EXPECT_TEAM_ID" ]] || die \
  "팀 ID 가 다르다: $APP_TEAM (기대 $EXPECT_TEAM_ID). README·SECURITY.md 가 사용자에게 알려주는 값과 어긋난다"
[[ "$APP_IDENT" == "$EXPECT_BUNDLE_ID" ]] || die \
  "번들 ID 가 다르다: $APP_IDENT (기대 $EXPECT_BUNDLE_ID)"

APP_EXEC="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$APP_PATH/Contents/Info.plist" 2>/dev/null || true)"
APP_VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP_PATH/Contents/Info.plist" 2>/dev/null || true)"
[[ "$APP_VERSION" == "$VERSION_CONF" ]] || die \
  "앱 Info.plist 버전이 $APP_VERSION 인데 빌드 버전은 $VERSION_CONF 다"
[[ -n "$APP_EXEC" && -f "$APP_PATH/Contents/MacOS/$APP_EXEC" ]] || die \
  "앱 실행 파일을 못 찾음 (CFBundleExecutable=$APP_EXEC)"

APP_ARCHS="$(lipo -archs "$APP_PATH/Contents/MacOS/$APP_EXEC" 2>/dev/null || true)"
if [[ $UNIVERSAL -eq 1 ]]; then
  [[ "$APP_ARCHS" == *arm64* && "$APP_ARCHS" == *x86_64* ]] || die \
    "유니버설 빌드인데 아키텍처가 '$APP_ARCHS' 다 (arm64 와 x86_64 둘 다 필요)"
else
  [[ "$APP_ARCHS" == "arm64" ]] || die \
    "기본 빌드는 arm64 단일이어야 하는데 '$APP_ARCHS' 다"
fi
info "신원 확인: 팀 $APP_TEAM · $APP_IDENT · $APP_VERSION · $APP_ARCHS"

# --- 4-a. 사이드카 검증 ---
step "사이드카 검증"

for pair in "kura-mcp:MCP 서버" "kura-cli:CLI"; do
  SC_BIN="${pair%%:*}"; SC_LABEL="${pair#*:}"
  SC_PATH="$APP_PATH/Contents/MacOS/$SC_BIN"
  [[ -x "$SC_PATH" ]] || die \
    "앱 안에 $SC_BIN 이 없다 ($SC_LABEL).
  tauri.conf.json 의 bundle.externalBin 과 scripts/build-sidecars.sh 를 확인할 것."

  SC_ARCHS="$(lipo -archs "$SC_PATH" 2>/dev/null || true)"
  if [[ $UNIVERSAL -eq 1 ]]; then
    [[ "$SC_ARCHS" == *arm64* && "$SC_ARCHS" == *x86_64* ]] || die \
      "$SC_BIN 아키텍처가 '$SC_ARCHS' 다 (유니버설이면 둘 다 필요)"
  else
    [[ "$SC_ARCHS" == "arm64" ]] || die "$SC_BIN 아키텍처가 '$SC_ARCHS' 다 (arm64 여야 함)"
  fi

  codesign --verify --strict "$SC_PATH" 2>&1 | sed 's/^/  /' \
    || die "$SC_BIN 서명 검증 실패"
  SC_SIG="$(codesign -dvvv "$SC_PATH" 2>&1)"
  SC_TEAM="$(sed -n 's/^TeamIdentifier=//p' <<<"$SC_SIG" | head -1)"
  [[ "$SC_TEAM" == "$EXPECT_TEAM_ID" ]] || die \
    "$SC_BIN 의 팀 ID 가 $SC_TEAM 다 (기대 $EXPECT_TEAM_ID)"
  grep -q 'flags=.*runtime' <<<"$SC_SIG" || die \
    "$SC_BIN 에 하드닝 런타임이 없다. 이대로는 공증이 거부된다"
  info "$SC_BIN · 팀 $SC_TEAM · $SC_ARCHS"
done

# 동봉된 kura-mcp 의 실제 실행 가능 여부와 버전을 MCP initialize 핸드셰이크로 검증한다.
MCP_INIT='{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"release.sh","version":"1"}}}'
SC_INFO="$(printf '%s\n' "$MCP_INIT" | "$APP_PATH/Contents/MacOS/kura-mcp" 2>/dev/null \
  | python3 -c 'import json,sys
d=json.loads(sys.stdin.readline())
i=d["result"]["serverInfo"]
print(i["name"], i["version"])' 2>/dev/null || true)"
[[ -n "$SC_INFO" ]] || die \
  "앱 안의 kura-mcp 가 MCP 핸드셰이크에 응답하지 않는다. 서명은 됐지만 서버로는 못 쓴다"
read -r SC_NAME SC_VERSION <<<"$SC_INFO"
[[ "$SC_NAME" == "kura" ]] || die "MCP 서버 이름이 '$SC_NAME' 다 (기대 kura)"
[[ "$SC_VERSION" == "$VERSION_CONF" ]] || die \
  "앱 안의 MCP 서버가 $SC_VERSION 을 찍는다 (빌드 버전 $VERSION_CONF). 사이드카가 옛 빌드다"
info "MCP 핸드셰이크 응답: $SC_NAME $SC_VERSION"

APP_MCPB="$APP_PATH/Contents/Resources/kura.mcpb"
[[ -f "$APP_MCPB" ]] || die \
  "앱 Resources 에 kura.mcpb 가 없다. tauri.conf.json 의 bundle.resources 를 확인할 것"
cmp -s "$APP_MCPB" "src-tauri/resources/kura.mcpb" || die \
  "앱에 동봉된 kura.mcpb 가 빌드 전 만든 원본과 다르다"
info "동봉 확장 확인: Contents/Resources/kura.mcpb"

SC_CLI_VERSION="$("$APP_PATH/Contents/MacOS/kura-cli" --version 2>/dev/null | awk '{print $2}' || true)"
[[ "$SC_CLI_VERSION" == "$VERSION_CONF" ]] || die \
  "앱 안의 kura-cli 가 '$SC_CLI_VERSION' 을 찍는다 (기대 $VERSION_CONF)"
info "CLI 버전: $SC_CLI_VERSION"

# 확장 런처가 pin 하는 팀 ID·번들 ID 가 앱 신원과 일치하는지 확인한다.
grep -q "TEAM_ID=\"$EXPECT_TEAM_ID\"" mcpb/server/kura-mcp || die \
  "mcpb/server/kura-mcp 의 TEAM_ID 가 $EXPECT_TEAM_ID 가 아니다"
grep -q "BUNDLE_ID=\"$EXPECT_BUNDLE_ID\"" mcpb/server/kura-mcp || die \
  "mcpb/server/kura-mcp 의 BUNDLE_ID 가 $EXPECT_BUNDLE_ID 가 아니다"
info "확장 런처가 pin 한 신원 = 이 앱"

if [[ $NOTARIZE -eq 1 ]]; then
  grep -q '^Timestamp=' <<<"$APP_SIG" \
    || die "앱 서명에 보안 타임스탬프가 없다 (Signed Time 만 있음)"
  info "보안 타임스탬프 확인됨"

  xcrun stapler validate "$APP_PATH" >/dev/null 2>&1 \
    || die "앱에 공증 티켓이 안 붙었다. 위 빌드 로그에서 notarytool 출력 확인"
  info "앱 공증 티켓 확인"
  spctl -a -t exec -vvv "$APP_PATH" 2>&1 | sed 's/^/  /' \
    || die "Gatekeeper 가 앱을 거부했다 — 위 사유 참고"
fi

# --- 4-b. 업데이트 산출물 검증 ---
step "업데이트 산출물 검증"

UPDATER_TAR="$BUNDLE_DIR/macos/Kura.app.tar.gz"
UPDATER_SIG="$UPDATER_TAR.sig"
[[ -f "$UPDATER_TAR" ]] || die \
  "업데이트 산출물이 안 나왔다: $UPDATER_TAR
   tauri.conf.json 의 bundle.createUpdaterArtifacts 가 true 인지 확인할 것."
[[ -f "$UPDATER_SIG" ]] || die \
  "업데이트 서명이 안 나왔다: $UPDATER_SIG (서명 키가 빌드에 제대로 넘어갔는지 확인)"

# 업데이트 서명의 키 ID 가 앱에 내장된 공개키와 일치하는지 확인한다.
SIG_KEYID="$(minisign_keyid < "$UPDATER_SIG")"
[[ ${#SIG_KEYID} -eq 16 ]] || die "업데이트 서명에서 키 ID 를 못 읽었다: $UPDATER_SIG"
[[ "$SIG_KEYID" == "$UPDATER_KEYID" ]] || die \
  "업데이트 서명 키가 앱에 박힌 공개키와 다르다 (서명 $SIG_KEYID ≠ 공개키 $UPDATER_KEYID).
   이대로 내면 이 버전을 쓰는 사람 전원이 다음 업데이트에서 서명 오류로 실패한다."
info "업데이트 서명 키 ID 일치 ($SIG_KEYID)"

# 업데이트 tar 내부 앱의 서명·신원·버전·공증 티켓을 직접 풀어 검증한다.
UPDATER_DIR="$(mktemp -d)"
tar -xzf "$UPDATER_TAR" -C "$UPDATER_DIR" || die "업데이트 tar 를 풀지 못했다: $UPDATER_TAR"
UPDATER_APP="$UPDATER_DIR/Kura.app"
[[ -d "$UPDATER_APP" ]] || die \
  "업데이트 tar 안에 Kura.app 이 없다. 들어 있는 것: $(ls -A "$UPDATER_DIR" | tr '\n' ' ')"

codesign --verify --deep --strict "$UPDATER_APP" 2>&1 | sed 's/^/  /' \
  || die "업데이트 tar 안의 앱이 코드 서명 검증에 실패했다"

UPD_SIG_INFO="$(codesign -dvvv "$UPDATER_APP" 2>&1)"
UPD_TEAM="$(sed -n 's/^TeamIdentifier=//p' <<<"$UPD_SIG_INFO" | head -1)"
UPD_IDENT="$(sed -n 's/^Identifier=//p' <<<"$UPD_SIG_INFO" | head -1)"
[[ "$UPD_TEAM" == "$EXPECT_TEAM_ID" ]] || die \
  "업데이트 tar 안의 앱 팀 ID 가 '$UPD_TEAM' 다 (기대 $EXPECT_TEAM_ID)"
[[ "$UPD_IDENT" == "$EXPECT_BUNDLE_ID" ]] || die \
  "업데이트 tar 안의 앱 번들 ID 가 '$UPD_IDENT' 다 (기대 $EXPECT_BUNDLE_ID)"

UPD_VERSION="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$UPDATER_APP/Contents/Info.plist" 2>/dev/null || true)"
[[ "$UPD_VERSION" == "$VERSION_CONF" ]] || die \
  "업데이트 tar 안의 앱 버전이 '$UPD_VERSION' 다 (기대 $VERSION_CONF).
   latest.json 이 광고하는 버전과 실제로 설치되는 버전이 어긋나면, 업데이트를 깔아도
   앱은 계속 옛 버전이라고 보고하고 다음 실행마다 같은 업데이트를 다시 권한다."

if [[ $NOTARIZE -eq 1 ]]; then
  xcrun stapler validate "$UPDATER_APP" >/dev/null 2>&1 || die \
    "업데이트 tar 안의 앱에 공증 티켓이 없다. DMG 는 통과해도 **업데이트로 설치된 앱만**
     오프라인에서 Gatekeeper 에 막힌다."
  spctl -a -t exec -vvv "$UPDATER_APP" 2>&1 | sed 's/^/  /' \
    || die "Gatekeeper 가 업데이트 tar 안의 앱을 거부했다 — 위 사유 참고"
fi
info "신원 확인: 팀 $UPD_TEAM · $UPD_IDENT · $UPD_VERSION"
rm -rf "$UPDATER_DIR"; UPDATER_DIR=""

# --- 5. DMG 공증 ---
# Tauri 는 앱까지만 공증하므로 DMG 는 별도로 제출하고 스테이플한다.
if [[ $NOTARIZE -eq 1 ]]; then
  step "DMG 공증 (애플 서버 응답까지 몇 분 걸린다)"

  NOTARY_ERR="$(mktemp)"
  if ! SUBMIT_JSON="$(xcrun notarytool submit "$DMG_PATH" "${NOTARY_AUTH[@]}" --wait --output-format json 2>"$NOTARY_ERR")"; then
    warn "notarytool 제출이 실패했다. 도구가 남긴 말:"
    sed 's/^/  /' "$NOTARY_ERR"
    rm -f "$NOTARY_ERR"
    die "공증 제출 실패 — 네트워크와 자격증명을 확인할 것"
  fi
  rm -f "$NOTARY_ERR"

  STATUS="$(python3 -c 'import json,sys;print(json.load(sys.stdin).get("status",""))' <<<"$SUBMIT_JSON" 2>/dev/null || true)"
  SUBMIT_ID="$(python3 -c 'import json,sys;print(json.load(sys.stdin).get("id",""))' <<<"$SUBMIT_JSON" 2>/dev/null || true)"
  if [[ -z "$STATUS" ]]; then
    warn "notarytool 응답을 해석하지 못했다. 받은 그대로:"
    printf '%s\n' "$SUBMIT_JSON" | sed 's/^/  /'
    die "공증 결과 확인 실패"
  fi
  info "제출 $SUBMIT_ID → $STATUS"

  if [[ "$STATUS" != "Accepted" ]]; then
    warn "공증 거부됨. 애플이 보낸 사유:"
    xcrun notarytool log "$SUBMIT_ID" "${NOTARY_AUTH[@]}" 2>&1 | sed 's/^/  /' || true
    die "공증 실패 ($STATUS)"
  fi

  xcrun stapler staple "$DMG_PATH" 2>&1 | sed 's/^/  /' || die "DMG 에 티켓을 못 박았다"
  xcrun stapler validate "$DMG_PATH" >/dev/null || die "DMG 스테이플 검증 실패"
  info "DMG 티켓 확인"

  # 브라우저 다운로드 환경을 재현하기 위해 사본에만 com.apple.quarantine 을 붙여 Gatekeeper 를 검증한다.
  QDMG="$(mktemp -d)/$(basename "$DMG_PATH")"
  cp "$DMG_PATH" "$QDMG" || die "Gatekeeper 재현용 사본을 못 만들었다"
  xattr -w com.apple.quarantine "0083;00000000;Safari;$(uuidgen)" "$QDMG" \
    || die "quarantine 딱지를 못 붙였다"
  GK_OUT="$(spctl -a -t open --context context:primary-signature -vv "$QDMG" 2>&1)" || {
    printf '%s\n' "$GK_OUT" | sed 's/^/  /'
    rm -rf "$(dirname "$QDMG")"
    die "Gatekeeper 가 DMG 를 거부했다 — 받는 사람 맥에서 경고 없이 안 열린다"
  }
  rm -rf "$(dirname "$QDMG")"
  # 공증 통과 근거(Notarized Developer ID)까지 확인한다.
  grep -q "source=Notarized Developer ID" <<<"$GK_OUT" || {
    printf '%s\n' "$GK_OUT" | sed 's/^/  /'
    die "Gatekeeper 는 통과시켰는데 근거가 공증이 아니다 — 위 source 를 볼 것"
  }
  info "Gatekeeper 재현 통과 (quarantine 붙인 사본 · source=Notarized Developer ID)"
fi

# --- 6. latest.json ---
step "latest.json"

LATEST_JSON="$BUNDLE_DIR/macos/latest.json"
TAR_URL_BASE="https://github.com/$GH_REPO_SLUG/releases/download/$VERSION_TAG"

NOTES_FILE="docs/release-notes/$VERSION_TAG.md"
if [[ -f "$NOTES_FILE" ]]; then
  info "릴리스 노트: $NOTES_FILE"
else
  warn "$NOTES_FILE 이 없다. 업데이트 화면에 상세 내용 대신 릴리스 페이지 안내만 뜬다"
  warn "  지갑에 새 코드를 넣는 승인 화면이라, 무엇이 바뀌는지는 적어 주는 편이 맞다"
fi

UPDATER_TARGETS=(darwin-aarch64)
[[ $UNIVERSAL -eq 0 ]] || UPDATER_TARGETS+=(darwin-x86_64)

LATEST_JSON="$LATEST_JSON" \
LJ_VERSION="$VERSION_CONF" \
LJ_URL="$TAR_URL_BASE/Kura.app.tar.gz" \
LJ_SIG_FILE="$UPDATER_SIG" \
LJ_NOTES_FILE="$NOTES_FILE" \
LJ_TARGETS="${UPDATER_TARGETS[*]}" \
python3 - <<'PY' || die "latest.json 을 만들지 못했다"
import json, os, pathlib, datetime

sig = pathlib.Path(os.environ["LJ_SIG_FILE"]).read_text().strip()
notes_path = pathlib.Path(os.environ["LJ_NOTES_FILE"])
notes = notes_path.read_text().strip() if notes_path.is_file() else \
    "자세한 변경 내용은 릴리스 페이지를 확인하세요: https://github.com/dinggi5/kura/releases"

entry = {"signature": sig, "url": os.environ["LJ_URL"]}
doc = {
    "version": os.environ["LJ_VERSION"],
    "notes": notes,
    "pub_date": datetime.datetime.now(datetime.timezone.utc)
                    .replace(microsecond=0).isoformat().replace("+00:00", "Z"),
    "platforms": {t: entry for t in os.environ["LJ_TARGETS"].split()},
}
pathlib.Path(os.environ["LATEST_JSON"]).write_text(
    json.dumps(doc, ensure_ascii=False, indent=2) + "\n")
PY
info "$LATEST_JSON ($(IFS=,; echo "${UPDATER_TARGETS[*]}"))"

# --- 6-b. Claude 데스크톱 확장 .mcpb ---
# 릴리스 자산과 앱 동봉본이 바이트 단위로 동일한지 대조한다.
step "Claude 데스크톱 확장"
MCPB_PATH="src-tauri/target/mcpb/kura-$VERSION_CONF.mcpb"
[[ -f "$MCPB_PATH" ]] || die "확장이 없다: $MCPB_PATH (빌드 전 단계가 만들었어야 한다)"
cmp -s "$MCPB_PATH" "src-tauri/resources/kura.mcpb" || die \
  "릴리스 자산과 앱 동봉본(.mcpb)이 다르다 — 빌드 중에 확장이 다시 만들어졌다는 뜻이다"

# --- 7. 결과 ---
step "완료"
SHA256="$(shasum -a 256 "$DMG_PATH" | awk '{print $1}')"
SIZE="$(du -h "$DMG_PATH" | awk '{print $1}')"
TAR_SIZE="$(du -h "$UPDATER_TAR" | awk '{print $1}')"
cat <<EOF
  파일    $DMG_PATH
  크기    $SIZE
  버전    $VERSION_CONF ($GIT_SHA)
  sha256  $SHA256

  업데이트 $UPDATER_TAR ($TAR_SIZE)
           $UPDATER_SIG
           $LATEST_JSON

  Homebrew Cask 나 릴리스 노트에 넣을 체크섬이 위 sha256 이다.
  🔴 업데이트 3종(tar·sig·latest.json)을 릴리스에 **같이** 올려야 한다. latest.json 이
     빠지면 기존 사용자는 새 버전이 나온 걸 영영 모르고, tar 가 빠지면 설치가 404 로 죽는다.
EOF
[[ $NOTARIZE -eq 1 ]] || warn "공증을 건너뛴 결과물이다. 배포하지 말 것"

# GitHub 릴리스 본문 생성(릴리스 노트 + DMG/.mcpb sha256).
RELEASE_BODY="$BUNDLE_DIR/macos/release-body.md"
MCPB_SHA256="$(shasum -a 256 "$MCPB_PATH" | awk '{print $1}')"
{
  if [[ -f "$NOTES_FILE" ]]; then cat "$NOTES_FILE"; echo; fi
  echo "sha256($(basename "$DMG_PATH")): $SHA256"
  echo "sha256($(basename "$MCPB_PATH")): $MCPB_SHA256"
} > "$RELEASE_BODY"

# 공개 리포에 의도치 않은 로컬 태그가 올라가지 않도록 항상 단일 버전 태그만 지정해 푸시한다.
if [[ $IS_DIRTY -eq 1 ]]; then
  warn "커밋 안 된 변경이 섞인 결과물이다. 태그도 릴리스도 하지 말 것"
elif [[ $NOTARIZE -eq 0 ]]; then
  warn "--no-notarize 결과물이라 릴리스 명령을 출력하지 않는다"
else
  if ! git fetch -q origin main 2>/dev/null; then
    warn "origin/main 을 새로 못 받아왔다(네트워크·권한?). 아래 판단은 마지막으로 받아온 정보 기준이다"
  fi
  ORIGIN_MAIN="$(git rev-parse -q --verify origin/main || true)"
  HEAD_FULL="$(git rev-parse HEAD)"
  # HEAD 가 origin/main 의 조상인지 확인한다(옛 태그 재빌드 오탐 방지).
  if [[ -n "$ORIGIN_MAIN" ]] && ! git merge-base --is-ancestor "$HEAD_FULL" "$ORIGIN_MAIN"; then
    warn "빌드한 커밋($GIT_SHA)이 아직 origin/main 에 없다. 태그만 밀면 릴리스는 생기지만"
    warn "그 커밋이 브랜치 어디에도 없다 — 먼저 main 에 올리고 나서 태그를 밀 것."
    CUR_BRANCH="$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo HEAD)"
    if [[ "$CUR_BRANCH" == "main" ]]; then
      warn "  git push origin main"
    else
      warn "  지금 브랜치는 '$CUR_BRANCH' 다. main 에 머지한 뒤 밀 것:"
      warn "    git -C \"\$(git rev-parse --show-toplevel)\" checkout main && git merge --ff-only $GIT_SHA && git push origin main"
      warn "  (그냥 'git push origin main' 은 이 커밋이 없는 로컬 main 을 민다)"
    fi
  fi
  if ! git rev-parse -q --verify "refs/tags/$VERSION_TAG" >/dev/null; then
    cat <<EOF

  이 배포본을 릴리스하려면, 방금 빌드한 바로 그 커밋에 태그를 찍는다:

    git tag $VERSION_TAG $GIT_SHA
    git push origin $VERSION_TAG
    gh release create $VERSION_TAG "$DMG_PATH" "$UPDATER_TAR" "$UPDATER_SIG" "$LATEST_JSON" "$MCPB_PATH" --title "Kura $VERSION_TAG" --notes-file "$RELEASE_BODY"

  (여기부터 캐스크 갱신까지 한 번에 하려면 다음부터는 ./scripts/release.sh --publish)
EOF
  else
    cat <<EOF

  태그 $VERSION_TAG 는 이미 이 커밋($GIT_SHA)에 있다. 남은 단계:

    git push origin $VERSION_TAG
    gh release create $VERSION_TAG "$DMG_PATH" "$UPDATER_TAR" "$UPDATER_SIG" "$LATEST_JSON" "$MCPB_PATH" --title "Kura $VERSION_TAG" --notes-file "$RELEASE_BODY"

  (여기부터 캐스크 갱신까지 한 번에 하려면 다음부터는 ./scripts/release.sh --publish)
EOF
  fi
fi

# --resume-publish 용 산출물 매니페스트 저장(공증 완료된 깨끗한 arm64 빌드만).
if [[ $IS_DIRTY -eq 0 && $NOTARIZE -eq 1 && $UNIVERSAL -eq 0 ]]; then
  {
    printf 'M_GIT=%q\n' "$(git rev-parse HEAD)"
    printf 'M_VERSION=%q\n' "$VERSION_CONF"
    for pair in "DMG:$DMG_PATH" "TAR:$UPDATER_TAR" "SIG:$UPDATER_SIG" "LATEST:$LATEST_JSON" "MCPB:$MCPB_PATH" "BODY:$RELEASE_BODY"; do
      k="${pair%%:*}"; f="${pair#*:}"
      printf 'M_%s=%q\n' "$k" "$f"
      printf 'M_%s_SHA=%q\n' "$k" "$(shasum -a 256 "$f" | awk '{print $1}')"
    done
  } > "$MANIFEST_REL"
fi

fi

RELEASE_OK=1

# --- 8. 배포 (--publish) ---
# 서명·업데이터 키를 CI 시크릿에 올리지 않기 위해 로컬에서 수동 확인 후 멱등하게 실행한다.
if [[ $PUBLISH -eq 1 ]]; then
  step "배포"

  HEAD_FULL="$(git rev-parse HEAD)"
  git fetch -q origin main 2>/dev/null || warn "origin/main 을 새로 못 받아왔다 — 아래 판단은 마지막 정보 기준이다"
  ORIGIN_MAIN="$(git rev-parse -q --verify origin/main || true)"
  if [[ -z "$ORIGIN_MAIN" ]]; then
    die "origin/main 을 확인할 수 없어 배포를 멈춘다"
  elif ! git merge-base --is-ancestor "$HEAD_FULL" "$ORIGIN_MAIN"; then
    CUR_BRANCH="$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo HEAD)"
    die "빌드한 커밋($GIT_SHA)이 아직 origin/main 에 없다. 먼저 올릴 것:
     git -C \"\$(git rev-parse --show-toplevel)\" checkout main && git merge --ff-only $GIT_SHA && git push origin main
   (지금 브랜치: $CUR_BRANCH)"
  fi
  info "커밋 $GIT_SHA 는 origin/main 에 있다"

  CASK_VERSION_NOW="$(sed -n 's/^ *version "\(.*\)"$/\1/p' "$CASK_FILE" | head -1)"

  cat <<EOF

  이제부터 되돌리기 어려운 단계다:

    태그      $VERSION_TAG → $GIT_SHA (원격에도 푸시)
    릴리스    gh release create $VERSION_TAG  (DMG · tar · sig · latest.json · .mcpb)
    캐스크    $CASK_FILE
              version $CASK_VERSION_NOW → $VERSION_CONF, sha256 → $SHA256
              tap 리포에 커밋·푸시

EOF
  if [[ $ASSUME_YES -eq 0 ]]; then
    printf '  계속하려면 yes 를 입력: '
    read -r REPLY_PUBLISH </dev/tty || die "확인 입력을 받지 못했다 (자동 실행이면 --yes)"
    [[ "$REPLY_PUBLISH" == "yes" ]] || die "배포를 취소했다. 산출물은 그대로 남아 있다"
  else
    warn "--yes: 확인 없이 진행한다"
  fi

  # 8-1. 태그
  if git rev-parse -q --verify "refs/tags/$VERSION_TAG" >/dev/null; then
    info "로컬 태그 $VERSION_TAG 이미 있음"
  else
    git tag "$VERSION_TAG" "$GIT_SHA" || die "태그를 못 만들었다"
    info "태그 $VERSION_TAG → $GIT_SHA"
  fi
  # 원격 태그가 다른 커밋을 가리키면 덮어쓰지 않고 중단한다(애노테이트 태그는 ^{} 커밋 SHA 기준).
  REMOTE_TAG_LINE="$(git ls-remote --tags origin "refs/tags/$VERSION_TAG" "refs/tags/$VERSION_TAG^{}" || die "원격 태그를 확인하지 못했다")"
  REMOTE_TAG_SHA="$(grep '\^{}$' <<<"$REMOTE_TAG_LINE" | awk 'NR==1{print $1}' || true)"
  [[ -n "$REMOTE_TAG_SHA" ]] || REMOTE_TAG_SHA="$(awk 'NR==1{print $1}' <<<"$REMOTE_TAG_LINE")"
  if [[ -n "$REMOTE_TAG_SHA" ]]; then
    [[ "$REMOTE_TAG_SHA" == "$HEAD_FULL" ]] || die \
      "원격 태그 $VERSION_TAG 가 다른 커밋($REMOTE_TAG_SHA)을 가리킨다. 덮어쓰지 않는다 — 버전을 올려서 새로 낼 것"
    info "원격 태그 $VERSION_TAG 이미 있음 (같은 커밋)"
  else
    git push origin "$VERSION_TAG" || die "태그 푸시 실패"
    info "태그 푸시됨"
  fi

  # 8-2. 릴리스
  RELEASE_ASSETS=("$DMG_PATH" "$UPDATER_TAR" "$UPDATER_SIG" "$LATEST_JSON" "$MCPB_PATH")
  if gh release view "$VERSION_TAG" --repo "$GH_REPO_SLUG" >/dev/null 2>&1; then
    warn "릴리스 $VERSION_TAG 가 이미 있다 — 빠진 자산만 올린다"
    # 초안·프리릴리스는 releases/latest 에서 제외되므로 캐스크 갱신 전에 차단한다.
    REL_STATE="$(gh release view "$VERSION_TAG" --repo "$GH_REPO_SLUG" --json isDraft,isPrerelease \
      --jq '[.isDraft, .isPrerelease] | @tsv' 2>/dev/null || true)"
    [[ -n "$REL_STATE" ]] || die "릴리스 $VERSION_TAG 의 상태(초안·프리릴리스)를 확인하지 못했다"
    [[ "$REL_STATE" != *true* ]] || die \
      "릴리스 $VERSION_TAG 가 초안이거나 프리릴리스다 (isDraft/isPrerelease = $REL_STATE).
     이대로 캐스크를 밀면 받는 사람에게 url 이 404 고, 기존 사용자는 업데이트를 못 받는다.
     GitHub 에서 정식 공개로 바꾸고 다시 돌릴 것:  gh release edit $VERSION_TAG --repo $GH_REPO_SLUG --draft=false --prerelease=false"
    if [[ $REPLACE_ASSETS -eq 1 ]]; then
      # --clobber 는 기존 자산을 삭제한 뒤 업로드하므로 파일별로 순차 처리·1회 재시도해 공백 구간을 줄인다.
      for a in "${RELEASE_ASSETS[@]}"; do
        n="$(basename "$a")"
        if ! gh release upload "$VERSION_TAG" "$a" --repo "$GH_REPO_SLUG" --clobber 2>/dev/null; then
          warn "$n 덮어쓰기 실패 — 한 번 더 시도한다"
          gh release upload "$VERSION_TAG" "$a" --repo "$GH_REPO_SLUG" --clobber || die \
            "$n 을 덮어쓰지 못했다. --clobber 는 지운 뒤 올리므로 **릴리스에 이 파일이 없을 수
     있다** — 지금 릴리스 페이지를 열어 확인하고, 없으면 이 명령으로 곧장 올릴 것:
       gh release upload $VERSION_TAG \"$a\" --repo $GH_REPO_SLUG --clobber"
        fi
        info "덮어씀: $n"
      done
      gh release edit "$VERSION_TAG" --repo "$GH_REPO_SLUG" --notes-file "$RELEASE_BODY" || die \
        "릴리스 본문 갱신 실패 — 페이지의 sha256 이 옛 빌드 값으로 남아 있다. 손으로 고칠 것:
       gh release edit $VERSION_TAG --repo $GH_REPO_SLUG --notes-file \"$RELEASE_BODY\""
      info "릴리스 본문 sha256 갱신됨"
    else
      HAVE_ASSETS="$(gh release view "$VERSION_TAG" --repo "$GH_REPO_SLUG" --json assets --jq '.assets[].name' 2>/dev/null || true)"
      for a in "${RELEASE_ASSETS[@]}"; do
        if grep -Fxq "$(basename "$a")" <<<"$HAVE_ASSETS"; then
          info "이미 있음: $(basename "$a")"
        else
          gh release upload "$VERSION_TAG" "$a" --repo "$GH_REPO_SLUG" || die "자산 업로드 실패: $a"
          info "업로드: $(basename "$a")"
        fi
      done
    fi
  else
    # --verify-tag 로 리포에 태그가 없을 때 기본 브랜치 HEAD 에 새 태그가 생성되는 것을 막는다.
    gh release create "$VERSION_TAG" "${RELEASE_ASSETS[@]}" --repo "$GH_REPO_SLUG" --verify-tag \
      --title "Kura $VERSION_TAG" --notes-file "$RELEASE_BODY" \
      || die "릴리스 생성 실패"
    info "릴리스 $VERSION_TAG 생성됨"
  fi

  # 8-3. 업로드본 재검증
  # 업로드된 자산 5종을 다시 내려받아 로컬 산출물과 바이트 단위로 대조한다.
  step "업로드본 재검증"
  DL_DIR="$(mktemp -d)"
  DMG_NAME="$(basename "$DMG_PATH")"
  MISMATCH=""
  for a in "${RELEASE_ASSETS[@]}"; do
    n="$(basename "$a")"
    gh release download "$VERSION_TAG" --repo "$GH_REPO_SLUG" -p "$n" -D "$DL_DIR" --clobber \
      || { rm -rf "$DL_DIR"; die "릴리스에서 $n 을 다시 받지 못했다"; }
    cmp -s "$DL_DIR/$n" "$a" || MISMATCH="$MISMATCH $n"
  done
  DL_SHA="$(shasum -a 256 "$DL_DIR/$DMG_NAME" | awk '{print $1}')"
  rm -rf "$DL_DIR"
  if [[ -n "$MISMATCH" ]]; then
    die "릴리스에 올라간 자산이 방금 만든 것과 다르다:$MISMATCH
     (DMG 업로드 $DL_SHA ≠ 빌드 $SHA256)
     캐스크는 건드리지 않았다. 둘 중 하나를 고를 것:
     ① 방금 빌드한 것으로 통일 — 아래로 다시 돌리면 자산을 덮어쓰고 그대로 진행한다:
        ./scripts/release.sh --publish --replace-assets
        (그냥 --publish 로 다시 돌리면 또 새로 빌드해서 또 여기서 막힌다 — 바이트가 매번 다르다)
     ② 이미 올라간 것을 그대로 둔다 — 이 스크립트로 캐스크를 갱신하지 말고,
        릴리스에서 받은 DMG 의 해시로 손수 갱신할 것"
  fi
  info "업로드된 자산 5종이 로컬 산출물과 바이트 단위로 일치"

  # releases/latest/download/latest.json 의 버전 반영을 확인한다.
  # 한 번이라도 불일치 응답을 받으면 이후 네트워크 오류로 덮어쓰지 않고 mismatch 상태를 유지한다.
  LATEST_URL="https://github.com/$GH_REPO_SLUG/releases/latest/download/latest.json"
  ENDPOINT_STATE="unknown"
  LATEST_VER=""
  for attempt in 1 2 3 4 5; do
    LATEST_REMOTE="$(curl -fsSL "$LATEST_URL" || true)"
    if [[ -n "$LATEST_REMOTE" ]]; then
      LATEST_VER="$(python3 -c 'import json,sys;print(json.load(sys.stdin).get("version",""))' <<<"$LATEST_REMOTE" 2>/dev/null || true)"
      if [[ "$LATEST_VER" == "$VERSION_CONF" ]]; then ENDPOINT_STATE="ok"; break; fi
      ENDPOINT_STATE="mismatch"
    fi
    [[ $attempt -lt 5 ]] || break
    info "엔드포인트 반영 대기 중… ($attempt/5)"
    sleep 6
  done
  if [[ "$ENDPOINT_STATE" == "unknown" ]]; then
    warn "$LATEST_URL 을 못 읽었다 (네트워크?). 캐스크는 갱신하되 반드시 직접 확인할 것"
  elif [[ "$ENDPOINT_STATE" == "mismatch" ]]; then
    die "업데이트 엔드포인트가 '$LATEST_VER' 를 광고한다 (기대 $VERSION_CONF).
     이 주소는 최신 **정식** 릴리스만 가리킨다 — 이 릴리스가 초안·프리릴리스이거나, 더 높은
     버전의 릴리스가 이미 있다는 뜻이다. 캐스크는 건드리지 않았다."
  else
    info "업데이트 엔드포인트 확인: version $LATEST_VER"
  fi

  # 8-4. Homebrew 캐스크
  step "Homebrew 캐스크"
  TAP_PUSHED=0
  git -C "$TAP_DIR" pull --ff-only -q origin main || die "tap 을 최신으로 못 받았다: $TAP_DIR"
  [[ -z "$(git -C "$TAP_DIR" status --porcelain)" ]] || die "tap 에 변경이 생겼다: $TAP_DIR"

  # 캐스크 버전 역행을 방지한다.
  CASK_VERSION_NOW="$(sed -n 's/^ *version "\(.*\)"$/\1/p' "$CASK_FILE" | head -1)"
  if [[ -n "$CASK_VERSION_NOW" && "$CASK_VERSION_NOW" != "$VERSION_CONF" ]]; then
    LOWER="$(printf '%s\n%s\n' "$CASK_VERSION_NOW" "$VERSION_CONF" | sort -V | head -1)"
    [[ "$LOWER" == "$CASK_VERSION_NOW" ]] || die \
      "캐스크가 $CASK_VERSION_NOW 인데 이번 배포는 $VERSION_CONF 다 — 버전을 되돌리게 된다.
     의도한 롤백이면 캐스크를 손으로 고칠 것 ($CASK_FILE)"
  fi

  CASK_FILE="$CASK_FILE" CK_VERSION="$VERSION_CONF" CK_SHA="$SHA256" python3 - <<'PY' || die "캐스크를 고치지 못했다"
import os, pathlib, re, sys

path = pathlib.Path(os.environ["CASK_FILE"])
src = text = path.read_text()
version, sha = os.environ["CK_VERSION"], os.environ["CK_SHA"]

def one(pattern, repl, what):
    global text
    text, n = re.subn(pattern, repl, text, count=1, flags=re.M)
    if n != 1:
        sys.exit(f"캐스크에서 {what} 줄을 찾지 못했다: {path}")

one(r'^(\s*version\s+")[^"]*(")$', lambda m: m.group(1) + version + m.group(2), "version")
one(r'^(\s*sha256\s+")[^"]*(")$', lambda m: m.group(1) + sha + m.group(2), "sha256")

# 인앱 업데이터는 0.1.1에 도입되었고, Homebrew 캐스크의 auto_updates true 는 0.1.2부터 적용한다.
def parse(v):
    return tuple(int(x) for x in re.findall(r"\d+", v)[:3])

has_auto = re.search(r'^\s*auto_updates\s+true\s*$', text, re.M) is not None
if parse(version) <= (0, 1, 1):
    if has_auto:
        sys.exit("이 버전 캐스크에는 auto_updates 가 있으면 안 된다 (0.1.2 부터)")
elif not has_auto:
    anchor = re.search(r'^(\s*)depends_on macos:.*$', text, re.M)
    if not anchor:
        sys.exit("auto_updates 를 넣을 자리(depends_on macos:)를 못 찾았다")
    indent = anchor.group(1)
    block = (
        f"\n\n{indent}# 앱이 스스로 업데이트한다(0.1.2~). 이게 있어야 brew 가 Kura 를 건드리지 않고,\n"
        f"{indent}# 그래야 위 uninstall launchctl: 이 안 돌아서 자동 시작 설정이 안 지워진다.\n"
        f"{indent}# 새로 설치하는 사람은 캐스크로 받으므로 version·sha256 은 계속 갱신한다.\n"
        f"{indent}auto_updates true"
    )
    text = text[:anchor.end()] + block + text[anchor.end():]
    print("  auto_updates true 추가됨")

if text == src:
    print("  캐스크에 바뀐 게 없다 (이미 이 버전)")
else:
    path.write_text(text)
PY

  if [[ -n "$(git -C "$TAP_DIR" status --porcelain)" ]]; then
    git -C "$TAP_DIR" diff -- Casks/kura.rb | sed 's/^/  /'
    # 경로 대신 토큰 이름으로 호출해 tap 의 수정된 캐스크 파일을 감사한다.
    brew audit --cask dinggi5/tap/kura 2>&1 | sed 's/^/  /' || die \
      "brew audit 가 캐스크를 거부했다. tap 은 아직 안 밀었다:  git -C \"$TAP_DIR\" checkout Casks/kura.rb"
    git -C "$TAP_DIR" add Casks/kura.rb || die "tap add 실패"
    git -C "$TAP_DIR" commit -q -m "kura $VERSION_CONF" || die "tap 커밋 실패"
    git -C "$TAP_DIR" push -q origin main || die "tap 푸시 실패 (커밋은 로컬에 남아 있다: $TAP_DIR)"
    TAP_PUSHED=1
    info "캐스크 $VERSION_CONF 푸시됨 ($TAP_DIR)"
  else
    info "캐스크는 이미 $VERSION_CONF 다 — 커밋할 것 없음"
  fi

  # 이전 실행에서 커밋만 되고 푸시되지 못한 tap 커밋이 있으면 마저 푸시한다.
  git -C "$TAP_DIR" fetch -q origin main 2>/dev/null || warn "tap 원격을 새로 못 받아왔다"
  TAP_AHEAD_END="$(git -C "$TAP_DIR" rev-list --count origin/main..main 2>/dev/null || echo "?")"
  if [[ "$TAP_AHEAD_END" != "0" ]]; then
    git -C "$TAP_DIR" push -q origin main || die \
      "tap 에 안 밀린 커밋이 $TAP_AHEAD_END 개 남았는데 푸시하지 못했다: $TAP_DIR"
    TAP_PUSHED=1
    info "tap 의 안 밀린 커밋 $TAP_AHEAD_END 개를 밀었다"
  fi

  # 8-5. tap CI
  # 배포 자체는 이미 완료되었으므로 CI 실패나 조회 오류로 종료 코드를 0이 아닌 값으로 바꾸지 않는다.
  TAP_CI="안 봄 (캐스크에 밀 게 없었다)"
  if [[ $TAP_PUSHED -eq 1 ]]; then
    step "tap CI"
    TAP_HEAD="$(git -C "$TAP_DIR" rev-parse HEAD 2>/dev/null || true)"
    if [[ -z "$TAP_HEAD" ]]; then
      TAP_CI="확인 못 함 (tap HEAD 를 못 읽었다)"
      warn "$TAP_CI"
    else
      TAP_RUN=""
      for _ in $(seq 1 18); do
        TAP_RUN="$(gh run list --repo "$TAP_REPO_SLUG" --commit "$TAP_HEAD" --limit 1 \
          --json databaseId --jq '.[0].databaseId // empty' 2>/dev/null || true)"
        [[ -n "$TAP_RUN" ]] && break
        sleep 5
      done
      if [[ -z "$TAP_RUN" ]]; then
        TAP_CI="런을 못 찾음 — 손으로 볼 것: https://github.com/$TAP_REPO_SLUG/actions"
        warn "$TAP_CI"
      else
        info "런 $TAP_RUN 을 붙어서 본다 (Ctrl-C 로 빠져나와도 배포는 이미 끝났다)"
        if gh run watch "$TAP_RUN" --repo "$TAP_REPO_SLUG" --exit-status; then
          TAP_CI="초록"
          info "tap CI 통과"
        else
          # watch 실패가 네트워크·권한 문제일 수 있으므로 GitHub 결론을 직접 조회해 판정한다.
          TAP_URL="https://github.com/$TAP_REPO_SLUG/actions/runs/$TAP_RUN"
          TAP_CONCL="$(gh run view "$TAP_RUN" --repo "$TAP_REPO_SLUG" \
            --json status,conclusion --jq '"\(.status)/\(.conclusion)"' 2>/dev/null || true)"
          case "$TAP_CONCL" in
            completed/success)
              TAP_CI="초록 (watch 는 끊겼지만 런은 성공)"
              info "$TAP_CI" ;;
            completed/*)
              TAP_CI="🔴 ${TAP_CONCL#completed/} — $TAP_URL"
              warn "tap CI 가 실패했다. 캐스크는 이미 밀렸다 — 위 런을 열어 볼 것" ;;
            *)
              TAP_CI="확인 못 함 (${TAP_CONCL:-조회 실패}) — $TAP_URL"
              warn "tap CI 결과를 확인하지 못했다: $TAP_URL" ;;
          esac
        fi
      fi
    fi
  fi

  step "배포 완료"
  cat <<EOF
  릴리스   https://github.com/$GH_REPO_SLUG/releases/tag/$VERSION_TAG
  캐스크   brew upgrade --cask kura   (새로 깔 사람은 brew install --cask dinggi5/tap/kura)
  tap CI   $TAP_CI

  다음 단계: MCP 공식 레지스트리에 이 버전을 발행할 것
    ./scripts/publish-registry.sh    (server.json 갱신분은 커밋)

  남은 확인은 사람이 하는 게 낫다:
    - 릴리스 페이지에서 노트가 제대로 보이는지
    - 이미 깔린 앱에서 업데이트 카드가 이 버전을 잡는지
EOF
fi
