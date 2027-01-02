# shellcheck shell=bash
# scripts/release.sh 가 순서대로 source 한다. 단독 실행하지 않는다.
# Windows 설치본(--windows) — CI 산출물 받기·대조, 로컬 서명, 플랫폼 누락 방지.
# CI 에는 서명 키가 없다. CI 가 만든 바이트를 확인한 뒤 이 맥에서만 서명한다.

WIN_DIR="src-tauri/target/release/bundle/windows"
WIN_EXE=""
WIN_SIG=""
WIN_SHA=""

# 이번 배포의 업데이트 타깃. latest.json 과 누락 점검이 같은 목록을 쓴다.
UPDATER_TARGETS=(darwin-aarch64)
[[ $UNIVERSAL -eq 0 ]] || UPDATER_TARGETS+=(darwin-x86_64)
[[ $WINDOWS -eq 0 ]] || UPDATER_TARGETS+=(windows-x86_64)

# 배포 중인 latest.json 을 $1 에 받는다($2… 는 이번 대상). 덮어쓰다 끊겨 이번 릴리스에 latest.json 만 없는 상태라면
# 복구까지 막히지 않게 직전 정식 릴리스의 것으로 대조한다. 그 밖의 실패는 모두 멈춘다.
fetch_live_manifest() {
  local out="$1" code state prev
  shift
  code="$(curl -sSL --proto '=https' --proto-redir '=https' -o "$out" -w '%{http_code}' \
    "https://github.com/$GH_REPO_SLUG/releases/latest/download/latest.json")" \
    || die "배포 중인 latest.json 을 받지 못했다. 네트워크를 확인하고 다시 돌릴 것"
  [[ "$code" != 200 ]] || return 0
  [[ "$code" == 404 ]] || die "배포 중인 latest.json 을 받지 못했다 (HTTP $code). 잠시 뒤 다시 돌릴 것"
  state="$(gh release view --repo "$GH_REPO_SLUG" --json tagName,assets \
    --jq '[.tagName, any(.assets[]; .name == "latest.json"),
      any(.assets[]; .name | endswith("-setup.exe"))] | @tsv')" || die "최신 릴리스를 조회하지 못했다"
  [[ "$state" == "$VERSION_TAG"$'\t'false$'\t'* ]] || die \
    "최신 릴리스에서 latest.json 을 받을 수 없다 (404). 지금 기존 사용자의 업데이트 확인이 실패하고 있으니
   릴리스 페이지를 먼저 확인할 것:  https://github.com/$GH_REPO_SLUG/releases/latest"
  # 직전 릴리스에는 Windows 가 없었을 수 있다. 이번 릴리스에 설치본이 올라가 있으면 그것을 기준으로 삼는다.
  [[ "$state" != *$'\t'true || " $* " == *" windows-x86_64 "* ]] || die \
    "$VERSION_TAG 릴리스에 Windows 설치본이 있는데 이번 배포에는 없다. --windows 를 붙여 다시 돌릴 것"
  prev="$(gh release list --repo "$GH_REPO_SLUG" --exclude-drafts --exclude-pre-releases --limit 30 \
    --json tagName --jq '.[].tagName' | awk -v now="$VERSION_TAG" '$0 != now && !p { p = $0 } END { print p }')" \
    || die "직전 릴리스를 조회하지 못했다"
  [[ -n "$prev" ]] || die "대조할 직전 릴리스가 없다"
  gh release download "$prev" --repo "$GH_REPO_SLUG" -p latest.json -O "$out" --clobber \
    || die "직전 릴리스($prev)의 latest.json 을 받지 못했다"
  warn "$VERSION_TAG 릴리스에 latest.json 이 없다 — 직전 릴리스 $prev 기준으로 플랫폼을 대조한다"
}

# latest.json 에서 플랫폼이 빠지면 그 사용자는 업데이트 확인부터 실패한다. 게시 전에 막는다.
guard_live_platforms() {
  WIN_TMP="$(mktemp -d)"
  fetch_live_manifest "$WIN_TMP/latest.json" "$@"
  node scripts/release/updater-manifest.mjs guard --live "$WIN_TMP/latest.json" "$@" || die \
    "이번 배포에서 업데이트 대상 플랫폼이 빠진다.
   Windows 사용자가 있는 상태면 --windows 를 붙여 두 플랫폼을 함께 낼 것 (docs/RELEASE.md)"
  rm -rf "$WIN_TMP"; WIN_TMP=""
  info "업데이트 대상 유지 확인됨 ($*)"
}

