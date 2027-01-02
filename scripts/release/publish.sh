# shellcheck shell=bash
# scripts/release.sh 가 순서대로 source 한다. 단독 실행하지 않는다.
# 8. 배포 (--publish) — 태그 → 릴리스 업로드 → 업로드본 재검증 → 캐스크 갱신.

# --- 8. 배포 (--publish) ---
# 서명·업데이터 키를 CI 시크릿에 올리지 않기 위해 로컬에서 수동 확인 후 멱등하게 실행한다.
if [[ $PUBLISH -eq 1 ]]; then
  step "배포"

  HEAD_FULL="$(git rev-parse HEAD)"
  git fetch -q origin main 2>/dev/null || warn "origin/main 을 새로 못 받아왔다 — 아래 판단은 마지막 정보 기준이다"
  ORIGIN_MAIN="$(git rev-parse -q --verify origin/main || true)"
  if [[ -z "$ORIGIN_MAIN" ]]; then
    die "origin/main 을 확인할 수 없어 배포를 멈춘다"
  elif ! git merge-base --is-ancestor "$HEAD_FULL" "$ORIGIN_MAIN"; then
    CUR_BRANCH="$(git rev-parse --abbrev-ref HEAD 2>/dev/null || echo HEAD)"
    die "빌드한 커밋($GIT_SHA)이 아직 origin/main 에 없다. 먼저 올릴 것:
     git -C \"\$(git rev-parse --show-toplevel)\" checkout main && git merge --ff-only $GIT_SHA && git push origin main
   (지금 브랜치: $CUR_BRANCH)"
  fi
  info "커밋 $GIT_SHA 는 origin/main 에 있다"

  CASK_VERSION_NOW="$(sed -n 's/^ *version "\(.*\)"$/\1/p' "$CASK_FILE" | head -1)"
  RELEASE_ASSETS=("$DMG_PATH" "$UPDATER_TAR" "$UPDATER_SIG" "$MCPB_PATH")
  ASSET_LABEL="DMG · tar · sig · .mcpb"
  PUBLISH_AGAIN="./scripts/release.sh --publish --replace-assets"
  if [[ -n "$WIN_EXE" ]]; then
    RELEASE_ASSETS+=("$WIN_EXE" "$WIN_SIG")
    ASSET_LABEL="$ASSET_LABEL · Windows 설치본 · sig"
    PUBLISH_AGAIN="$PUBLISH_AGAIN --windows"
  fi
  # 하나씩 올릴 때 latest.json 이 아직 없는 파일을 가리키지 않게 마지막에 둔다.
  RELEASE_ASSETS+=("$LATEST_JSON")
  ASSET_LABEL="$ASSET_LABEL · latest.json"

  cat <<EOF

  이제부터 되돌리기 어려운 단계다:

    태그      $VERSION_TAG → $GIT_SHA (원격에도 푸시)
    릴리스    gh release create $VERSION_TAG  ($ASSET_LABEL)
    캐스크    $CASK_FILE
              version $CASK_VERSION_NOW → $VERSION_CONF, sha256 → $SHA256
              tap 리포에 커밋·푸시

