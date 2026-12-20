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

# 입력(소스·Cargo.toml·Cargo.lock·이 스크립트)과 툴체인의 SHA-256 을 산출물 옆 스탬프에 적어 두고,
# 입력과 산출물 지문이 모두 같을 때만 cargo 를 건너뛴다. 수정 시각은 브랜치 전환·캐시 복원 때 믿을 수 없다.
# release.sh 는 자격증명 주입 전에 KURA_SIDECARS_FORCE=1 로 다시 빌드하고, 빌드 안에서는 STRICT 로 대조만 한다.
# 빌드에 영향을 주는 파일만 고른다(편집기 임시 파일·최상위 target 은 빼고, 나중에 생길 build.rs 는 넣는다).
# cargo 설정·rustup 툴체인은 manifest 가 아니라 현재 폴더(리포 루트) 기준으로 읽히므로 루트 쪽을 넣는다.
INPUT_ROOTS=(kura-mcp packages/kura-shared)
sha() { shasum -a 256 "$1" | awk '{print $1}'; }

input_digest() {
  local list r
  for r in "${INPUT_ROOTS[@]}"; do
    [[ -d "$r" ]] || die "$r 를 찾지 못했다 (리포 루트에서 도는 게 맞는지 확인)"
  done
  list="$(
    find "${INPUT_ROOTS[@]}" \( -path kura-mcp/target -o -path packages/kura-shared/target \) -prune \
      -o -type f \( -name '*.rs' -o -name 'Cargo.toml' -o -name 'Cargo.lock' \) -print &&
      find . -maxdepth 2 \( -path './.cargo/config*' -o -name 'rust-toolchain*' \) -type f -print &&
      echo scripts/build-sidecars.sh
  )" || die "지문 입력을 모으지 못했다"
  list="$(LC_ALL=C sort <<<"$list")"
  grep -qx 'kura-mcp/Cargo.lock' <<<"$list" || die "kura-mcp 소스를 찾지 못했다 (리포 루트에서 도는 게 맞는지 확인)"
  {
    rustc -vV
    while IFS= read -r f; do printf '%s  %s\n' "$(sha "$f")" "$f"; done <<<"$list"
  } | shasum -a 256 | awk '{print $1}'
}
INPUT_DIGEST="$(input_digest)"

stamp_path() { printf '%s/.sidecars-%s.sha256' "$OUT_DIR" "$1"; }

# 스탬프 형식: 첫 줄 «inputs <입력 지문>», 이어서 «<번들 이름> <산출물 sha256>».
expected_stamp() {
  local t="$1" pair out
  printf 'inputs %s\n' "$INPUT_DIGEST"
  for pair in "${BINS[@]}"; do
    out="$OUT_DIR/${pair#*:}-$t"
    [[ -f "$out" ]] || return 1
    printf '%s %s\n' "${pair#*:}" "$(sha "$out")"
  done
}

needs_build() {
  local t want
  for t in "${TARGETS[@]}"; do
    want="$(expected_stamp "$t")" || return 0
    [[ -f "$(stamp_path "$t")" && "$(cat "$(stamp_path "$t")")" == "$want" ]] || return 0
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

if [[ "${KURA_SIDECARS_FORCE:-0}" == "1" ]]; then
  info "강제 빌드 (KURA_SIDECARS_FORCE=1)"
elif ! needs_build; then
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
  # 환경의 CARGO_TARGET_DIR·전역 target-dir 설정과 무관하게 REL_DIR 에서 꺼내도록 산출 폴더를 고정하고,
  # build.target 설정 등으로 다른 곳에 빌드돼도 옛 파일을 집지 않게 꺼낼 자리를 먼저 비운다.
  for pair in "${BINS[@]}"; do rm -f "$REL_DIR/${pair%%:*}"; done
  cargo build --release --locked --manifest-path kura-mcp/Cargo.toml --target-dir kura-mcp/target \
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
  # 모든 산출물을 바꾼 뒤에만 스탬프를 쓴다. 중간에 실패하면 스탬프가 어긋나 다음에 다시 빌드한다.
  stamp="$(stamp_path "$t")"
  expected_stamp "$t" > "$stamp.tmp" || die "산출물 지문을 적지 못했다 ($t)"
  mv -f "$stamp.tmp" "$stamp"
done
