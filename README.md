<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="96" alt="Kura 아이콘" />
</p>

<h1 align="center">Kura</h1>

<p align="center">AI 에이전트 전용 Base 블록체인 지갑 — 결제는 사람이 통제합니다</p>

<p align="center">
  <a href="https://github.com/dinggi5/kura/actions/workflows/check.yml"><img src="https://img.shields.io/github/actions/workflow/status/dinggi5/kura/check.yml?branch=main&label=CI%20check&logo=github&labelColor=48484A&color=3182F6" alt="CI check" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki"><img src="https://img.shields.io/static/v1?label=Wiki&message=%EA%B3%B5%EC%8B%9D%20%EB%AC%B8%EC%84%9C&color=3182F6&labelColor=48484A" alt="Wiki 공식 문서" /></a>&nbsp;
  <a href="LICENSE"><img src="https://img.shields.io/static/v1?label=License&message=MIT&color=1D1D1F&labelColor=48484A" alt="MIT License" /></a>
</p>

<p align="center">
  <a href="https://github.com/dinggi5/kura/releases/latest"><img src=".github/readme/btn-download.svg" height="44" alt="받기 (macOS · Windows)" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki"><img src=".github/readme/btn-wiki.svg" height="44" alt="공식 위키" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki/Roadmap"><img src=".github/readme/btn-roadmap.svg" height="44" alt="로드맵 보기" /></a>
</p>

<p align="center">
  <sub>In English: <a href="README.en.md">README.en.md</a></sub>
</p>

<br />

### 한눈에 보기

<strong>Kura(쿠라)</strong>는 AI 에이전트 전용 Base 블록체인 지갑입니다. AI 에이전트가 Kura의 `x402` 결제 기능을 통해 USDC 등 스테이블코인을 지불하여 다양한 데이터를 호출할 수 있습니다.

개인키 보관과 결제 승인은 사용자 기기 안에서만 일어나며, 가입할 계정이나 중계 서버가 없습니다. 기본값은 돈이 나가기 전에 사람이 앱에서 비밀번호로 확인하는 방식이고, 자율 결제·AI 예산·격리 자동화 워커·온체인 개인 금고를 켜면 정한 한도 안에서만 안전하게 자동화할 수 있습니다.

<p align="center">
  <img src=".github/readme/hero-home.png" width="100%" alt="Kura v1.0 듀얼 홈 — 잔액, 명령 바, 자동화 워커, 최근 거래" />
</p>

<table>
  <thead>
    <tr>
      <th align="left" width="180" nowrap>항목</th>
      <th align="left">설명</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td nowrap><strong>지원 플랫폼</strong></td>
      <td><strong>macOS</strong> (Apple Silicon · Developer ID 서명·Apple 공증 · Homebrew / DMG) · <strong>Windows</strong> (10/11 x64 · 사용자별 NSIS 설치본)</td>
    </tr>
    <tr>
      <td nowrap><strong>결제 · 자산</strong></td>
      <td><strong>Base</strong> USDC (<code>x402</code> EIP-3009 가스리스 정산) · ETH · 등록 ERC-20 송금 · 온체인 개인 금고(<code>KuraVault</code>)</td>
    </tr>
    <tr>
      <td nowrap><strong>프로세스 분리</strong></td>
      <td>외부 HTTP와 AI·워커 통신은 <code>kura-mcp</code> · <code>kura-cli</code>(키 없음)가 맡고, 키 보관·한도·승인·서명은 지갑 앱에서만 수행합니다</td>
    </tr>
    <tr>
      <td nowrap><strong>AI · 자동화</strong></td>
      <td>Antigravity · Claude Code · Codex 원클릭 연결 · Claude 데스크톱(<code>.mcpb</code>) · 사용자 지정 에이전트 · 격리 워커 · 홈 명령 바(<code>⌘K</code> / <code>Ctrl+K</code>) · <code>kura</code> CLI</td>
    </tr>
    <tr>
      <td nowrap><strong>공식 위키</strong></td>
      <td><a href="https://github.com/dinggi5/kura/wiki/Architecture">아키텍처</a> · <a href="https://github.com/dinggi5/kura/wiki/x402-Payment-and-Settlement">x402 결제 · 정산</a> · <a href="https://github.com/dinggi5/kura/wiki/Security-Model">보안 모델</a> · <a href="https://github.com/dinggi5/kura/wiki/Roadmap">로드맵</a></td>
    </tr>
  </tbody>
</table>

<br />

### 작동 방식

1. AI 에이전트(또는 격리 자동화 워커)가 유료 API를 호출하면 판매 서버가 `402 Payment Required`로 결제 조건을 돌려줍니다.
2. 어댑터(`kura-mcp` · `kura-cli`)가 결제 조건을 지갑 앱으로 넘기면, 앱이 봉인·한도·위험 신호·온체인 상태를 검증한 뒤 승인 창을 띄웁니다(조건을 충족한 자율 결제만 자동 승인).
3. 사용자가 금액과 받는 주소를 확인하고 비밀번호를 입력하면 지갑 앱이 EIP-3009 서명을 만듭니다(5분 안에 승인하지 않으면 자동 거절).
4. 어댑터가 서명을 실어 원래 요청을 다시 보내고, 페이실리테이터가 가스비를 대납해 Base에 정산하면 결과 데이터를 돌려줍니다.

