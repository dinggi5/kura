# shellcheck shell=bash
# scripts/release.sh 가 순서대로 source 한다. 단독 실행하지 않는다.
# 1. 사전 점검 — 서명·공증·Finder 권한, 배포 준비, 업데이트 서명 키, 버전·트리·태그 일치.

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

# 데이터 보호 키체인용 Developer ID 프로비저닝 프로파일이 지정되면 서명 전에 신원·인증서·만료를 검증한다.
if [[ -n "$CRED_PROVISIONING_PROFILE_PATH" ]]; then
  [[ -r "$CRED_PROVISIONING_PROFILE_PATH" ]] || die \
    "APPLE_PROVISIONING_PROFILE_PATH 파일을 읽지 못함: $CRED_PROVISIONING_PROFILE_PATH"
  [[ -r "$REPO_ROOT/src-tauri/Entitlements.release.plist" ]] || die \
    "엔타이틀먼트 파일이 없다: src-tauri/Entitlements.release.plist"
  PROFILE_XML="$(security cms -D -i "$CRED_PROVISIONING_PROFILE_PATH" 2>/dev/null)" || die \
    "프로비저닝 프로파일을 해석하지 못했다: $CRED_PROVISIONING_PROFILE_PATH"
  SIGNING_CERTS_PEM="$(security find-certificate -a -c "$CRED_IDENTITY" -p 2>/dev/null || true)"
  [[ -n "$SIGNING_CERTS_PEM" ]] || die \
    "키체인에서 서명 인증서 원문을 읽지 못했다: $CRED_IDENTITY"
  VALID_CERT_SHAS="$(awk -v id="$CRED_IDENTITY" 'index($0, "\"" id "\"") > 0 { print toupper($2) }' <<<"$IDENTITIES")"
  [[ -n "$VALID_CERT_SHAS" ]] || die \
    "유효한 서명 인증서 지문을 찾지 못했다: $CRED_IDENTITY"
  # 스크립트가 표준 입력을 쓰므로 프로파일은 환경변수로 넘긴다.
  PROFILE_INFO="$(SIGNING_CERTS_PEM="$SIGNING_CERTS_PEM" VALID_CERT_SHAS="$VALID_CERT_SHAS" PROFILE_XML="$PROFILE_XML" python3 - <<'PY' 2>&1
import base64, datetime, hashlib, os, plistlib, re, sys
data = plistlib.loads(os.environb[b"PROFILE_XML"])
ent = data.get("Entitlements", {})
app_id = ent.get("com.apple.application-identifier", "")
groups = ent.get("keychain-access-groups", [])
teams = data.get("TeamIdentifier", [])
ent_team = ent.get("com.apple.developer.team-identifier")
platforms = data.get("Platform", [])
all_dev = bool(data.get("ProvisionsAllDevices", False))
exp = data.get("ExpirationDate")
if app_id != "74ZAMXKVXN.com.dinggi5.kura":
    sys.exit(f"application-identifier 불일치: {app_id!r}")
if not any(g in ("74ZAMXKVXN.*", "74ZAMXKVXN.com.dinggi5.kura") for g in groups):
    sys.exit(f"keychain-access-groups 누락: {groups!r}")
if "74ZAMXKVXN" not in teams or (ent_team is not None and ent_team != "74ZAMXKVXN"):
    sys.exit(f"TeamIdentifier 불일치: {teams!r} / {ent_team!r}")
if platforms and not any(p in ("OSX", "macOS") for p in platforms):
    sys.exit(f"macOS 프로파일이 아니다: {platforms!r}")
if not all_dev:
    sys.exit("ProvisionsAllDevices=true 인 Developer ID Direct 프로파일이 아니다")
now = datetime.datetime.now(datetime.timezone.utc)
if exp is None:
    sys.exit("ExpirationDate 가 없다")
if exp.tzinfo is None:
    exp = exp.replace(tzinfo=datetime.timezone.utc)
if exp <= now:
    sys.exit(f"프로비저닝 프로파일이 만료됐다: {exp.isoformat()}")
valid_shas = set(os.environ["VALID_CERT_SHAS"].split())
pem_blocks = re.findall(
    r"-----BEGIN CERTIFICATE-----(.*?)-----END CERTIFICATE-----",
    os.environ["SIGNING_CERTS_PEM"],
    re.S,
)
local_ders = {
    der
    for b in pem_blocks
    for der in (base64.b64decode("".join(b.split())),)
    if hashlib.sha1(der).hexdigest().upper() in valid_shas
}
profile_ders = set(data.get("DeveloperCertificates") or [])
if not (local_ders & profile_ders):
    sys.exit("프로파일의 DeveloperCertificates 에 현재 유효 서명 인증서가 없다")
print(f"{data.get('Name', '(unnamed)')} (만료 {exp.date().isoformat()})")
PY
  )" || die "프로비저닝 프로파일 검증 실패: $PROFILE_INFO"
  info "데이터 보호 키체인 프로파일 확인됨: $PROFILE_INFO"
else
  warn "APPLE_PROVISIONING_PROFILE_PATH 미설정 — 데이터 보호 키체인 없이 서명(계정 0 서명·HMAC 보호만 적용)"
fi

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