EOF
  if [[ $ASSUME_YES -eq 0 ]]; then
    printf '  계속하려면 yes 를 입력: '
    read -r REPLY_PUBLISH </dev/tty || die "확인 입력을 받지 못했다 (자동 실행이면 --yes)"
    [[ "$REPLY_PUBLISH" == "yes" ]] || die "배포를 취소했다. 산출물은 그대로 남아 있다"
  else
    warn "--yes: 확인 없이 진행한다"
  fi

  # 8-1. 태그
  if git rev-parse -q --verify "refs/tags/$VERSION_TAG" >/dev/null; then
    info "로컬 태그 $VERSION_TAG 이미 있음"
  else
    git tag "$VERSION_TAG" "$GIT_SHA" || die "태그를 못 만들었다"
    info "태그 $VERSION_TAG → $GIT_SHA"
  fi
  # 원격 태그가 다른 커밋을 가리키면 덮어쓰지 않고 중단한다(애노테이트 태그는 ^{} 커밋 SHA 기준).
  REMOTE_TAG_LINE="$(git ls-remote --tags origin "refs/tags/$VERSION_TAG" "refs/tags/$VERSION_TAG^{}" || die "원격 태그를 확인하지 못했다")"
  REMOTE_TAG_SHA="$(grep '\^{}$' <<<"$REMOTE_TAG_LINE" | awk 'NR==1{print $1}' || true)"
  [[ -n "$REMOTE_TAG_SHA" ]] || REMOTE_TAG_SHA="$(awk 'NR==1{print $1}' <<<"$REMOTE_TAG_LINE")"
  if [[ -n "$REMOTE_TAG_SHA" ]]; then
    [[ "$REMOTE_TAG_SHA" == "$HEAD_FULL" ]] || die \
      "원격 태그 $VERSION_TAG 가 다른 커밋($REMOTE_TAG_SHA)을 가리킨다. 덮어쓰지 않는다 — 버전을 올려서 새로 낼 것"
    info "원격 태그 $VERSION_TAG 이미 있음 (같은 커밋)"
  else
    git push origin "$VERSION_TAG" || die "태그 푸시 실패"
    info "태그 푸시됨"
  fi

  # 8-2. 릴리스
  if gh release view "$VERSION_TAG" --repo "$GH_REPO_SLUG" >/dev/null 2>&1; then
    warn "릴리스 $VERSION_TAG 가 이미 있다 — 빠진 자산만 올린다"
    # 초안·프리릴리스는 releases/latest 에서 제외되므로 캐스크 갱신 전에 차단한다.
    REL_STATE="$(gh release view "$VERSION_TAG" --repo "$GH_REPO_SLUG" --json isDraft,isPrerelease \
      --jq '[.isDraft, .isPrerelease] | @tsv' 2>/dev/null || true)"
    [[ -n "$REL_STATE" ]] || die "릴리스 $VERSION_TAG 의 상태(초안·프리릴리스)를 확인하지 못했다"
    [[ "$REL_STATE" != *true* ]] || die \
      "릴리스 $VERSION_TAG 가 초안이거나 프리릴리스다 (isDraft/isPrerelease = $REL_STATE).
     이대로 캐스크를 밀면 받는 사람에게 url 이 404 고, 기존 사용자는 업데이트를 못 받는다.
     GitHub 에서 정식 공개로 바꾸고 다시 돌릴 것:  gh release edit $VERSION_TAG --repo $GH_REPO_SLUG --draft=false --prerelease=false"
    if [[ $REPLACE_ASSETS -eq 1 ]]; then
      # --clobber 는 기존 자산을 삭제한 뒤 업로드하므로 파일별로 순차 처리·1회 재시도해 공백 구간을 줄인다.
      for a in "${RELEASE_ASSETS[@]}"; do
        n="$(basename "$a")"
        if ! gh release upload "$VERSION_TAG" "$a" --repo "$GH_REPO_SLUG" --clobber 2>/dev/null; then
          warn "$n 덮어쓰기 실패 — 한 번 더 시도한다"
          gh release upload "$VERSION_TAG" "$a" --repo "$GH_REPO_SLUG" --clobber || die \
            "$n 을 덮어쓰지 못했다. --clobber 는 지운 뒤 올리므로 **릴리스에 이 파일이 없을 수
     있다** — 지금 릴리스 페이지를 열어 확인하고, 없으면 이 명령으로 곧장 올릴 것:
       gh release upload $VERSION_TAG \"$a\" --repo $GH_REPO_SLUG --clobber"
        fi
        info "덮어씀: $n"
      done
    else
      HAVE_ASSETS="$(gh release view "$VERSION_TAG" --repo "$GH_REPO_SLUG" --json assets --jq '.assets[].name' 2>/dev/null || true)"
      for a in "${RELEASE_ASSETS[@]}"; do
        if grep -Fxq "$(basename "$a")" <<<"$HAVE_ASSETS"; then
          info "이미 있음: $(basename "$a")"
        else
          gh release upload "$VERSION_TAG" "$a" --repo "$GH_REPO_SLUG" || die "자산 업로드 실패: $a"
          info "업로드: $(basename "$a")"
        fi
      done
    fi
  else
    # --verify-tag 로 리포에 태그가 없을 때 기본 브랜치 HEAD 에 새 태그가 생성되는 것을 막는다.
    gh release create "$VERSION_TAG" "${RELEASE_ASSETS[@]}" --repo "$GH_REPO_SLUG" --verify-tag \
      --title "Kura $VERSION_TAG" --notes-file "$RELEASE_BODY" \
      || die "릴리스 생성 실패"
    info "릴리스 $VERSION_TAG 생성됨"
  fi

  # 8-3. 업로드본 재검증
  # 업로드된 자산을 모두 다시 내려받아 로컬 산출물과 바이트 단위로 대조한다.
  step "업로드본 재검증"
  DL_DIR="$(mktemp -d)"
  DMG_NAME="$(basename "$DMG_PATH")"
  MISMATCH=""
  for a in "${RELEASE_ASSETS[@]}"; do
    n="$(basename "$a")"
    gh release download "$VERSION_TAG" --repo "$GH_REPO_SLUG" -p "$n" -D "$DL_DIR" --clobber \
      || { rm -rf "$DL_DIR"; die "릴리스에서 $n 을 다시 받지 못했다"; }
    cmp -s "$DL_DIR/$n" "$a" || MISMATCH="$MISMATCH $n"
  done
  DL_SHA="$(shasum -a 256 "$DL_DIR/$DMG_NAME" | awk '{print $1}')"
  rm -rf "$DL_DIR"
  if [[ -n "$MISMATCH" ]]; then
    die "릴리스에 올라간 자산이 방금 만든 것과 다르다:$MISMATCH
     (DMG 업로드 $DL_SHA ≠ 빌드 $SHA256)
     캐스크는 건드리지 않았다. 둘 중 하나를 고를 것:
     (덮어쓰다 끊긴 것이고 산출물이 그대로면 ./scripts/release.sh --resume-publish --replace-assets 로 충분하다)
     ① 방금 빌드한 것으로 통일 — 아래로 다시 돌리면 자산을 덮어쓰고 그대로 진행한다:
        $PUBLISH_AGAIN
        (그냥 --publish 로 다시 돌리면 또 새로 빌드해서 또 여기서 막힌다 — 바이트가 매번 다르다)
     ② 이미 올라간 것을 그대로 둔다 — 이 스크립트로 캐스크를 갱신하지 말고,
        릴리스에서 받은 DMG 의 해시로 손수 갱신할 것"
  fi
  info "업로드된 자산 ${#RELEASE_ASSETS[@]}종이 로컬 산출물과 바이트 단위로 일치"

  # 덮어쓰다 끊긴 릴리스를 이어 가면 본문에 옛 빌드의 sha256 이 남는다. 받는 사람이 대조하는 값이므로 맞춘다.
  BODY_NOW="$(gh release view "$VERSION_TAG" --repo "$GH_REPO_SLUG" --json body --jq .body)" \
    || die "릴리스 본문을 읽지 못했다"
  BODY_STALE=0
  grep -Fq "$SHA256" <<<"$BODY_NOW" || BODY_STALE=1
  [[ -z "${WIN_SHA:-}" ]] || grep -Fq "$WIN_SHA" <<<"$BODY_NOW" || BODY_STALE=1
  [[ -z "${MCPB_SHA256:-}" ]] || grep -Fq "$MCPB_SHA256" <<<"$BODY_NOW" || BODY_STALE=1
  if [[ $BODY_STALE -eq 1 ]]; then
    gh release edit "$VERSION_TAG" --repo "$GH_REPO_SLUG" --notes-file "$RELEASE_BODY" || die \
      "릴리스 본문 갱신 실패 — 페이지의 sha256 이 옛 빌드 값으로 남아 있다. 손으로 고칠 것:
       gh release edit $VERSION_TAG --repo $GH_REPO_SLUG --notes-file \"$RELEASE_BODY\""
    info "릴리스 본문 sha256 갱신됨"
  fi

  # releases/latest/download/latest.json 의 버전 반영을 확인한다.
  # 한 번이라도 불일치 응답을 받으면 이후 네트워크 오류로 덮어쓰지 않고 mismatch 상태를 유지한다.
  LATEST_URL="https://github.com/$GH_REPO_SLUG/releases/latest/download/latest.json"
  ENDPOINT_STATE="unknown"
  LATEST_VER=""
  for attempt in 1 2 3 4 5; do
    LATEST_REMOTE="$(curl -fsSL "$LATEST_URL" || true)"
    if [[ -n "$LATEST_REMOTE" ]]; then
      LATEST_VER="$(python3 -c 'import json,sys;print(json.load(sys.stdin).get("version",""))' <<<"$LATEST_REMOTE" 2>/dev/null || true)"
      if [[ "$LATEST_VER" == "$VERSION_CONF" ]]; then ENDPOINT_STATE="ok"; break; fi
      ENDPOINT_STATE="mismatch"
    fi
    [[ $attempt -lt 5 ]] || break
    info "엔드포인트 반영 대기 중… ($attempt/5)"
    sleep 6
  done
  if [[ "$ENDPOINT_STATE" == "unknown" ]]; then
    warn "$LATEST_URL 을 못 읽었다 (네트워크?). 캐스크는 갱신하되 반드시 직접 확인할 것"
  elif [[ "$ENDPOINT_STATE" == "mismatch" ]]; then
    die "업데이트 엔드포인트가 '$LATEST_VER' 를 광고한다 (기대 $VERSION_CONF).
     이 주소는 최신 **정식** 릴리스만 가리킨다 — 이 릴리스가 초안·프리릴리스이거나, 더 높은
     버전의 릴리스가 이미 있다는 뜻이다. 캐스크는 건드리지 않았다."
  else
    info "업데이트 엔드포인트 확인: version $LATEST_VER"
  fi

  # 8-4. Homebrew 캐스크
  step "Homebrew 캐스크"
  TAP_PUSHED=0
  git -C "$TAP_DIR" pull --ff-only -q origin main || die "tap 을 최신으로 못 받았다: $TAP_DIR"
  [[ -z "$(git -C "$TAP_DIR" status --porcelain)" ]] || die "tap 에 변경이 생겼다: $TAP_DIR"

  # 캐스크 버전 역행을 방지한다.
  CASK_VERSION_NOW="$(sed -n 's/^ *version "\(.*\)"$/\1/p' "$CASK_FILE" | head -1)"
  if [[ -n "$CASK_VERSION_NOW" && "$CASK_VERSION_NOW" != "$VERSION_CONF" ]]; then
    LOWER="$(printf '%s\n%s\n' "$CASK_VERSION_NOW" "$VERSION_CONF" | sort -V | head -1)"
    [[ "$LOWER" == "$CASK_VERSION_NOW" ]] || die \
      "캐스크가 $CASK_VERSION_NOW 인데 이번 배포는 $VERSION_CONF 다 — 버전을 되돌리게 된다.
     의도한 롤백이면 캐스크를 손으로 고칠 것 ($CASK_FILE)"
  fi

  CASK_FILE="$CASK_FILE" CK_VERSION="$VERSION_CONF" CK_SHA="$SHA256" python3 - <<'PY' || die "캐스크를 고치지 못했다"