<p align="center">
  <img src=".github/readme/architecture.svg" width="100%" alt="Kura 시스템 아키텍처" />
</p>

> 구조와 정산 규칙 상세: [**시스템 아키텍처 (Wiki)**](https://github.com/dinggi5/kura/wiki/Architecture) · [**x402 결제 · 정산 (Wiki)**](https://github.com/dinggi5/kura/wiki/x402-Payment-and-Settlement)

<br />

### 주요 기능

- **`x402` 가스리스 결제**: 가입·API 키 없이 Base USDC로 유료 API를 건당 결제합니다. 오프라인 검증 카탈로그 7종, 유료 GET 응답 캐시, 분당 10건 빈도 제한과 리다이렉트 차단을 기본 제공합니다.
- **온체인 개인 금고 (`KuraVault`)**: 큰 자금은 비수탁 온체인 금고에 두고, 주기별 한도 안에서만 로컬 지갑으로 충전합니다. 콜드 지갑을 외부 소유자로 두어 오프라인 콜데이터로 관리할 수 있습니다.
- **격리 자동화 워커 · 홈 명령 바 (`⌘K` / `Ctrl+K`)**: 정해진 주기로 유료 데이터를 수집하는 독립 워커(`kura-worker`)를 지갑이 감독합니다. 홈 명령 바(`/run`, `/send`, `/lock`, `/pause`)로 바로 실행하며, 규칙 파일은 OS 보안 저장소 다이제스트로 변조를 차단합니다.
- **AI 예산 · 프로젝트 예산 · 무서버 검증**: 에이전트마다 총액·하루·자율 건당 한도를 서명한 위임장으로 제한하고, 정산된 결제마다 응답 SHA-256 조달 영수증을 남겨 [결제 검증 페이지](https://dinggi5.github.io/kura/verify/)에서 서버 없이 검증할 수 있습니다.
- **직접 송금 · 거래 내역 필터**: Base ETH, USDC, 등록 ERC-20 토큰(온체인 기호·소수점 검증)을 직접 보내고, 거래 내역을 일반·금고·기간별로 좁혀 CSV나 인쇄용 정산서로 내보냅니다.

<p align="center">
  <img src=".github/readme/hero-showcase.png" width="100%" alt="Kura v1.0 온체인 개인 금고(KuraVault)와 x402 결제 승인 팝오버" />
</p>

<br />

### 설치

**macOS (Apple Silicon · macOS 11 이상)**

```bash
brew install --cask dinggi5/tap/kura
```

Homebrew를 쓰지 않으면 [Releases](https://github.com/dinggi5/kura/releases/latest)에서 `Kura_<버전>_aarch64.dmg`를 받아 응용 프로그램 폴더로 옮기십시오. 서명·공증 확인 명령은 [SECURITY.md](SECURITY.md#배포본이-진짜인지-확인)에 있습니다.

**Windows (10/11 · x64)**

[Releases](https://github.com/dinggi5/kura/releases/latest)에서 `Kura_<버전>_x64-setup.exe`를 내려받아 설치하십시오. 현재 사용자 폴더(`%LOCALAPPDATA%\Kura`)에 들어가므로 관리자 권한이 필요 없습니다. 초기 설치본은 아직 코드 서명이 없어 SmartScreen 경고가 뜨므로 실행 전 [SECURITY.md](SECURITY.md#windows-설치본)의 PowerShell SHA-256 확인 절차를 먼저 거치십시오.

#### 시작하기

1. **비밀번호와 12단어 백업**: 처음 실행 시 8자 이상 비밀번호를 정하고 12개 복구 단어를 보관합니다. 지갑은 macOS `~/.kura`(이전 설치는 `~/.jigap`), Windows `%USERPROFILE%\.kura`에만 암호화 저장됩니다.
2. **AI 연결**: AI 연결 화면에서 **Antigravity · Claude Code · Codex**를 원클릭으로 연결하고, Claude 데스크톱(`.mcpb`) 확장이나 사용자 지정 에이전트(최대 32개)용 서명 키를 발급할 수 있습니다.
3. **USDC 입금**: Base 주소로 필요한 만큼만 USDC를 입금합니다. `x402` 결제는 ETH 없이 동작하며, 직접 송금이나 금고 작업에만 소량의 ETH가 필요합니다. 설정에서 Base Sepolia 테스트넷으로 먼저 연습할 수 있습니다.

#### 터미널 CLI · 삭제

- **CLI (`kura`)**: Homebrew로 설치하면 `kura`가 자동 연결됩니다(`kura status`, `kura balance`, `kura history`, `kura pay`, `kura fetch`, `kura services`). macOS DMG 직접 설치는 `/Applications/Kura.app/Contents/MacOS/kura-cli`를, Windows는 `%LOCALAPPDATA%\Kura\kura-cli.exe`를 실행합니다.
- **삭제**: 앱을 제거해도 지갑 데이터 폴더(`~/.kura` / `%USERPROFILE%\.kura`)는 보호를 위해 남습니다. 완전히 지우려면 **12단어 복구 문구를 확인하고 자금을 옮긴 뒤**, 앱과 연결된 AI 앱을 종료하고 데이터 폴더를 삭제하십시오.

<br />

### AI 연결 · MCP 도구

AI 연결 화면이 설치된 도구를 찾아 에이전트별 서명 키와 함께 등록합니다. 수동으로 연결하려면 `kura-mcp` 경로를 MCP 설정에 지정하십시오.

- **macOS**: `/Applications/Kura.app/Contents/MacOS/kura-mcp`
- **Windows**: `%LOCALAPPDATA%\Kura\kura-mcp.exe`

AI 에이전트가 호출할 수 있는 MCP 도구 7종입니다. 읽기 전용 도구는 자금을 움직이지 않습니다.

| 도구 | 하는 일 |
| :--- | :--- |
| `get_wallet_status` | 지갑 잠금 상태, 활성 네트워크 및 주소를 조회합니다 |
| `get_balances` | 현재 계정의 USDC 및 가스 잔액을 조회합니다 |
| `get_history` | 결제·송금·차단 내역을 조회합니다 |
| `list_services` | 현재 Base 네트워크의 검증된 `x402` 예시 서비스 목록을 오프라인으로 조회합니다 |
| `request_payment` | 지정 주소로 송금을 요청합니다(앱 승인 필요) |
| `x402_fetch` | 유료 API를 호출하고 402 응답 시 결제를 요청합니다(GET·POST JSON · 파일 저장 · `project` · `fresh`) |
| `lookup_agent` | 온체인 ERC-8004 에이전트 등록 정보를 조회합니다 |

<br />

### 핵심 보안 요약

<table>
  <thead>
    <tr>
      <th align="left" width="180" nowrap>방어 계층</th>
      <th align="left">핵심 장치</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td nowrap><strong>프로세스 · 키 분리</strong></td>
      <td><code>kura-mcp</code> · <code>kura-cli</code> · 격리 워커는 키와 비밀번호에 접근하지 못합니다. 개인키는 Argon2id + AES-256-GCM으로 암호화해 서명 시점에만 복호화 후 즉시 지웁니다(자율 세션 해제 중에만 메모리 보관)</td>
    </tr>
    <tr>
      <td nowrap><strong>봉인 · OS 보안 저장소</strong></td>
      <td>한도·허용 판매자·에이전트 등록부·워커 규칙을 계정 0 서명(<code>AnchorV2</code>)과 HMAC 체크포인트(<code>HEAD_V2</code>)로 묶어 macOS Data Protection Keychain / Windows Credential Manager에 고정합니다</td>
    </tr>
    <tr>
      <td nowrap><strong>한도 · 금고 · 안전장치</strong></td>
      <td>전역/자율 건당·일일 한도, 온체인 개인 금고 주기 한도, 긴급 잠금, 상시 안전장치 4종(연타·수취 주소 고정·유사 주소·외부 응답 오염 추적), 서명 전 온체인 시뮬레이션과 등록 토큰 기호·소수점 검증</td>
    </tr>
    <tr>
      <td nowrap><strong>배포 · 업데이트 무결성</strong></td>
      <td>macOS Developer ID 서명·Apple 공증, Windows SHA-256 검증 안내, 끌 수 없는 minisign 공개키 서명 검증 인앱 업데이트(자동 설치 금지 · 승인 대기 중 차단)</td>
    </tr>
  </tbody>
</table>

> 위협 모델과 남아 있는 한계: [**SECURITY.md**](SECURITY.md) · [**보안 모델 (Wiki)**](https://github.com/dinggi5/kura/wiki/Security-Model)

<br />

### 개발 및 검증

```bash
npm ci
npm run sidecars
npm run tauri dev

# 저장소 전체 검사 (문서 · 디자인 규칙 · tsc · 프런트/릴리스 테스트 · Rust clippy -D warnings · 전체 단위 테스트)
npm run check
```

> 소스 빌드 · 컨트랙트 테스트 · 배포: [**CONTRIBUTING.md**](CONTRIBUTING.md) · [**개발 · CI · 배포 (Wiki)**](https://github.com/dinggi5/kura/wiki/Build-and-Release) · [**로드맵 (Wiki)**](https://github.com/dinggi5/kura/wiki/Roadmap)

<br />

### 라이선스 및 정책

[MIT](LICENSE) · [보안 정책](SECURITY.md) · [개인정보 처리방침](https://dinggi5.github.io/kura/privacy/) · [Pretendard OFL 1.1](public/fonts/LICENSE-Pretendard.txt)

<br />

<p align="center">
  <a href="https://github.com/dinggi5/kura/releases/latest"><img src=".github/readme/btn-download.svg" height="44" alt="받기 (macOS · Windows)" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki"><img src=".github/readme/btn-wiki.svg" height="44" alt="공식 위키" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki/Roadmap"><img src=".github/readme/btn-roadmap.svg" height="44" alt="로드맵 보기" /></a>
</p>
