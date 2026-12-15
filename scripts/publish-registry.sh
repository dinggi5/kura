#!/usr/bin/env bash
# MCP 공식 레지스트리 발행 (release.sh --publish 완료 후 실행).
#
#   ./scripts/publish-registry.sh            server.json 갱신 + 검증 + 발행
#   ./scripts/publish-registry.sh --dry-run  발행 제외 검증만 수행
#
# 로컬 산출물이 아니라 GitHub 릴리스에 올라간 .mcpb 를 내려받아 sha256 을 계산한다.
# 레지스트리 토큰 수명이 5분이므로 발행 직전에 스크립트가 직접 로그인을 수행한다.
set -euo pipefail

cd "$(dirname "$0")/.."

ok()   { printf '  \033[32m✓\033[0m %s\n' "$*"; }
info() { printf '  %s\n' "$*"; }
die()  { printf '\033[31m✗ %s\033[0m\n' "$*" >&2; exit 1; }

# 발행은 되돌릴 수 없는 원격 작업이므로 알 수 없는 인자는 모두 거부한다.
DRY_RUN=0
for arg in "$@"; do
  case "$arg" in
    --dry-run) DRY_RUN=1 ;;
    *) die "모르는 인자: $arg  (지원: --dry-run)" ;;
  esac
done

REGISTRY_NAME="io.github.dinggi5/kura"
REPO="dinggi5/kura"

command -v mcp-publisher >/dev/null || die \
  "mcp-publisher 가 없다. 설치할 것:  brew install mcp-publisher"
[[ -f server.json ]] || die "server.json 이 없다 (레포 루트에서 관리한다)"

# mcpb/manifest.json 의 버전을 기준으로 릴리스 자산 URL 을 구성한다.
VERSION="$(python3 -c 'import json;print(json.load(open("mcpb/manifest.json"))["version"])')"
ASSET_URL="https://github.com/$REPO/releases/download/v$VERSION/kura-$VERSION.mcpb"

# GitHub Pages 아이콘(docs/icon.png)이 앱 아이콘과 일치하는지 바이트 비교로 확인한다.
cmp -s docs/icon.png src-tauri/icons/icon.png || die \
  "docs/icon.png 이 앱 아이콘과 다르다. 갱신할 것:  cp src-tauri/icons/icon.png docs/icon.png"
ok "아이콘 동기화 확인 (docs/icon.png = 앱 아이콘)"

# 릴리스 자산 다운로드 및 sha256 계산.
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT
curl -fsSL "$ASSET_URL" -o "$TMP_DIR/kura.mcpb" || die \
  "릴리스 자산을 받지 못했다: $ASSET_URL
  v$VERSION 릴리스가 아직 없으면 먼저 배포할 것:  ./scripts/release.sh --publish"
SHA256="$(shasum -a 256 "$TMP_DIR/kura.mcpb" | cut -d' ' -f1)"
ok "릴리스 자산 sha256: $SHA256"

# server.json 의 릴리스 종속 필드 갱신.
python3 - "$VERSION" "$ASSET_URL" "$SHA256" <<'EOF'
import json, sys
version, url, sha = sys.argv[1:4]
with open("server.json") as f:
    doc = json.load(f)
doc["version"] = version
pkgs = doc.get("packages", [])
assert len(pkgs) == 1 and pkgs[0].get("registryType") == "mcpb", \
    "server.json 의 packages 는 mcpb 하나여야 한다"
pkgs[0]["identifier"] = url
pkgs[0]["version"] = version
pkgs[0]["fileSha256"] = sha
with open("server.json", "w") as f:
    json.dump(doc, f, ensure_ascii=False, indent=2)
    f.write("\n")
EOF
if git diff --quiet -- server.json; then
  ok "server.json 최신 (v$VERSION)"
else
  info "server.json 갱신됨 (v$VERSION) — 발행 후 커밋할 것:  git add server.json"
fi

# 스키마 검증.
mcp-publisher validate server.json || die "server.json 검증 실패"
ok "server.json 스키마 검증 통과"

if [[ "$DRY_RUN" == "1" ]]; then
  ok "dry-run 끝 (발행 안 함)"
  exit 0
fi

