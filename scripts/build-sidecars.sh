#!/usr/bin/env bash
# kura-mcp 사이드카 빌드 셸 진입점(release.sh 호환 래퍼).
# 크로스 플랫폼 단일 정본인 scripts/build-sidecars.mjs 로 그대로 위임해 입력·산출물 스탬프를 일치시킨다.
set -euo pipefail
exec node "$(dirname "$0")/build-sidecars.mjs" "$@"
