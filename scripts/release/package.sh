# shellcheck shell=bash
# scripts/release.sh 가 순서대로 source 한다. 단독 실행하지 않는다.
# 5. DMG 공증 · 6. latest.json · 6-b. .mcpb · 7. 결과와 이어 배포용 매니페스트.

# --- 5. DMG 공증 ---
# Tauri 는 앱까지만 공증하므로 DMG 는 별도로 제출하고 스테이플한다.
if [[ $NOTARIZE -eq 1 ]]; then
  step "DMG 공증 (애플 서버 응답까지 몇 분 걸린다)"

  NOTARY_ERR="$(mktemp)"
  if ! SUBMIT_JSON="$(xcrun notarytool submit "$DMG_PATH" "${NOTARY_AUTH[@]}" --wait --output-format json 2>"$NOTARY_ERR")"; then
    warn "notarytool 제출이 실패했다. 도구가 남긴 말:"
    sed 's/^/  /' "$NOTARY_ERR"
    rm -f "$NOTARY_ERR"
    die "공증 제출 실패 — 네트워크와 자격증명을 확인할 것"
  fi
  rm -f "$NOTARY_ERR"

  STATUS="$(python3 -c 'import json,sys;print(json.load(sys.stdin).get("status",""))' <<<"$SUBMIT_JSON" 2>/dev/null || true)"
  SUBMIT_ID="$(python3 -c 'import json,sys;print(json.load(sys.stdin).get("id",""))' <<<"$SUBMIT_JSON" 2>/dev/null || true)"
  if [[ -z "$STATUS" ]]; then
    warn "notarytool 응답을 해석하지 못했다. 받은 그대로:"
    printf '%s\n' "$SUBMIT_JSON" | sed 's/^/  /'
    die "공증 결과 확인 실패"
  fi
  info "제출 $SUBMIT_ID → $STATUS"

  if [[ "$STATUS" != "Accepted" ]]; then
    warn "공증 거부됨. 애플이 보낸 사유:"
    xcrun notarytool log "$SUBMIT_ID" "${NOTARY_AUTH[@]}" 2>&1 | sed 's/^/  /' || true
    die "공증 실패 ($STATUS)"
  fi

  xcrun stapler staple "$DMG_PATH" 2>&1 | sed 's/^/  /' || die "DMG 에 티켓을 못 박았다"
  xcrun stapler validate "$DMG_PATH" >/dev/null || die "DMG 스테이플 검증 실패"
  info "DMG 티켓 확인"

  # 브라우저 다운로드 환경을 재현하기 위해 사본에만 com.apple.quarantine 을 붙여 Gatekeeper 를 검증한다.
  QDMG="$(mktemp -d)/$(basename "$DMG_PATH")"
  cp "$DMG_PATH" "$QDMG" || die "Gatekeeper 재현용 사본을 못 만들었다"
  xattr -w com.apple.quarantine "0083;00000000;Safari;$(uuidgen)" "$QDMG" \
    || die "quarantine 딱지를 못 붙였다"
  GK_OUT="$(spctl -a -t open --context context:primary-signature -vv "$QDMG" 2>&1)" || {
    printf '%s\n' "$GK_OUT" | sed 's/^/  /'
    rm -rf "$(dirname "$QDMG")"
    die "Gatekeeper 가 DMG 를 거부했다 — 받는 사람 맥에서 경고 없이 안 열린다"
  }
  rm -rf "$(dirname "$QDMG")"
  # 공증 통과 근거(Notarized Developer ID)까지 확인한다.
  grep -q "source=Notarized Developer ID" <<<"$GK_OUT" || {
    printf '%s\n' "$GK_OUT" | sed 's/^/  /'
    die "Gatekeeper 는 통과시켰는데 근거가 공증이 아니다 — 위 source 를 볼 것"
  }
  info "Gatekeeper 재현 통과 (quarantine 붙인 사본 · source=Notarized Developer ID)"
fi

# --- 6. latest.json ---
step "latest.json"

LATEST_JSON="$BUNDLE_DIR/macos/latest.json"
TAR_URL_BASE="https://github.com/$GH_REPO_SLUG/releases/download/$VERSION_TAG"

NOTES_FILE="docs/release-notes/$VERSION_TAG.md"
if [[ -f "$NOTES_FILE" ]]; then
  info "릴리스 노트: $NOTES_FILE"