# 동일 버전 재발행은 레지스트리가 거부하므로 발행 전에 원격 등록 여부를 먼저 확인한다.
LOOKUP="https://registry.modelcontextprotocol.io/v0.1/servers/${REGISTRY_NAME/\//%2F}/versions/$VERSION"
fetch_remote_sha() {
  # 미발행(404) 또는 일시 오류 시 빈 문자열을 반환해 발행 단계로 진행한다.
  curl -fsSL "$LOOKUP" 2>/dev/null | python3 -c '
import json, sys
doc = json.load(sys.stdin)
srv = doc.get("server", doc)
print(srv["packages"][0]["fileSha256"])' 2>/dev/null
}

REMOTE_SHA="$(fetch_remote_sha || true)"
if [[ -n "$REMOTE_SHA" ]]; then
  [[ "$REMOTE_SHA" == "$SHA256" ]] || die \
    "v$VERSION 은 이미 발행돼 있는데 sha256 이 다르다 — 원격 $REMOTE_SHA / 로컬 $SHA256
  릴리스 자산이 발행 후에 바뀌었다는 뜻이다. 버전을 올려 다시 릴리스할 것."
  ok "이미 발행돼 있다: $REGISTRY_NAME v$VERSION (sha256 일치) — 발행 건너뜀"
  exit 0
fi

# 발행 직전 JWT 토큰 만료 여부를 확인하고 필요 시 재로그인한다(수명 5분).
# mcp-publisher 는 XDG_CONFIG_HOME 을 무시하고 ~/.config/mcp-publisher/token.json 만 사용한다.
TOKEN_FILE="$HOME/.config/mcp-publisher/token.json"

# 토큰 남은 수명(초)을 반환하며, 파일 누락·파싱 실패 시 0으로 처리한다.
token_seconds_left() {
  [[ -f "$TOKEN_FILE" ]] || { echo 0; return; }
  python3 - "$TOKEN_FILE" <<'EOF' 2>/dev/null || echo 0
import base64, json, sys, time
try:
    tok = json.load(open(sys.argv[1]))["token"]
    payload = tok.split(".")[1]
    payload += "=" * (-len(payload) % 4)          # base64url 패딩 복원
    exp = json.loads(base64.urlsafe_b64decode(payload))["exp"]
except Exception:
    print(0)
else:
    print(max(0, int(exp - time.time())))
EOF
}

# 발행 및 사후 검증 왕복을 고려한 최소 잔여 수명(초).
NEED_SECONDS=120
LEFT="$(token_seconds_left)"
if [[ "$LEFT" -lt "$NEED_SECONDS" ]]; then
  if [[ "$LEFT" -eq 0 ]]; then
    info "레지스트리 로그인이 없거나 만료됐다 — 지금 로그인한다 (브라우저에서 dinggi5 로 인증)"
  else
    info "토큰이 ${LEFT}초 뒤 만료된다 — 발행 전에 다시 로그인한다"
  fi
  mcp-publisher login github || die "로그인 실패. 브라우저에서 dinggi5 로 인증할 것"
  LEFT="$(token_seconds_left)"
  [[ "$LEFT" -ge "$NEED_SECONDS" ]] || die \
    "로그인은 끝났는데 토큰 수명이 ${LEFT}초뿐이다 — 발행을 시작하지 않는다. 다시 돌릴 것"
fi
ok "레지스트리 토큰 유효 (${LEFT}초 남음)"

mcp-publisher publish server.json || die \
  "발행 실패. 토큰이 만료됐으면 다시 돌릴 것 (이 스크립트가 로그인부터 다시 한다)"

# 사후 검증: 레지스트리 API 응답의 sha256 일치 확인.
REMOTE_SHA="$(fetch_remote_sha || true)"
[[ -n "$REMOTE_SHA" ]] || die "발행 확인 실패: $LOOKUP  (다시 돌리면 확인만 재시도한다)"
[[ "$REMOTE_SHA" == "$SHA256" ]] || die \
  "레지스트리의 sha256 이 우리가 잰 값과 다르다 — 원격 $REMOTE_SHA / 로컬 $SHA256"
ok "레지스트리 발행 확인: $REGISTRY_NAME v$VERSION (sha256 일치)"
info "목록 확인: https://registry.modelcontextprotocol.io/v0.1/servers?search=$REGISTRY_NAME"
