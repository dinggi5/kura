<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="96" alt="Kura 아이콘" />
</p>

<h1 align="center">Kura</h1>

<p align="center">AI 에이전트가 쓰는 로컬 Base 지갑 — 결제는 사람이 승인합니다</p>

<p align="center">
  <a href="https://github.com/dinggi5/kura/actions/workflows/check.yml"><img src="https://img.shields.io/github/actions/workflow/status/dinggi5/kura/check.yml?branch=main&label=CI%20check&logo=github&labelColor=48484A&color=3182F6" alt="CI check" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki"><img src="https://img.shields.io/static/v1?label=Wiki&message=%EA%B3%B5%EC%8B%9D%20%EB%AC%B8%EC%84%9C&color=3182F6&labelColor=48484A" alt="Wiki 공식 문서" /></a>&nbsp;
  <a href="LICENSE"><img src="https://img.shields.io/static/v1?label=License&message=MIT&color=1D1D1F&labelColor=48484A" alt="MIT License" /></a>
</p>

<p align="center">
  <a href="https://github.com/dinggi5/kura/releases/latest"><img src=".github/readme/btn-macos.svg" height="44" alt="macOS 받기" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki"><img src=".github/readme/btn-wiki.svg" height="44" alt="공식 위키" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki/Roadmap"><img src=".github/readme/btn-roadmap.svg" height="44" alt="로드맵 보기" /></a>
</p>

<p align="center">
  <sub>In English: <a href="README.en.md">README.en.md</a></sub>
</p>

<br />

### 한눈에 보기

Kura는 macOS에서 **AI 에이전트에게 유료 API 호출을 맡기면서도 지출과 개인키를 사람이 직접 통제**하는 비수탁 로컬 지갑입니다. AI가 `x402` 표준으로 유료 데이터를 요청하면 기본값으로 Kura가 결제 조건을 띄우고, 돈이 나가기 전에 사용자가 앱 창에서 비밀번호로 승인합니다(자율 결제를 직접 켠 경우 설정한 조건 안에서 자동 승인). 개인키는 사용자 Mac 밖으로 나가지 않으며, 가입할 서버나 계정도 없습니다.

<table>
  <thead>
    <tr>
      <th align="left" width="190" nowrap>항목</th>
      <th align="left">설명</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td nowrap><strong>지원 플랫폼</strong></td>
      <td>Apple Silicon Mac (macOS 11 이상 · Developer ID 서명 및 Apple 공증 · Homebrew Cask / DMG)</td>
    </tr>
    <tr>
      <td nowrap><strong>결제 네트워크</strong></td>
      <td><strong>Base</strong> USDC (<code>x402</code> · EIP-3009 서명 · 페이실리테이터 가스 대납)</td>
    </tr>
    <tr>
      <td nowrap><strong>프로세스 분리</strong></td>
      <td>외부 HTTP와 AI 통신은 <code>kura-mcp</code>(키 없음)가 맡고, 키 보관·한도 검사·승인·서명은 <code>Kura.app</code>에서만 수행합니다</td>
    </tr>
    <tr>
      <td nowrap><strong>자동화 · CLI</strong></td>
      <td>Antigravity · Claude Code · Codex · Cursor 원클릭 연결(에이전트별 서명 키) · Claude 데스크톱(<code>.mcpb</code>) · 사용자 지정 에이전트 · 터미널 <code>kura</code> CLI 동봉</td>
    </tr>
    <tr>
      <td nowrap><strong>공식 문서 · 위키</strong></td>
      <td><a href="https://github.com/dinggi5/kura/wiki/Architecture">아키텍처</a> · <a href="https://github.com/dinggi5/kura/wiki/x402-Payment-and-Settlement">x402 결제 · 정산</a> · <a href="https://github.com/dinggi5/kura/wiki/Security-Model">보안 모델</a> · <a href="https://github.com/dinggi5/kura/wiki/Roadmap">로드맵</a></td>
    </tr>
  </tbody>
</table>

<br />

### 작동 방식

1. AI 에이전트가 MCP 도구(`x402_fetch`)로 유료 API를 호출하면 판매 서버가 `402 Payment Required`로 결제 조건을 응답합니다.
2. 중계 프로세스(`kura-mcp`)가 결제 조건을 지갑에 전달하면 `Kura.app`이 한도와 잠금 상태를 확인한 뒤 메뉴바 승인 창을 띄웁니다.
3. 사용자가 금액과 받는 주소를 확인하고 비밀번호를 입력하면 `Kura.app`이 EIP-3009 결제 서명을 생성합니다(5분 안에 승인하지 않으면 자동 거절).
4. `kura-mcp`가 결제 서명을 실어 원래 요청을 다시 보내고, 페이실리테이터가 Base에 정산하면 결과 데이터를 AI에게 돌려줍니다.

