# shellcheck shell=bash
# scripts/release.sh 가 순서대로 source 한다. 단독 실행하지 않는다.
# 2. 테스트 · 3. 빌드·서명 — 자격증명 없이 컴파일하고 번들·서명·공증에만 자격증명을 싣는다.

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
# 사이드카는 캐시된 산출물을 믿지 않고 이 커밋의 소스로 강제 빌드해 입력·산출물 지문을 새로 적는다.
if [[ $UNIVERSAL -eq 1 ]]; then
  KURA_SIDECARS_FORCE=1 ./scripts/build-sidecars.sh aarch64-apple-darwin x86_64-apple-darwin || die "사이드카 빌드 실패"
else
  KURA_SIDECARS_FORCE=1 ./scripts/build-sidecars.sh || die "사이드카 빌드 실패"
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

if [[ -n "$CRED_PROVISIONING_PROFILE_PATH" ]]; then
  PROVISION_CFG="$(mktemp -t kura-provision-XXXXXX.json)"
  PROFILE_ABS="$(cd "$(dirname "$CRED_PROVISIONING_PROFILE_PATH")" && pwd)/$(basename "$CRED_PROVISIONING_PROFILE_PATH")"
  ENT_ABS="$REPO_ROOT/src-tauri/Entitlements.release.plist"
  PROFILE_ABS="$PROFILE_ABS" ENT_ABS="$ENT_ABS" PROVISION_CFG="$PROVISION_CFG" python3 - <<'PY' \
    || die "프로비저닝 번들 설정 파일을 만들지 못했다"
import json, os, pathlib
doc = {
    "bundle": {
        "macOS": {
            "entitlements": os.environ["ENT_ABS"],
            "files": {
                "embedded.provisionprofile": os.environ["PROFILE_ABS"],
            },
        }
    }
}
pathlib.Path(os.environ["PROVISION_CFG"]).write_text(json.dumps(doc))
PY
  BUNDLE_ARGS+=(--config "$PROVISION_CFG")
fi

env "${BUNDLE_ENV[@]}" npm run tauri bundle -- "${BUNDLE_ARGS[@]}"
if [[ -n "$PROVISION_CFG" ]]; then
  rm -f "$PROVISION_CFG"
  PROVISION_CFG=""
fi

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