else
  warn "$NOTES_FILE 이 없다. 업데이트 화면에 상세 내용 대신 릴리스 페이지 안내만 뜬다"
  warn "  지갑에 새 코드를 넣는 승인 화면이라, 무엇이 바뀌는지는 적어 주는 편이 맞다"
fi

UPDATER_TARGETS=(darwin-aarch64)
[[ $UNIVERSAL -eq 0 ]] || UPDATER_TARGETS+=(darwin-x86_64)

LATEST_JSON="$LATEST_JSON" \
LJ_VERSION="$VERSION_CONF" \
LJ_URL="$TAR_URL_BASE/Kura.app.tar.gz" \
LJ_SIG_FILE="$UPDATER_SIG" \
LJ_NOTES_FILE="$NOTES_FILE" \
LJ_TARGETS="${UPDATER_TARGETS[*]}" \
python3 - <<'PY' || die "latest.json 을 만들지 못했다"
import json, os, pathlib, datetime

sig = pathlib.Path(os.environ["LJ_SIG_FILE"]).read_text().strip()
notes_path = pathlib.Path(os.environ["LJ_NOTES_FILE"])
notes = notes_path.read_text().strip() if notes_path.is_file() else \
    "자세한 변경 내용은 릴리스 페이지를 확인하세요: https://github.com/dinggi5/kura/releases"

entry = {"signature": sig, "url": os.environ["LJ_URL"]}
doc = {
    "version": os.environ["LJ_VERSION"],
    "notes": notes,
    "pub_date": datetime.datetime.now(datetime.timezone.utc)
                    .replace(microsecond=0).isoformat().replace("+00:00", "Z"),
    "platforms": {t: entry for t in os.environ["LJ_TARGETS"].split()},
}
pathlib.Path(os.environ["LATEST_JSON"]).write_text(
    json.dumps(doc, ensure_ascii=False, indent=2) + "\n")
PY
info "$LATEST_JSON ($(IFS=,; echo "${UPDATER_TARGETS[*]}"))"

# --- 6-b. Claude 데스크톱 확장 .mcpb ---
# 릴리스 자산과 앱 동봉본이 바이트 단위로 동일한지 대조한다.
step "Claude 데스크톱 확장"
MCPB_PATH="src-tauri/target/mcpb/kura-$VERSION_CONF.mcpb"
[[ -f "$MCPB_PATH" ]] || die "확장이 없다: $MCPB_PATH (빌드 전 단계가 만들었어야 한다)"
cmp -s "$MCPB_PATH" "src-tauri/resources/kura.mcpb" || die \
  "릴리스 자산과 앱 동봉본(.mcpb)이 다르다 — 빌드 중에 확장이 다시 만들어졌다는 뜻이다"

# --- 7. 결과 ---
step "완료"
SHA256="$(shasum -a 256 "$DMG_PATH" | awk '{print $1}')"
SIZE="$(du -h "$DMG_PATH" | awk '{print $1}')"
TAR_SIZE="$(du -h "$UPDATER_TAR" | awk '{print $1}')"
cat <<EOF
  파일    $DMG_PATH
  크기    $SIZE
  버전    $VERSION_CONF ($GIT_SHA)
  sha256  $SHA256

  업데이트 $UPDATER_TAR ($TAR_SIZE)
           $UPDATER_SIG
           $LATEST_JSON

  Homebrew Cask 나 릴리스 노트에 넣을 체크섬이 위 sha256 이다.
  🔴 업데이트 3종(tar·sig·latest.json)을 릴리스에 **같이** 올려야 한다. latest.json 이
     빠지면 기존 사용자는 새 버전이 나온 걸 영영 모르고, tar 가 빠지면 설치가 404 로 죽는다.
EOF
[[ $NOTARIZE -eq 1 ]] || warn "공증을 건너뛴 결과물이다. 배포하지 말 것"

# GitHub 릴리스 본문 생성(릴리스 노트 + DMG/.mcpb sha256).
RELEASE_BODY="$BUNDLE_DIR/macos/release-body.md"
MCPB_SHA256="$(shasum -a 256 "$MCPB_PATH" | awk '{print $1}')"
{
  if [[ -f "$NOTES_FILE" ]]; then cat "$NOTES_FILE"; echo; fi
  echo "sha256($(basename "$DMG_PATH")): $SHA256"
  echo "sha256($(basename "$MCPB_PATH")): $MCPB_SHA256"
} > "$RELEASE_BODY"

# 공개 리포에 의도치 않은 로컬 태그가 올라가지 않도록 항상 단일 버전 태그만 지정해 푸시한다.
if [[ $IS_DIRTY -eq 1 ]]; then
  warn "커밋 안 된 변경이 섞인 결과물이다. 태그도 릴리스도 하지 말 것"