windows_fetch() {
  step "Windows 산출물 받기"
  command -v gh >/dev/null || die "gh 가 없다:  brew install gh"
  command -v unzip >/dev/null || die "unzip 이 없다"
  local api="repos/$GH_REPO_SLUG/actions" run="$WINDOWS_RUN" picked id digest name names want
  if [[ -z "$run" ]]; then
    run="$(gh run list --repo "$GH_REPO_SLUG" --workflow build-windows.yml --commit "$HEAD_BEFORE" \
      --status success --limit 1 --json databaseId --jq '.[0].databaseId // empty')" \
      || die "Windows 빌드 실행을 조회하지 못했다"
    [[ -n "$run" ]] || die \
      "이 커밋($GIT_SHA)의 성공한 Windows 빌드가 없다. 먼저 돌릴 것:
     gh workflow run build-windows.yml --repo $GH_REPO_SLUG --ref main"
  fi

  WIN_TMP="$(mktemp -d)"
  gh api "$api/runs/$run" >"$WIN_TMP/run.json" || die "실행 $run 을 읽지 못했다"
  gh api "$api/runs/$run/artifacts?per_page=100" >"$WIN_TMP/artifacts.json" || die "아티팩트 목록을 읽지 못했다"
  picked="$(node scripts/release/windows-artifact.mjs select --run "$WIN_TMP/run.json" \
    --artifacts "$WIN_TMP/artifacts.json" --sha "$HEAD_BEFORE" --repo "$GH_REPO_SLUG")" \
    || die "이 실행의 산출물은 쓸 수 없다"
  read -r id digest <<<"$picked"
  gh api "$api/artifacts/$id/zip" >"$WIN_TMP/artifact.zip" || die "아티팩트를 내려받지 못했다"
  [[ "$(shasum -a 256 "$WIN_TMP/artifact.zip" | awk '{print $1}')" == "$digest" ]] \
    || die "아티팩트 묶음의 SHA-256 이 GitHub 기록과 다르다"

  # 압축 안의 경로를 믿지 않는다. 기대한 이름 둘뿐인지 본 뒤 내용만 꺼내 정해진 자리에 쓴다.
  name="Kura_${VERSION_CONF}_x64-setup.exe"
  names="$(unzip -Z1 "$WIN_TMP/artifact.zip" | LC_ALL=C sort)" || die "아티팩트를 열지 못했다"
  want="$(printf '%s\n' "$name" SHA256SUMS | LC_ALL=C sort)"
  [[ "$names" == "$want" ]] || die "아티팩트 구성이 기대와 다르다:"$'\n'"$names"
  rm -rf "$WIN_DIR"
  mkdir -p "$WIN_DIR"
  unzip -p "$WIN_TMP/artifact.zip" "$name" >"$WIN_DIR/$name" || die "설치본을 꺼내지 못했다"
  unzip -p "$WIN_TMP/artifact.zip" SHA256SUMS >"$WIN_DIR/SHA256SUMS" || die "체크섬을 꺼내지 못했다"
  rm -rf "$WIN_TMP"; WIN_TMP=""

  WIN_SHA="$(node scripts/release/windows-artifact.mjs verify --dir "$WIN_DIR" --version "$VERSION_CONF")" \
    || die "Windows 설치본 SHA-256 대조 실패"
  WIN_EXE="$WIN_DIR/$name"
  info "$name · 실행 $run · 커밋 $GIT_SHA"
  info "sha256 $WIN_SHA"
}

# 맥 빌드가 끝난 뒤 부른다(UPDATER_KEY_VALUE 는 build.sh 가 읽어 둔다).
windows_sign() {
  step "Windows 설치본 서명"
  [[ "$(shasum -a 256 "$WIN_EXE" | awk '{print $1}')" == "$WIN_SHA" ]] \
    || die "받은 뒤에 설치본이 바뀌었다: $WIN_EXE"
  WIN_SIG="$WIN_EXE.sig"
  rm -f "$WIN_SIG"
  sign_update_file "$WIN_EXE" >/dev/null || die "Windows 설치본 서명 실패"
  [[ -f "$WIN_SIG" ]] || die "서명 파일이 안 나왔다: $WIN_SIG"
  [[ "$(shasum -a 256 "$WIN_EXE" | awk '{print $1}')" == "$WIN_SHA" ]] \
    || die "서명하는 동안 설치본이 바뀌었다: $WIN_EXE"
  info "$(basename "$WIN_SIG")"
}
