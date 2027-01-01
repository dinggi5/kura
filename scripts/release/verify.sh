# shellcheck shell=bash
# scripts/release.sh 가 순서대로 source 한다. 단독 실행하지 않는다.
# 4. 앱 검증 — 서명·신원·아키텍처, 사이드카, 업데이트 산출물.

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

check_dp_entitlements() {
  local target_app="$1" label="$2"
  [[ -f "$target_app/Contents/embedded.provisionprofile" ]] || die \
    "$label 안에 Contents/embedded.provisionprofile 이 없다"
  cmp -s "$target_app/Contents/embedded.provisionprofile" "$CRED_PROVISIONING_PROFILE_PATH" || die \
    "$label 의 embedded.provisionprofile 이 지정한 원본과 다르다"
  local ent_xml
  ent_xml="$(codesign -d --entitlements - --xml "$target_app" 2>/dev/null)" || die \
    "$label 의 엔타이틀먼트를 읽지 못했다"
  [[ -n "$ent_xml" ]] || die "$label 에 엔타이틀먼트가 비어 있다"
  # 스크립트가 표준 입력을 쓰므로 엔타이틀먼트는 환경변수로 넘긴다.
  local ent_err
  ent_err="$(ENT_XML="$ent_xml" python3 - <<'PY' 2>&1
import os, plistlib, sys
ent = plistlib.loads(os.environb[b"ENT_XML"])
if ent.get("com.apple.application-identifier") != "74ZAMXKVXN.com.dinggi5.kura":
    sys.exit("com.apple.application-identifier 불일치")
groups = ent.get("keychain-access-groups") or []
if "74ZAMXKVXN.com.dinggi5.kura" not in groups:
    sys.exit("keychain-access-groups 누락")
PY
  )" || die "$label 의 데이터 보호 키체인 엔타이틀먼트 검증 실패: $ent_err"
}

check_sidecar_no_dp_entitlements() {
  local sc_path="$1" label="$2"
  [[ -x "$sc_path" ]] || die "$label 실행 파일이 없다: $sc_path"
  local sc_ent
  sc_ent="$(codesign -d --entitlements - --xml "$sc_path" 2>/dev/null)" || die \
    "$label 의 엔타이틀먼트를 읽지 못했다"
  if grep -Eq 'keychain-access-groups|com\.apple\.application-identifier' <<<"$sc_ent"; then
    die "$label 에 키체인·앱 식별자 엔타이틀먼트가 들어갔다 — 사이드카는 메인 앱 키체인 그룹을 가지면 안 된다"
  fi
}

if [[ -n "$CRED_PROVISIONING_PROFILE_PATH" ]]; then
  check_dp_entitlements "$APP_PATH" "앱"
  info "데이터 보호 키체인 프로파일·엔타이틀먼트 확인됨"
fi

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
  if [[ -n "$CRED_PROVISIONING_PROFILE_PATH" ]]; then
    check_sidecar_no_dp_entitlements "$SC_PATH" "$SC_BIN"
  fi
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
if [[ -n "$CRED_PROVISIONING_PROFILE_PATH" ]]; then
  check_dp_entitlements "$UPDATER_APP" "업데이트 tar 안의 앱"
  for sc in kura-mcp kura-cli; do
    check_sidecar_no_dp_entitlements "$UPDATER_APP/Contents/MacOS/$sc" "업데이트 tar 안의 $sc"
  done
fi
info "신원 확인: 팀 $UPD_TEAM · $UPD_IDENT · $UPD_VERSION"
rm -rf "$UPDATER_DIR"; UPDATER_DIR=""
