# 개발하기

Kura를 소스에서 빌드하거나 고치려는 분을 위한 문서예요. 앱을 쓰기만 한다면 [README](README.md)로 충분해요.

English below: [English](#english)

## 소스에서 빌드

[Rust](https://rustup.rs)와 [Node.js](https://nodejs.org) 20.19 이상 또는 22.12 이상이 필요해요.

```bash
git clone https://github.com/dinggi5/kura.git
cd kura
git checkout v0.5.2   # Releases 의 최신 버전으로 바꾸세요
npm ci
```

버전은 [Releases](https://github.com/dinggi5/kura/releases/latest)에 나온 최신 버전을 넣으세요. 릴리스 태그는 배포한 앱을 빌드한 커밋에 찍혀 있어서, 배포된 앱과 같은 소스를 받을 수 있어요. 개발 중인 최신 코드를 보려면 이 줄을 빼세요. `npm ci`는 `package-lock.json`에 적힌 버전 그대로 설치해요.

개발 모드로 실행하려면:

```bash
npm run tauri dev
```

앱으로 빌드해서 설치하려면:

```bash
npm run tauri build -- --bundles app --no-sign
ditto src-tauri/target/release/bundle/macos/Kura.app /Applications/Kura.app
open /Applications/Kura.app
```

## MCP를 붙여서 개발하기

저장소 루트의 [`.mcp.json`](.mcp.json)이 [`mcpb/server/kura-mcp`](mcpb/server/kura-mcp)를 가리켜요. 이 폴더에서 `claude`를 실행하면 처음에 이 서버를 쓸지 묻는데, 승인하면 붙어요. 이 파일은 설치된 Kura.app의 서명을 확인하고 그 안의 MCP 서버를 실행하는 런처라서, 앱만 설치돼 있으면 빌드 없이 바로 쓸 수 있어요. 배포되는 확장도 같은 파일을 써요.

`kura-mcp` 소스를 고치는 중이라면 설치된 앱에는 그 변경이 없어요. 그동안은 `.mcp.json`을 이렇게 바꿔 쓰세요.

```json
{ "mcpServers": { "kura": { "command": "cargo", "args": ["run", "--quiet", "--manifest-path", "./kura-mcp/Cargo.toml"] } } }
```

`target/`이 비어 있으면 첫 빌드가 30초를 넘겨서 AI 앱이 연결을 포기할 수 있어요. 먼저 `cargo build`를 한 번 돌리고 AI 앱을 다시 켜세요. MCP 도구를 고친 뒤에도 AI 앱을 다시 켜야 반영돼요.

## CLI를 소스에서 돌리기

```bash
cargo run --manifest-path ./kura-mcp/Cargo.toml --bin kura -- status
cargo run --manifest-path ./kura-mcp/Cargo.toml --bin kura -- balance
cargo run --manifest-path ./kura-mcp/Cargo.toml --bin kura -- history --limit 10
cargo run --manifest-path ./kura-mcp/Cargo.toml --bin kura -- pay <주소> <금액> --token usdc
cargo run --manifest-path ./kura-mcp/Cargo.toml --bin kura -- fetch <URL>
```

## 테스트

```bash
(cd src-tauri && cargo test)
(cd kura-mcp && cargo test)
npx tsc --noEmit && npx vite build
```

순서대로 지갑 코어(암호화, 한도, 송금), MCP와 CLI, 화면이에요.

## 구조

Rust 코어(`src-tauri`)가 지갑의 일을 하고, MCP 서버와 CLI(`kura-mcp`)는 그 코어를 부르는 어댑터예요. 키로 서명할 수 있는 건 앱 프로세스뿐이에요. MCP나 CLI 쪽에 문제가 생겨도 키에는 닿지 못하게 하려는 거예요.

| | |
|---|---|
| 앱 | Tauri (Rust와 웹 화면) |
| 화면 | React, Tailwind CSS, Framer Motion, Lucide, Pretendard |
| 체인 | Base, Arc, alloy-rs |
| 결제 | x402, EIP-3009 서명. Base는 페이실리테이터가 정산하고 Arc는 지갑이 직접 올려요 |
| AI 연결 | MCP 서버 (rmcp) |

MCP 도구 설명은 영어로만 둬요. 읽는 쪽이 모델이고, 도구 설명이 컴파일할 때 정해지는 상수라 실행 중에 언어를 바꿀 수 없어요.

## 배포

서명하고 공증한 DMG를 만드는 방법은 [docs/RELEASE.md](docs/RELEASE.md)에 있어요. Apple Developer 계정과 처음 한 번의 설정이 필요하고, 그다음부터는 `./scripts/release.sh` 한 줄이에요.

---

## English

This is for building or changing Kura from source. If you only want to use the app, the [README](README.en.md) is all you need.

### Build from source

You need [Rust](https://rustup.rs) and [Node.js](https://nodejs.org) 20.19+ or 22.12+.

```bash
git clone https://github.com/dinggi5/kura.git
cd kura
git checkout v0.5.2   # replace with the latest version on Releases
npm ci
```

Use the latest version shown on [Releases](https://github.com/dinggi5/kura/releases/latest). Release tags sit on the commit each release was built from, so you get the same source as the released app. Leave the line out for the latest development code. `npm ci` installs exactly the versions in `package-lock.json`.

Run in development mode with `npm run tauri dev`, or build and install the app:

```bash
npm run tauri build -- --bundles app --no-sign
ditto src-tauri/target/release/bundle/macos/Kura.app /Applications/Kura.app
open /Applications/Kura.app
```

### Working with MCP

The repo's [`.mcp.json`](.mcp.json) points at [`mcpb/server/kura-mcp`](mcpb/server/kura-mcp). Run `claude` in this folder and approve the server when asked. That file is a launcher that checks the installed Kura.app's signature and runs the MCP server inside it, so with the app installed it works without a build. The released extension uses the same file.

If you're changing `kura-mcp` itself, the installed app doesn't have your changes. Use this `.mcp.json` while you work:

```json
{ "mcpServers": { "kura": { "command": "cargo", "args": ["run", "--quiet", "--manifest-path", "./kura-mcp/Cargo.toml"] } } }
```

With an empty `target/`, the first build can take over 30 seconds and the AI app may give up on the connection. Run `cargo build` once first, then restart the AI app. Changes to MCP tools also need an AI app restart.

### CLI from source

Same commands as above: `cargo run --manifest-path ./kura-mcp/Cargo.toml --bin kura -- <status|balance|history|pay|fetch>`.

### Tests

```bash
(cd src-tauri && cargo test)
(cd kura-mcp && cargo test)
npx tsc --noEmit && npx vite build
```

These cover the wallet core (encryption, limits, transfers), the MCP and CLI adapters, and the frontend.

### Structure

The Rust core in `src-tauri` does the wallet's work, and the MCP server and CLI in `kura-mcp` are adapters that call it. Only the app process can sign with the key, so a problem on the MCP or CLI side can't reach it.

Stack: Tauri, React with Tailwind CSS, Framer Motion, Lucide and Pretendard, alloy-rs for Base and Arc, x402 with EIP-3009 signatures (a facilitator settles on Base; the wallet puts them on-chain on Arc), and an MCP server built on rmcp. MCP tool descriptions are English-only because a model reads them and they're compile-time constants.

### Releases

Building a signed, notarized DMG is described in [docs/RELEASE.md](docs/RELEASE.md), in Korean. It needs an Apple Developer account and a one-time setup; after that it's `./scripts/release.sh`.
