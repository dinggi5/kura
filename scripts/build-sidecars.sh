#!/usr/bin/env bash
# kura-mcp 크레이트의 바이너리를 Tauri 사이드카(externalBin) 경로에 배치한다.
#
#   ./scripts/build-sidecars.sh                                         호스트 아키텍처
#   ./scripts/build-sidecars.sh aarch64-apple-darwin x86_64-apple-darwin  유니버설 빌드
#
# Tauri v2 규칙상 `binaries/<이름>-<타깃트리플>` 로 두면 번들링 시 `Contents/MacOS/<이름>` 으로 배치된다.
# CLI 는 앱 본체 실행 파일(`Contents/MacOS/kura`)과의 이름 충돌을 피하기 위해 `kura-cli` 로 넣는다.
set -euo pipefail

cd "$(dirname "$0")/.."

ok()   { printf '  \033[32m✓\033[0m %s\n' "$*"; }
info() { printf '  %s\n' "$*"; }
die()  { printf '\033[31m✗ %s\033[0m\n' "$*" >&2; exit 1; }

OUT_DIR="src-tauri/binaries"
# "<cargo 바이너리명>:<번들 내 이름>"
BINS=("kura-mcp:kura-mcp" "kura:kura-cli")

TARGETS=("$@")
if [[ ${#TARGETS[@]} -eq 0 ]]; then
  HOST_TRIPLE="$(rustc -vV | awk '/^host:/{print $2}')" \
    || die "rustc 로 호스트 타깃을 알아내지 못했다"
  [[ -n "$HOST_TRIPLE" ]] || die "rustc -vV 에 host 줄이 없다"
  TARGETS=("$HOST_TRIPLE")
fi

# 최신 산출물이 있으면 cargo 를 건너뛴다. release.sh 가 자격증명 주입 전에 선행 빌드해
# beforeBuildCommand 호출 시 의존성 build.rs 에 자격증명이 노출되지 않도록 하기 위함이다.
SRC_NEWEST=""
while IFS= read -r f; do
  [[ -z "$SRC_NEWEST" || "$f" -nt "$SRC_NEWEST" ]] && SRC_NEWEST="$f"
# 스크립트 자체와 packages/kura-shared(공유 정책 크레이트)도 입력에 포함해 변경 누락을 막는다.
done < <(find kura-mcp/src packages/kura-shared/src packages/kura-shared/Cargo.toml kura-mcp/Cargo.toml kura-mcp/Cargo.lock scripts/build-sidecars.sh -type f)
[[ -n "$SRC_NEWEST" ]] || die "kura-mcp 소스를 찾지 못했다 (리포 루트에서 도는 게 맞는지 확인)"

needs_build() {
  local t out
  for t in "${TARGETS[@]}"; do
    for pair in "${BINS[@]}"; do
      out="$OUT_DIR/${pair#*:}-$t"
      [[ -f "$out" && "$out" -nt "$SRC_NEWEST" ]] || return 0
    done
  done
  return 1
}

# STRICT 모드(release.sh)에서는 자격증명이 실린 빌드 중 재컴파일을 막기 위해 최신 상태만 허용한다.
if [[ "${KURA_SIDECARS_STRICT:-0}" == "1" ]]; then
  if needs_build; then
    die "사이드카가 최신이 아닌데 STRICT 모드다.
  자격증명이 실린 빌드 안에서 cargo 를 돌리지 않으려고 막아 둔 것이다.
  release.sh 가 빌드 전에 부르는 곳에서 실패했을 가능성이 크다 — 위 로그를 확인할 것."
  fi
  ok "사이드카 최신 (STRICT: 빌드 안 함)"
  exit 0
fi

if ! needs_build; then
  ok "사이드카 최신 (${TARGETS[*]})"
  exit 0
fi

mkdir -p "$OUT_DIR"
INSTALLED_TARGETS="$(rustup target list --installed 2>/dev/null || true)"

for t in "${TARGETS[@]}"; do
  if [[ -n "$INSTALLED_TARGETS" ]] && ! grep -qx "$t" <<<"$INSTALLED_TARGETS"; then
    die "타깃 $t 가 설치돼 있지 않다:  rustup target add $t"
  fi
  info "빌드 $t"
  # 호스트 타깃에 --target 을 명시하면 의존성 트리가 중복 빌드되므로 크로스 타깃에만 지정한다.
  TARGET_ARGS=()
  REL_DIR="kura-mcp/target/release"
  if [[ "$t" != "$(rustc -vV | awk '/^host:/{print $2}')" ]]; then
    TARGET_ARGS=(--target "$t")
    REL_DIR="kura-mcp/target/$t/release"
  fi
  # 배포 바이너리 의존성 고정을 위해 Cargo.lock 변경을 금지한다.
  cargo build --release --locked --manifest-path kura-mcp/Cargo.toml \
    "${TARGET_ARGS[@]+"${TARGET_ARGS[@]}"}" --bin kura-mcp --bin kura \
    || die "cargo 빌드 실패 ($t)"

  for pair in "${BINS[@]}"; do
    src="$REL_DIR/${pair%%:*}"
    out="$OUT_DIR/${pair#*:}-$t"
    [[ -f "$src" ]] || die "cargo 가 만든 파일이 없다: $src"
    # 실행 중인 바이너리에 직접 덮어쓰면 프로세스가 크래시할 수 있어 기존 파일을 제거한 뒤 복사한다.
    rm -f "$out"
    cp "$src" "$out"
    chmod +x "$out"
    ok "$(basename "$out")  $(du -h "$out" | cut -f1)"
  done
done