import os, pathlib, re, sys

path = pathlib.Path(os.environ["CASK_FILE"])
src = text = path.read_text()
version, sha = os.environ["CK_VERSION"], os.environ["CK_SHA"]

def one(pattern, repl, what):
    global text
    text, n = re.subn(pattern, repl, text, count=1, flags=re.M)
    if n != 1:
        sys.exit(f"캐스크에서 {what} 줄을 찾지 못했다: {path}")

one(r'^(\s*version\s+")[^"]*(")$', lambda m: m.group(1) + version + m.group(2), "version")
one(r'^(\s*sha256\s+")[^"]*(")$', lambda m: m.group(1) + sha + m.group(2), "sha256")

# 인앱 업데이터는 0.1.1에 도입되었고, Homebrew 캐스크의 auto_updates true 는 0.1.2부터 적용한다.
def parse(v):
    return tuple(int(x) for x in re.findall(r"\d+", v)[:3])

has_auto = re.search(r'^\s*auto_updates\s+true\s*$', text, re.M) is not None
if parse(version) <= (0, 1, 1):
    if has_auto:
        sys.exit("이 버전 캐스크에는 auto_updates 가 있으면 안 된다 (0.1.2 부터)")
elif not has_auto:
    anchor = re.search(r'^(\s*)depends_on macos:.*$', text, re.M)
    if not anchor:
        sys.exit("auto_updates 를 넣을 자리(depends_on macos:)를 못 찾았다")
    indent = anchor.group(1)
    block = (
        f"\n\n{indent}# 앱이 스스로 업데이트한다(0.1.2~). 이게 있어야 brew 가 Kura 를 건드리지 않고,\n"
        f"{indent}# 그래야 위 uninstall launchctl: 이 안 돌아서 자동 시작 설정이 안 지워진다.\n"
        f"{indent}# 새로 설치하는 사람은 캐스크로 받으므로 version·sha256 은 계속 갱신한다.\n"
        f"{indent}auto_updates true"
    )
    text = text[:anchor.end()] + block + text[anchor.end():]
    print("  auto_updates true 추가됨")

