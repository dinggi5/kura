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
#   ./scripts/release.sh --windows       이 커밋의 Windows CI 산출물을 받아 대조·서명하고 latest.json 에 함께 싣는다
#   ./scripts/release.sh --windows-run=ID  받을 CI 실행을 직접 고른다 (--windows 포함)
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

# 단계별 본문은 scripts/release/ 에 있고, 한 셸에서 순서대로 source 해 변수·trap 을 그대로 잇는다.
# shellcheck source=scripts/release/lib.sh
. "$REPO_ROOT/scripts/release/lib.sh"
# shellcheck source=scripts/release/options.sh
. "$REPO_ROOT/scripts/release/options.sh"
# shellcheck source=scripts/release/preflight.sh
. "$REPO_ROOT/scripts/release/preflight.sh"

# shellcheck source=scripts/release/windows.sh
. "$REPO_ROOT/scripts/release/windows.sh"

# --- 이어 배포 (--resume-publish) ---
# 지난 빌드의 매니페스트와 모든 산출물 sha256·공증 티켓이 일치할 때만 2~7단계를 생략한다.
MANIFEST_REL="src-tauri/target/release/bundle/macos/release-manifest.env"
if [[ $RESUME -eq 1 ]]; then
  step "지난 빌드 산출물 대조 (--resume-publish)"
  [[ $UNIVERSAL -eq 0 ]] || die "--resume-publish 는 --universal 과 같이 못 쓴다"
  [[ -f "$MANIFEST_REL" ]] || die "지난 빌드의 지문 파일($MANIFEST_REL)이 없다 — 이어 할 빌드가 없으니 --publish 로 처음부터"
  unset M_WINEXE M_WINEXE_SHA M_WINSIG M_WINSIG_SHA
  # shellcheck disable=SC1090
  source "$MANIFEST_REL"
  [[ "${M_GIT:-}" == "$(git rev-parse HEAD)" ]] || die "지난 빌드는 커밋 ${M_GIT:-?} 의 것이다(지금 HEAD $(git rev-parse --short HEAD)). --publish 로 처음부터"
  [[ "${M_VERSION:-}" == "$VERSION_CONF" ]] || die "지난 빌드는 버전 ${M_VERSION:-?} 이다(지금 $VERSION_CONF). --publish 로 처음부터"
  CUR_DP_PROFILE_SHA=""
  if [[ -n "$CRED_PROVISIONING_PROFILE_PATH" ]]; then
    CUR_DP_PROFILE_SHA="$(shasum -a 256 "$CRED_PROVISIONING_PROFILE_PATH" | awk '{print $1}')"
  fi
  [[ "${M_DP_PROFILE_SHA:-}" == "$CUR_DP_PROFILE_SHA" ]] || die \
    "지난 빌드의 프로비저닝 프로파일 설정이 현재와 다르다. --publish 로 처음부터"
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
  if [[ -n "${M_WINEXE:-}" ]]; then
    check_art "$M_WINEXE" "$M_WINEXE_SHA"
    check_art "$M_WINSIG" "$M_WINSIG_SHA"
    WIN_EXE="$M_WINEXE"; WIN_SIG="$M_WINSIG"; WIN_SHA="$M_WINEXE_SHA"
    guard_live_platforms darwin-aarch64 windows-x86_64
  else
    [[ $WINDOWS -eq 0 ]] || die "지난 빌드에 Windows 설치본이 없다. --publish --windows 로 처음부터"
    guard_live_platforms darwin-aarch64
  fi
  xcrun stapler validate -q "$M_DMG" >/dev/null 2>&1 || die "DMG 에 공증 티켓이 없다: $M_DMG"
  DMG_PATH="$M_DMG"; UPDATER_TAR="$M_TAR"; UPDATER_SIG="$M_SIG"; LATEST_JSON="$M_LATEST"
  MCPB_PATH="$M_MCPB"; MCPB_SHA256="$M_MCPB_SHA"; RELEASE_BODY="$M_BODY"; SHA256="$M_DMG_SHA"
  info "커밋 $GIT_SHA · 버전 $VERSION_CONF 의 산출물 그대로 — 배포 단계로 간다"
else
  # 15분 걸리는 맥 빌드 전에 먼저 받아 대조한다. 서명은 빌드·검증이 끝난 뒤에 한다.
  [[ $PUBLISH -eq 0 ]] || guard_live_platforms "${UPDATER_TARGETS[@]}"
  [[ $WINDOWS -eq 0 ]] || windows_fetch
  # shellcheck source=scripts/release/build.sh
  . "$REPO_ROOT/scripts/release/build.sh"
  # shellcheck source=scripts/release/verify.sh
  . "$REPO_ROOT/scripts/release/verify.sh"
  [[ $WINDOWS -eq 0 ]] || windows_sign
  # shellcheck source=scripts/release/package.sh
  . "$REPO_ROOT/scripts/release/package.sh"
fi

RELEASE_OK=1
# shellcheck source=scripts/release/publish.sh
. "$REPO_ROOT/scripts/release/publish.sh"
