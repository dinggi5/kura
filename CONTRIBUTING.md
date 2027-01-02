# 개발하기

Kura를 소스에서 빌드하거나 고치려는 분을 위한 문서입니다. 앱을 쓰기만 한다면 [README](README.md)로 충분합니다.

English below: [English](#english)

## 소스에서 빌드

[Rust](https://rustup.rs)와 [Node.js](https://nodejs.org) 20.19 이상 또는 22.12 이상이 필요합니다. Windows에서는 Visual Studio Build Tools(C++ 데스크톱 워크로드)와 WebView2 런타임이 함께 필요합니다.

```bash
git clone https://github.com/dinggi5/kura.git
cd kura
# 배포본 소스를 그대로 재현할 때만 릴리스 태그로 이동하십시오 (PR·개발 작업은 최신 main 사용)
git checkout v1.0.0   # Releases의 최신 버전으로 바꾸십시오
npm ci
```

배포된 앱과 같은 소스를 재현할 때는 [Releases](https://github.com/dinggi5/kura/releases/latest)에 나온 최신 버전을 넣으십시오. 릴리스 태그는 배포한 앱을 빌드한 커밋에 찍혀 있습니다. **PR이나 기능 개발을 할 때는 태그 checkout 없이 최신 `main` 브랜치를 사용하십시오**(최신 검사 스크립트 `npm run check`는 `main`에 있습니다). `npm ci`는 `package-lock.json`에 적힌 버전 그대로 설치합니다.

개발 모드로 실행하려면:

```bash
npm run tauri dev
```

앱으로 빌드해서 설치하려면(macOS):

```bash
npm run sidecars
npm run tauri build -- --bundles app --no-sign
ditto src-tauri/target/release/bundle/macos/Kura.app /Applications/Kura.app
open /Applications/Kura.app
```

Windows에서 NSIS 설치본을 로컬 빌드하려면:

```powershell
npm run sidecars
npm run tauri build -- --config src-tauri/tauri.windows.conf.json --bundles nsis
```

## MCP를 붙여서 개발하기

저장소 루트의 [`.mcp.json`](.mcp.json)이 [`mcpb/server/kura-mcp`](mcpb/server/kura-mcp)를 가리킵니다. 이 폴더에서 `claude`를 실행하면 처음에 이 서버를 쓸지 묻는데, 승인하면 연결됩니다. 이 파일은 설치된 `Kura.app`의 Apple Developer ID 서명을 확인하고 그 안의 MCP 서버를 실행하는 런처이므로, **공식 서명된 배포본 `Kura.app`** 이 설치되어 있을 때만 빌드 없이 바로 쓸 수 있습니다. 위에서 `--no-sign`으로 직접 빌드한 앱은 Developer ID 서명이 없어 이 런처를 통과하지 못합니다.

`--no-sign` 빌드 앱과 함께 개발하거나 `kura-mcp` 소스를 고치는 중이라면 `.mcp.json`을 아래처럼 바꿔 쓰십시오.

```json
{ "mcpServers": { "kura": { "command": "cargo", "args": ["run", "--quiet", "--manifest-path", "./kura-mcp/Cargo.toml"] } } }
```

`target/`이 비어 있으면 첫 빌드가 30초를 넘겨 AI 앱이 연결을 포기할 수 있습니다. 먼저 `cargo build`를 한 번 돌리고 AI 앱을 다시 켜십시오. MCP 도구를 고친 뒤에도 AI 앱을 다시 켜야 반영됩니다.

## CLI를 소스에서 돌리기

```bash
cargo run --manifest-path ./kura-mcp/Cargo.toml --bin kura -- status
cargo run --manifest-path ./kura-mcp/Cargo.toml --bin kura -- balance
cargo run --manifest-path ./kura-mcp/Cargo.toml --bin kura -- history --limit 10
cargo run --manifest-path ./kura-mcp/Cargo.toml --bin kura -- pay <주소> <금액> --token usdc
cargo run --manifest-path ./kura-mcp/Cargo.toml --bin kura -- fetch <URL>
```

## 테스트 및 전체 검사

PR 전에 아래 한 줄 검사를 통과시켜 주십시오. PR에서도 같은 검사가 자동으로 실행됩니다.

```bash
npm run check
```

핵심 문서 링크·앵커·마크다운, 디자인 규칙, 프런트엔드 빌드(`tsc` · `vite build`), 무서버 검증기·온체인 금고·명령 바·내역 필터·릴리스 파이프라인 단위 테스트, 사이드카·`.mcpb` 패키징, `kura-shared`·`kura-mcp`·`src-tauri`의 `clippy --locked -D warnings` 및 전체 단위 테스트를 한 번에 확인합니다. CI는 macOS·Windows·Foundry 컨트랙트 3종을 병렬 실행합니다. 결제 코어(서명·한도·송금·금고·워커·정산)를 고쳤다면 PR 설명 첫 줄에 **«결제 코어 변경»** 이라고 적어 주십시오. 시드·비밀번호·키 파일은 절대 커밋하지 마십시오.

`contracts/`의 Solidity 컨트랙트를 수정했다면 Foundry 테스트도 함께 확인하십시오:

```bash
cd contracts && forge test
```

개별 실행이 필요하면(신규 체크아웃에서는 `src-tauri` 테스트 전 `npm run sidecars`가 먼저 필요합니다):

```bash
npm run sidecars
(cd packages/kura-shared && cargo test --locked)
(cd src-tauri && cargo test --locked)
(cd kura-mcp && cargo test --locked)
npx tsc --noEmit && npx vite build
```

순서대로 공유 정책, 지갑 코어(암호화, 한도, 송금), MCP와 CLI, 화면입니다. 상세 구조는 [공식 위키](https://github.com/dinggi5/kura/wiki/Architecture)를 참고해 주십시오.

## 구조

Rust 코어(`src-tauri`)가 지갑의 일을 하고, MCP 서버와 CLI(`kura-mcp`)는 그 코어를 부르는 어댑터입니다. 키로 서명할 수 있는 것은 앱 프로세스뿐입니다. MCP나 CLI 쪽에 문제가 생겨도 키에는 닿지 못하게 하기 위해서입니다.

| | |
|---|---|
| 앱 | Tauri 2 (Rust와 웹 화면 · macOS / Windows) |
| 화면 | React, Tailwind CSS, Framer Motion, Lucide, Pretendard |
| 체인 · 금고 | Base, alloy-rs, Solidity / Foundry (`KuraVault`) |
| 결제 · 자동화 | x402 EIP-3009 (페이실리테이터 정산), 격리 워커(`kura-worker`) |
| AI 연결 | MCP 서버 (rmcp) · `kura` CLI |

MCP 도구 설명은 영어로만 둡니다. 읽는 쪽이 모델이고, 도구 설명이 컴파일할 때 정해지는 상수라 실행 중에 언어를 바꿀 수 없습니다.

## 배포

macOS 서명·공증 DMG 및 Windows NSIS 통합 배포 절차는 [docs/RELEASE.md](docs/RELEASE.md)에 있습니다. Apple Developer 계정과 처음 한 번의 설정이 필요하고, 그다음부터는 `./scripts/release.sh`로 진행합니다.

---

## English

This is for building or changing Kura from source. If you only want to use the app, the [README](README.en.md) is all you need.

### Build from source

You need [Rust](https://rustup.rs) and [Node.js](https://nodejs.org) 20.19+ or 22.12+. On Windows, you also need Visual Studio Build Tools (C++ desktop workload) and WebView2.

```bash
git clone https://github.com/dinggi5/kura.git
cd kura
# Only check out a release tag to reproduce a published build; use `main` for PRs and `npm run check`
git checkout v1.0.0   # replace with the latest version on Releases
npm ci
```

Use the latest version shown on [Releases](https://github.com/dinggi5/kura/releases/latest) to reproduce a published build. Release tags sit on the commit each release was built from, so you get the same source as the released app. For development or PRs, stay on `main` (which includes `npm run check`). `npm ci` installs exactly the versions in `package-lock.json`.

Run in development mode with `npm run tauri dev`, or build the app:

```bash
# macOS
npm run sidecars
npm run tauri build -- --bundles app --no-sign
ditto src-tauri/target/release/bundle/macos/Kura.app /Applications/Kura.app
open /Applications/Kura.app
```

```powershell
# Windows (NSIS installer)
npm run sidecars
npm run tauri build -- --config src-tauri/tauri.windows.conf.json --bundles nsis
```

### Working with MCP

The repo's [`.mcp.json`](.mcp.json) points at [`mcpb/server/kura-mcp`](mcpb/server/kura-mcp). Run `claude` in this folder and approve the server when asked. That launcher verifies the Apple Developer ID signature of the installed `Kura.app` before running the embedded MCP server, so it only works with an **officially signed release of `Kura.app`** — an unsigned `--no-sign` local build will not pass its signature check.

When developing against a `--no-sign` build or editing `kura-mcp` itself, point `.mcp.json` at Cargo instead:

```json
{ "mcpServers": { "kura": { "command": "cargo", "args": ["run", "--quiet", "--manifest-path", "./kura-mcp/Cargo.toml"] } } }
```

With an empty `target/`, the first build can take over 30 seconds and the AI app may give up on the connection. Run `cargo build` once first, then restart the AI app. Changes to MCP tools also need an AI app restart.

### CLI from source

Same commands as above: `cargo run --manifest-path ./kura-mcp/Cargo.toml --bin kura -- <status|balance|history|pay|fetch>`.

### Tests & Checks

Run the full repository check before opening a PR (the same command runs in CI):

```bash
npm run check
```

This runs document link/anchor/Markdown checks, design-system lint, `npm run build` (`tsc` + `vite build`), unit tests (serverless verifier, vault core, command bar, history filters, release pipeline), sidecar and `.mcpb` packaging, and `cargo clippy --locked --all-targets -- -D warnings` plus all unit tests for `kura-shared`, `kura-mcp`, and `src-tauri`. CI runs macOS, Windows, and Foundry contract checks in parallel. If your PR modifies the payment core (signing, limits, transfers, vault, worker, or settlement), note **«결제 코어 변경»** (or **Payment core change**) on the first line of the PR description. Never commit seeds, passwords, or key files. When changing `contracts/`, also run `cd contracts && forge test`. For individual commands (run `npm run sidecars` first on a fresh checkout):

```bash
npm run sidecars
(cd packages/kura-shared && cargo test --locked)
(cd src-tauri && cargo test --locked)
(cd kura-mcp && cargo test --locked)
npx tsc --noEmit && npx vite build
```

These cover the shared policy crate, the wallet core (encryption, limits, transfers), the MCP and CLI adapters, and the frontend. See the [Official Wiki](https://github.com/dinggi5/kura/wiki/Architecture) for detailed architecture docs.

### Structure

The Rust core in `src-tauri` does the wallet's work, and the MCP server and CLI in `kura-mcp` are adapters that call it. Only the app process can sign with the key, so a problem on the MCP or CLI side can't reach it.

Stack: Tauri 2 (macOS & Windows), React with Tailwind CSS, Framer Motion, Lucide and Pretendard, alloy-rs and Foundry (`KuraVault`) for Base, x402 with EIP-3009 signatures (settled by a facilitator), isolated worker (`kura-worker`), and an MCP server built on rmcp. MCP tool descriptions are English-only because a model reads them and they're compile-time constants.

### Releases

Building signed, notarized macOS DMGs and packaging Windows NSIS installers is described in [docs/RELEASE.md](docs/RELEASE.md), in Korean. It needs an Apple Developer account and a one-time setup; after that it's `./scripts/release.sh`.