if text == src:
    print("  캐스크에 바뀐 게 없다 (이미 이 버전)")
else:
    path.write_text(text)
PY

  if [[ -n "$(git -C "$TAP_DIR" status --porcelain)" ]]; then
    git -C "$TAP_DIR" diff -- Casks/kura.rb | sed 's/^/  /'
    # 경로 대신 토큰 이름으로 호출해 tap 의 수정된 캐스크 파일을 감사한다.
    brew audit --cask dinggi5/tap/kura 2>&1 | sed 's/^/  /' || die \
      "brew audit 가 캐스크를 거부했다. tap 은 아직 안 밀었다:  git -C \"$TAP_DIR\" checkout Casks/kura.rb"
    git -C "$TAP_DIR" add Casks/kura.rb || die "tap add 실패"
    git -C "$TAP_DIR" commit -q -m "kura $VERSION_CONF" || die "tap 커밋 실패"
    git -C "$TAP_DIR" push -q origin main || die "tap 푸시 실패 (커밋은 로컬에 남아 있다: $TAP_DIR)"
    TAP_PUSHED=1
    info "캐스크 $VERSION_CONF 푸시됨 ($TAP_DIR)"
  else
    info "캐스크는 이미 $VERSION_CONF 다 — 커밋할 것 없음"
  fi

  # 이전 실행에서 커밋만 되고 푸시되지 못한 tap 커밋이 있으면 마저 푸시한다.
  git -C "$TAP_DIR" fetch -q origin main 2>/dev/null || warn "tap 원격을 새로 못 받아왔다"
  TAP_AHEAD_END="$(git -C "$TAP_DIR" rev-list --count origin/main..main 2>/dev/null || echo "?")"
  if [[ "$TAP_AHEAD_END" != "0" ]]; then
    git -C "$TAP_DIR" push -q origin main || die \
      "tap 에 안 밀린 커밋이 $TAP_AHEAD_END 개 남았는데 푸시하지 못했다: $TAP_DIR"
    TAP_PUSHED=1
    info "tap 의 안 밀린 커밋 $TAP_AHEAD_END 개를 밀었다"
  fi

  # 8-5. tap CI
  # 배포 자체는 이미 완료되었으므로 CI 실패나 조회 오류로 종료 코드를 0이 아닌 값으로 바꾸지 않는다.
  TAP_CI="안 봄 (캐스크에 밀 게 없었다)"
  if [[ $TAP_PUSHED -eq 1 ]]; then
    step "tap CI"
    TAP_HEAD="$(git -C "$TAP_DIR" rev-parse HEAD 2>/dev/null || true)"
    if [[ -z "$TAP_HEAD" ]]; then
      TAP_CI="확인 못 함 (tap HEAD 를 못 읽었다)"
      warn "$TAP_CI"
    else
      TAP_RUN=""
      for _ in $(seq 1 18); do
        TAP_RUN="$(gh run list --repo "$TAP_REPO_SLUG" --commit "$TAP_HEAD" --limit 1 \
          --json databaseId --jq '.[0].databaseId // empty' 2>/dev/null || true)"
        [[ -n "$TAP_RUN" ]] && break
        sleep 5
      done
      if [[ -z "$TAP_RUN" ]]; then
        TAP_CI="런을 못 찾음 — 손으로 볼 것: https://github.com/$TAP_REPO_SLUG/actions"
        warn "$TAP_CI"
      else
        info "런 $TAP_RUN 을 붙어서 본다 (Ctrl-C 로 빠져나와도 배포는 이미 끝났다)"
        if gh run watch "$TAP_RUN" --repo "$TAP_REPO_SLUG" --exit-status; then
          TAP_CI="초록"
          info "tap CI 통과"
        else
          # watch 실패가 네트워크·권한 문제일 수 있으므로 GitHub 결론을 직접 조회해 판정한다.
          TAP_URL="https://github.com/$TAP_REPO_SLUG/actions/runs/$TAP_RUN"
          TAP_CONCL="$(gh run view "$TAP_RUN" --repo "$TAP_REPO_SLUG" \
            --json status,conclusion --jq '"\(.status)/\(.conclusion)"' 2>/dev/null || true)"
          case "$TAP_CONCL" in
            completed/success)
              TAP_CI="초록 (watch 는 끊겼지만 런은 성공)"
              info "$TAP_CI" ;;
            completed/*)
              TAP_CI="🔴 ${TAP_CONCL#completed/} — $TAP_URL"
              warn "tap CI 가 실패했다. 캐스크는 이미 밀렸다 — 위 런을 열어 볼 것" ;;
            *)
              TAP_CI="확인 못 함 (${TAP_CONCL:-조회 실패}) — $TAP_URL"
              warn "tap CI 결과를 확인하지 못했다: $TAP_URL" ;;
          esac
        fi
      fi
    fi
  fi

  step "배포 완료"
  cat <<EOF
  릴리스   https://github.com/$GH_REPO_SLUG/releases/tag/$VERSION_TAG
  캐스크   brew upgrade --cask kura   (새로 깔 사람은 brew install --cask dinggi5/tap/kura)
  tap CI   $TAP_CI

  다음 단계: MCP 공식 레지스트리에 이 버전을 발행할 것
    ./scripts/publish-registry.sh    (server.json 갱신분은 커밋)

  남은 확인은 사람이 하는 게 낫다:
    - 릴리스 페이지에서 노트가 제대로 보이는지
    - 이미 깔린 앱에서 업데이트 카드가 이 버전을 잡는지
EOF
fi
