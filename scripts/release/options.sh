# shellcheck shell=bash
# scripts/release.sh 가 순서대로 source 한다. 단독 실행하지 않는다.
# 인자 해석, 자격증명 불러오기·격리, 실패 산출물 격리 trap.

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
WINDOWS=0
WINDOWS_RUN=""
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
    --windows)     WINDOWS=1 ;;
    --windows-run=*)
      WINDOWS=1; WINDOWS_RUN="${arg#*=}"
      [[ "$WINDOWS_RUN" =~ ^[0-9]+$ ]] || die "--windows-run 에는 실행 번호를 적는다: $arg" ;;
    -h|--help)     sed -n '3,24p' "$0"; exit 0 ;;
    *)             die "모르는 옵션: $arg  (--help 로 사용법 확인)" ;;
  esac
done

[[ $REPLACE_ASSETS -eq 0 || $PUBLISH -eq 1 ]] || die "--replace-assets 는 --publish 와 같이 쓴다"
[[ $RESUME -eq 0 || -z "$WINDOWS_RUN" ]] || die "--resume-publish 와 --windows-run 은 같이 쓸 수 없다"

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
CRED_PROVISIONING_PROFILE_PATH="${APPLE_PROVISIONING_PROFILE_PATH:-}"
unset APPLE_SIGNING_IDENTITY APPLE_API_KEY APPLE_API_ISSUER APPLE_API_KEY_PATH \
      APPLE_ID APPLE_PASSWORD APPLE_TEAM_ID APPLE_PROVISIONING_PROFILE_PATH \
      TAURI_SIGNING_PRIVATE_KEY TAURI_SIGNING_PRIVATE_KEY_PATH TAURI_SIGNING_PRIVATE_KEY_PASSWORD

# 실패 종료 시 이번 실행이 만든 미완성 DMG 를 *.FAILED.dmg 로 격리해 정상 산출물로 오인하지 않게 한다.
PROBE_DIR=""
NOTARY_ERR=""
UPDATER_DIR=""
SIGN_TMP_DIR=""
WIN_TMP=""
BUNDLE_DIR=""
OWNS_OUTPUT=0
RELEASE_OK=0
cleanup() {
  if [[ -n "$PROBE_DIR" ]]; then rm -rf "$PROBE_DIR"; fi
  if [[ -n "$NOTARY_ERR" ]]; then rm -f "$NOTARY_ERR"; fi
  if [[ -n "$UPDATER_DIR" ]]; then rm -rf "$UPDATER_DIR"; fi
  if [[ -n "$SIGN_TMP_DIR" ]]; then rm -rf "$SIGN_TMP_DIR"; fi
  if [[ -n "$WIN_TMP" ]]; then rm -rf "$WIN_TMP"; fi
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