서명은 사용자 Mac 안 `Kura.app`에서만 일어나며, AI 에이전트와 `kura-mcp`는 개인키와 비밀번호를 보지 못합니다.

<p align="center">
  <img src=".github/readme/architecture.svg" width="100%" alt="Kura 시스템 아키텍처" />
</p>

> 구조와 정산 규칙 상세: [**시스템 아키텍처 (Wiki)**](https://github.com/dinggi5/kura/wiki/Architecture) · [**x402 결제 · 정산 (Wiki)**](https://github.com/dinggi5/kura/wiki/x402-Payment-and-Settlement)

<br />

### 설치

```bash
brew install --cask dinggi5/tap/kura
```

Homebrew를 쓰지 않는다면 [Releases](https://github.com/dinggi5/kura/releases/latest)에서 `Kura_<버전>_aarch64.dmg`를 받아 연 뒤 Kura 앱을 응용 프로그램 폴더로 옮기면 됩니다. 배포본 서명·공증 확인 명령은 [SECURITY.md](SECURITY.md#배포본이-진짜인지-확인)에 있습니다.

1. **비밀번호와 12단어 백업**: 처음 실행 시 8자 이상 비밀번호를 정하고 BIP-39 복구 단어 12개를 보관합니다. 키는 암호화되어 `~/.kura/wallet.enc`에만 저장됩니다(이전 버전 설치는 기존 `~/.jigap` 경로를 그대로 유지합니다).
2. **AI 연결**: 둘러보기에서 설치된 Antigravity · Claude Code · Codex · Cursor를 한 번에 연결하고, Claude 데스크톱(`.mcpb`) 확장도 바로 설치할 수 있습니다.
3. **자금 채우기**: 받기 화면의 Base 주소로 필요한 만큼만 USDC를 입금합니다. Base의 `x402` 결제는 ETH 가스비 없이 동작하며, 직접 송금할 때만 소량의 ETH가 필요합니다. 먼저 연습하려면 설정에서 테스트넷(Base Sepolia)으로 전환하세요.

터미널에서도 앱에 동봉된 `kura` CLI로 같은 지갑을 조회·요청할 수 있습니다(`kura status`, `kura balance`, `kura history`, `kura pay`, `kura fetch`). Homebrew(`brew install --cask dinggi5/tap/kura`)로 설치했다면 `kura`가 자동으로 연결되어 바로 `kura status`를 실행할 수 있습니다. DMG로 직접 설치한 경우에만 아래 명령으로 심링크하면 됩니다.

```bash
sudo mkdir -p /usr/local/bin
sudo ln -sf /Applications/Kura.app/Contents/MacOS/kura-cli /usr/local/bin/kura
kura status
```

#### 삭제 · 데이터 지우기

앱만 삭제(`brew uninstall --cask dinggi5/tap/kura` 또는 응용 프로그램 폴더에서 휴지통으로 이동)해도 `~/.kura`(이전 버전 설치는 `~/.jigap`) 지갑 데이터는 안전하게 남습니다. 지갑 데이터까지 완전히 삭제하려면 **12단어 복구 문구가 손에 있는지 확인**하고 남은 자금을 옮긴 뒤, Kura와 연결된 AI 앱을 종료하고 자동 시작(`~/Library/LaunchAgents/Kura.plist`)을 해제한 다음 데이터 폴더(`rm -rf ~/.kura`, 이전 설치는 `rm -rf ~/.jigap`)를 삭제하세요. 12단어 없이 지갑 폴더를 지우면 자금을 되찾을 수 없습니다.

<br />

### AI 에이전트 연결

AI 연결 화면에서 설치된 앱을 찾아 원클릭으로 등록합니다. 등록할 때 에이전트마다 따로 서명 키를 만들어 결제 요청이 어느 에이전트에서 왔는지 앱이 확인합니다. 앱을 옮기거나 업데이트해 등록 경로가 어긋나면 다음 실행 때 스스로 고칩니다.

- **Antigravity**: `~/.gemini/config/mcp_config.json`에 `kura` 항목을 등록합니다.
- **Claude Code**:
  ```bash
  claude mcp add --scope user kura -e KURA_AGENT=claude-code -- /Applications/Kura.app/Contents/MacOS/kura-mcp
  ```
- **Codex**:
  ```bash
  codex mcp add kura --env KURA_AGENT=codex -- /Applications/Kura.app/Contents/MacOS/kura-mcp
  ```
- **Claude 데스크톱**: [Releases](https://github.com/dinggi5/kura/releases/latest)의 `kura-<버전>.mcpb`를 더블클릭하면 Claude가 확장 설치 확인 창을 띄우며, 승인하면 설치됩니다. AI 연결 화면에서 Claude 데스크톱용 서명 키를 함께 발급해 봉인할 수 있으며, 이 확장에는 별도의 Mach-O 바이너리가 없고 설치된 `Kura.app`의 Developer ID 서명을 검증한 뒤 내부 `kura-mcp`를 실행하는 셸 런처만 담겨 있습니다.
- **Cursor**: `~/.cursor/mcp.json`에 `kura` 항목을 등록합니다.
- **사용자 지정 에이전트** (`custom-<slug>`): AI 연결 화면에서 원하는 이름으로 서명 키를 발급하고 안내된 `KURA_AGENT` 환경변수와 함께 MCP 앱에 등록합니다(최대 32개).
- **기타 MCP 앱**:
  ```json
  {
    "mcpServers": {
      "kura": {
        "command": "/Applications/Kura.app/Contents/MacOS/kura-mcp"
      }
    }
  }
  ```

수동으로 `KURA_AGENT`를 붙일 때는 먼저 AI 연결 화면에서 해당 에이전트의 키를 만들어 두세요. 키 없이 연결한 앱도 결제는 할 수 있지만, AI 예산과 프로젝트 예산은 쓸 수 없습니다.

#### AI 예산 · 프로젝트 예산

- **AI 예산**: 에이전트마다 총액 · 하루 한도 · 자율 건당 한도 · 허용 판매자 · 기간을 정해 두면, 그 밖의 결제는 승인 창을 띄우지 않고 거절합니다. 계정 0 키로 서명해 설정 보호 기록에 묶으므로 파일을 지우거나 예전 판으로 되돌려도 통하지 않습니다. 자율 건당 한도를 정한 등록 에이전트는 세션 해제 상태에서 허용 `(origin, pay_to)` 판매자와 `min(전역, AI)` 건당·하루 소액 한도를 모두 만족할 때만 자동 승인하며, AI 예산이 하나라도 있으면 키 없이 들어온 결제는 승인 창으로 보냅니다.
- **프로젝트 예산**: 에이전트가 같은 `project` 이름을 붙인 결제를 승인 창에서 «프로젝트 전체»로 승인하면, 잠금이 풀려 있는 동안 같은 프로젝트 · 이미 승인한 판매자 · 남은 예산 안의 다음 결제는 자동으로 승인됩니다.
- **조달 영수증 · 무서버 검증**: 정산된 결제마다 응답 본문의 SHA-256을 담은 영수증을 에이전트 키로 서명해 내역에 남깁니다. 내역에서 **검증 링크**를 복사하거나 [결제 검증 페이지](https://dinggi5.github.io/kura/verify/)에 Base 거래 해시를 붙여 넣으면, 서버 없이 브라우저가 Base 정산 · AI 예산 서명 · 조달 영수증 · 응답 원본 SHA-256을 직접 확인합니다. 거래 내역은 범용 CSV와 인쇄용 정산서(HTML)로 내보낼 수 있습니다.

<br />

### Tools

AI 에이전트가 호출할 수 있는 MCP 도구 7종입니다. 읽기 전용 도구는 자금을 움직이지 않으며 별도 승인 없이 동작합니다.

| 도구 | 하는 일 |
| :--- | :--- |
| `get_wallet_status` | 지갑 잠금 상태, 활성 네트워크 및 주소를 조회합니다 |
| `get_balances` | 현재 계정의 USDC 및 가스 잔액을 조회합니다 |
| `get_history` | 결제·송금·차단 내역을 조회합니다 |
| `list_services` | 현재 Base 네트워크의 검증된 x402 예시 서비스 목록을 오프라인으로 조회합니다 |
| `request_payment` | 지정 주소로 송금을 요청합니다(앱 승인 필요) |
| `x402_fetch` | 유료 URL·API를 호출하고 402 응답 시 결제를 요청합니다(GET·POST JSON 및 이미지 등 파일 저장 지원, `project`로 프로젝트 묶기, `fresh`로 캐시 건너뛰기) |
| `lookup_agent` | 온체인 ERC-8004 에이전트 등록 정보를 조회합니다 |

판매자가 `Cache-Control: max-age`로 허락한 GET 응답은 최대 24시간 로컬에 보관해, 같은 요청을 다시 사면 결제 없이 돌려주고 아낀 금액을 내역 위에 보여 줍니다. 같은 판매자에게 1분에 10건을 넘는 결제는 반복 구매로 보고 막습니다.

예시로 [Exa](https://exa.ai/docs/reference/x402-guide) 검색이나 [AiSpace](https://x402.aispace.bot/) 이미지 생성 같은 Base `x402` 서비스를 가입·API 키 없이 건당 결제해 쓸 수 있습니다(이미지 결과는 `~/Downloads/Kura/`에 저장). 검증된 예시 목록은 `list_services` 또는 CLI의 `kura services`로 확인하며, 목록 항목은 예시일 뿐 자동 신뢰·자동 승인 대상이 아닙니다.

<br />

### 핵심 보안 요약

<table>
  <thead>
    <tr>
      <th align="left" width="190" nowrap>방어 계층</th>
      <th align="left">핵심 장치</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td nowrap><strong>프로세스 · 키 분리</strong></td>
      <td><code>kura-mcp</code> · <code>kura-cli</code>는 키와 비밀번호에 접근하지 못하며, 개인키는 Argon2id + AES-256-GCM으로 암호화합니다. 기본 모드에서는 서명 시점에만 복호화 후 즉시 지우고, 자율 결제 세션이 열려 있는 동안에는 복호화한 복구 문구를 앱 메모리에 보관합니다</td>
    </tr>
    <tr>
      <td nowrap><strong>한도 · 긴급 잠금</strong></td>
      <td>결제당(기본 5 USDC)·일일(기본 20 USDC) 한도 강제, 헤더 방패 버튼 즉시 송금 차단, 되돌려지거나 만료된 거래의 당일 한도 자동 복원</td>
    </tr>
    <tr>
      <td nowrap><strong>자율 결제 · 재요청 가드</strong></td>
      <td>기본값은 결제마다 비밀번호 승인입니다. 자율 결제를 켜고 세션을 잠금 해제하면 전역 건당·하루 자율 한도와 AI별 자율 건당 한도 중 작은 값 안에서 자동 승인합니다. x402 신뢰 단위는 정규화 origin과 수취 주소 결합 쌍이며 승인 창 체크박스(기본 꺼짐)로 명시 허용한 판매자만 추가됩니다. 10분 내 반복·금액 변경·수취 주소 변경·외부 응답 오염·국제화(Punycode) 도메인은 항상 사람 승인을 요구하며, 분당 10건 상한과 리다이렉트 차단을 유지합니다</td>
    </tr>
    <tr>
      <td nowrap><strong>배포 · 업데이트 무결성</strong></td>
      <td>Apple Developer ID 서명·공증 배포, 내장 minisign 공개키 서명 검증을 끌 수 없는 인앱 업데이트(자동 설치 금지 · 승인 대기 중 설치 차단)</td>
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

# 저장소 전체 검사 (문서 · 디자인 규칙 · tsc · Rust clippy -D warnings · 전체 단위 테스트)
npm run check
```

> 소스 빌드 · 배포 · 향후 계획: [**CONTRIBUTING.md**](CONTRIBUTING.md) · [**개발 · CI · 배포 (Wiki)**](https://github.com/dinggi5/kura/wiki/Build-and-Release) · [**로드맵 (Wiki)**](https://github.com/dinggi5/kura/wiki/Roadmap)

<br />

### 라이선스 및 정책

[MIT](LICENSE) · [보안 정책](SECURITY.md) · [개인정보 처리방침](https://dinggi5.github.io/kura/privacy/) · [Pretendard OFL 1.1](public/fonts/LICENSE-Pretendard.txt)

<br />

<p align="center">
  <a href="https://github.com/dinggi5/kura/releases/latest"><img src=".github/readme/btn-macos.svg" height="44" alt="macOS 받기" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki"><img src=".github/readme/btn-wiki.svg" height="44" alt="공식 위키" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki/Roadmap"><img src=".github/readme/btn-roadmap.svg" height="44" alt="로드맵 보기" /></a>
</p>
