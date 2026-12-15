#!/usr/bin/env bash
# Claude 데스크톱 확장(.mcpb) 패키징 — src-tauri/target/mcpb/kura-<버전>.mcpb
# 번들에는 실행 파일 없이 manifest 와 런처 스크립트만 포함하며, 런처가 설치된 Kura.app 의
# 서명된 kura-mcp 를 검증 후 실행한다. 동일 파일을 src-tauri/resources/kura.mcpb 로도 복사해
# 앱 번들에 동봉한다.
set -euo pipefail

cd "$(dirname "$0")/.."

ok()   { printf '  \033[32m✓\033[0m %s\n' "$*"; }
info() { printf '  %s\n' "$*"; }
die()  { printf '\033[31m✗ %s\033[0m\n' "$*" >&2; exit 1; }

SRC_DIR="mcpb"
OUT_DIR="src-tauri/target/mcpb"
STAGE="$OUT_DIR/stage"

command -v npx >/dev/null || die "npx 가 없다 (Node 필요)"
[[ -f "$SRC_DIR/manifest.json" ]] || die "$SRC_DIR/manifest.json 이 없다"
[[ -x "$SRC_DIR/server/kura-mcp" ]] || die \
  "$SRC_DIR/server/kura-mcp 에 실행 비트가 없다:  chmod +x $SRC_DIR/server/kura-mcp"

VERSION_CONF="$(python3 -c 'import json;print(json.load(open("src-tauri/tauri.conf.json"))["version"])')"
VERSION_MCPB="$(python3 -c 'import json;print(json.load(open("mcpb/manifest.json"))["version"])')"
# 앱과 확장 버전 일치를 보장한다(release.sh 사전 점검과 동일 기준).
[[ "$VERSION_CONF" == "$VERSION_MCPB" ]] || die \
  "버전 불일치 — tauri.conf.json=$VERSION_CONF / mcpb/manifest.json=$VERSION_MCPB"

MCPB_FILE="$OUT_DIR/kura-$VERSION_CONF.mcpb"
# 앱 Resources 동봉용 고정 경로(tauri.conf.json bundle.resources 에서 참조).
RESOURCE_FILE="src-tauri/resources/kura.mcpb"

# 신선도 검사: release.sh 가 자격증명 주입 전에 선행 빌드하므로, beforeBuildCommand 안에서는
# 최신 산출물이 있으면 재실행을 건너뛰어 자격증명 환경에서 npx 가 돌지 않게 한다.
# 스크립트 자체와 package-lock.json 도 입력에 포함해 패킹 로직·도구 버전 변경을 감지한다.
SOURCES=("$SRC_DIR/manifest.json" "$SRC_DIR/server/kura-mcp" \
  "src-tauri/icons/icon.png" "src-tauri/tauri.conf.json" \
  "scripts/build-mcpb.sh" "package-lock.json")
needs_build() {
  local out src
  for out in "$MCPB_FILE" "$RESOURCE_FILE"; do
    [[ -f "$out" ]] || return 0
    for src in "${SOURCES[@]}"; do
      [[ "$out" -nt "$src" ]] || return 0
    done
  done
  # build.rs 가 만드는 빈 자리표시자는 mtime 만으로 최신 판정될 수 있으므로 바이트 일치까지 확인한다.
  cmp -s "$MCPB_FILE" "$RESOURCE_FILE" || return 0
  return 1
}
if [[ "${KURA_SIDECARS_STRICT:-0}" == "1" ]]; then
  if needs_build; then
    die "확장(.mcpb)이 최신이 아닌데 STRICT 모드다.
  자격증명이 실린 빌드 안에서 도구를 돌리지 않으려고 막아 둔 것이다.
  release.sh 가 빌드 전에 부르는 곳에서 실패했을 가능성이 크다 — 위 로그를 확인할 것."
  fi
  ok "확장 최신 (STRICT: 빌드 안 함)"
  exit 0
fi
if ! needs_build; then
  ok "확장 최신  $MCPB_FILE"
  exit 0
fi

rm -rf "$STAGE"
mkdir -p "$STAGE/server"
cp "$SRC_DIR/manifest.json" "$STAGE/manifest.json"
cp "$SRC_DIR/server/kura-mcp" "$STAGE/server/kura-mcp"
chmod +x "$STAGE/server/kura-mcp"
# 앱 아이콘(512x512 PNG)을 단일 정본으로 사용해 아이콘 불일치를 방지한다.
cp src-tauri/icons/icon.png "$STAGE/icon.png"

rm -f "$MCPB_FILE"
npx --no-install mcpb pack "$STAGE" "$MCPB_FILE" >/dev/null \
  || die "mcpb pack 실패 (자세히 보려면: npx mcpb pack $STAGE)"
[[ -f "$MCPB_FILE" ]] || die "번들이 안 나왔다: $MCPB_FILE"

# 생성된 번들 내용 및 제약 검증.
LIST="$(unzip -Z1 "$MCPB_FILE")" || die "번들을 열지 못했다"
for want in manifest.json server/kura-mcp icon.png; do
  grep -Fxq "$want" <<<"$LIST" || die "번들에 $want 가 없다"
done

# 독립 Mach-O 는 공증 티켓 스테이플이 불가하므로 번들 내 실행 파일 포함을 차단한다.
VERIFY_DIR="$OUT_DIR/verify"
rm -rf "$VERIFY_DIR"
mkdir -p "$VERIFY_DIR"
unzip -qq "$MCPB_FILE" -d "$VERIFY_DIR" || die "번들 압축을 풀지 못했다"
while IFS= read -r f; do
  if file -b "$f" | grep -q 'Mach-O'; then
    die "번들에 실행 파일이 들어 있다: ${f#"$VERIFY_DIR/"}
  이 번들은 서명·공증을 안 하는 전제로 만들어졌다. 설계를 바꿀 거면 release.sh 도 같이 볼 것."
  fi
done < <(find "$VERIFY_DIR" -type f)

# zip 압축 해제 후에도 런처 실행 비트가 유지되는지 확인한다.
[[ -x "$VERIFY_DIR/server/kura-mcp" ]] || die \
  "압축을 푸니 런처에 실행 비트가 없다. mcpb 가 파일 모드를 잃은 것이다 — 이대로 배포하면 안 된다."

# 런처 대상 경로와 tauri.conf.json externalBin 설정이 일치하는지 확인한다.
grep -q 'Contents/MacOS/kura-mcp' "$VERIFY_DIR/server/kura-mcp" || die \
  "런처가 Contents/MacOS/kura-mcp 를 가리키지 않는다"
python3 -c '
import json,sys
c=json.load(open("src-tauri/tauri.conf.json"))
b=c.get("bundle",{}).get("externalBin",[])
assert "binaries/kura-mcp" in b, f"tauri.conf.json 의 externalBin 에 binaries/kura-mcp 가 없다: {b}"
' || die "앱이 kura-mcp 사이드카를 넣지 않는다 — 확장이 가리킬 바이너리가 안 생긴다"

rm -rf "$VERIFY_DIR"

# 릴리스 자산과 앱 동봉본의 sha256 일치를 위해 재패킹 대신 바이트 사본을 복사한다.
mkdir -p "$(dirname "$RESOURCE_FILE")"
rm -f "$RESOURCE_FILE"
cp "$MCPB_FILE" "$RESOURCE_FILE"

ok "$MCPB_FILE  $(du -h "$MCPB_FILE" | cut -f1)"
ok "$RESOURCE_FILE (앱 Resources 동봉본)"
info "설치: Finder 에서 더블클릭하거나 Claude 데스크톱 설정 → 확장에서 파일 선택"