elif [[ $NOTARIZE -eq 0 ]]; then
  warn "--no-notarize 결과물이라 릴리스 명령을 출력하지 않는다"
else
  if ! git fetch -q origin main 2>/dev/null; then
    warn "origin/main 을 새로 못 받아왔다(네트워크·권한?). 아래 판단은 마지막으로 받아온 정보 기준이다"
  fi
  ORIGIN_MAIN="$(git rev-parse -q --verify origin/main || true)"
  HEAD_FULL="$(git rev-parse HEAD)"
  # HEAD 가 origin/main 의 조상인지 확인한다(옛 태그 재빌드 오탐 방지).
  if [[ -n "$ORIGIN_MAIN" ]] && ! git merge-base --is-ancestor "$HEAD_FULL" "$ORIGIN_MAIN"; then
    warn "빌드한 커밋($GIT_SHA)이 아직 origin/main 에 없다. 태그만 밀면 릴리스는 생기지만"
    warn "그 커밋이 브랜치 어디에도 없다 — 먼저 main 에 올리고 나서 태그를 밀 것."
    CUR_BRANCH="$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo HEAD)"
    if [[ "$CUR_BRANCH" == "main" ]]; then
      warn "  git push origin main"
    else
      warn "  지금 브랜치는 '$CUR_BRANCH' 다. main 에 머지한 뒤 밀 것:"
      warn "    git -C \"\$(git rev-parse --show-toplevel)\" checkout main && git merge --ff-only $GIT_SHA && git push origin main"
      warn "  (그냥 'git push origin main' 은 이 커밋이 없는 로컬 main 을 민다)"
    fi
  fi
  if ! git rev-parse -q --verify "refs/tags/$VERSION_TAG" >/dev/null; then
    cat <<EOF

  이 배포본을 릴리스하려면, 방금 빌드한 바로 그 커밋에 태그를 찍는다:

    git tag $VERSION_TAG $GIT_SHA
    git push origin $VERSION_TAG
    gh release create $VERSION_TAG "$DMG_PATH" "$UPDATER_TAR" "$UPDATER_SIG" "$LATEST_JSON" "$MCPB_PATH" --title "Kura $VERSION_TAG" --notes-file "$RELEASE_BODY"

  (여기부터 캐스크 갱신까지 한 번에 하려면 다음부터는 ./scripts/release.sh --publish)
EOF
  else
    cat <<EOF

  태그 $VERSION_TAG 는 이미 이 커밋($GIT_SHA)에 있다. 남은 단계:

    git push origin $VERSION_TAG
    gh release create $VERSION_TAG "$DMG_PATH" "$UPDATER_TAR" "$UPDATER_SIG" "$LATEST_JSON" "$MCPB_PATH" --title "Kura $VERSION_TAG" --notes-file "$RELEASE_BODY"

  (여기부터 캐스크 갱신까지 한 번에 하려면 다음부터는 ./scripts/release.sh --publish)
EOF
  fi
fi

# --resume-publish 용 산출물 매니페스트 저장(공증 완료된 깨끗한 arm64 빌드만).
if [[ $IS_DIRTY -eq 0 && $NOTARIZE -eq 1 && $UNIVERSAL -eq 0 ]]; then
  DP_PROFILE_SHA=""
  if [[ -n "$CRED_PROVISIONING_PROFILE_PATH" ]]; then
    DP_PROFILE_SHA="$(shasum -a 256 "$CRED_PROVISIONING_PROFILE_PATH" | awk '{print $1}')"
  fi
  {
    printf 'M_GIT=%q\n' "$(git rev-parse HEAD)"
    printf 'M_VERSION=%q\n' "$VERSION_CONF"
    printf 'M_DP_PROFILE_SHA=%q\n' "$DP_PROFILE_SHA"
    for pair in "DMG:$DMG_PATH" "TAR:$UPDATER_TAR" "SIG:$UPDATER_SIG" "LATEST:$LATEST_JSON" "MCPB:$MCPB_PATH" "BODY:$RELEASE_BODY"; do
      k="${pair%%:*}"; f="${pair#*:}"
      printf 'M_%s=%q\n' "$k" "$f"
      printf 'M_%s_SHA=%q\n' "$k" "$(shasum -a 256 "$f" | awk '{print $1}')"
    done
  } > "$MANIFEST_REL"
fi
