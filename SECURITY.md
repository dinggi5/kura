# 보안

Kura는 개인키를 다루는 지갑입니다. 취약점을 찾으셨다면 이슈로 올리기 전에 아래 경로로 먼저 알려 주십시오.

English below: [English](#english)

## 신고하는 법

저장소의 Security → Report a vulnerability로 비공개 신고를 해 주십시오. 저장소 주인만 볼 수 있습니다. 그게 어렵다면 `dinggi5@proton.me`로 메일을 보내 주십시오.

혼자 만드는 프로젝트라 바로 답하기는 어렵지만, 일주일 안에 답장하려고 합니다. 답이 없으면 한 번 더 보내 주십시오.

고쳐질 때까지는 자세한 내용을 공개하지 말아 주십시오. 고친 뒤에 원하시면 릴리스 노트에 이름을 적어 드립니다. 금전 보상은 없습니다.

## 지원 버전

보안 수정은 최신 릴리스에만 들어갑니다. 이전 버전은 따로 고치지 않습니다.

앱에서 새 버전을 확인할 수 있지만 설치는 직접 눌러야 합니다. 신규 설치에서는 설정 → 정보의 '시작할 때 확인'이 기본으로 꺼져 있으며(이전 설치는 기존 설정 유지), 설정에서 켜거나 수동으로 확인할 때만 GitHub에 요청합니다. 자동 확인을 쓰지 않는다면 [Releases](https://github.com/dinggi5/kura/releases)를 Watch 해 두십시오. Homebrew로 설치했어도 `brew upgrade`만으로는 Kura가 올라가지 않습니다. 앱이 스스로 업데이트하는 캐스크이므로 `brew upgrade --cask --greedy dinggi5/tap/kura`처럼 `--greedy`를 붙여야 합니다.

## 특히 알고 싶은 것

- 개인키나 복구 단어가 암호화된 파일(`~/.kura/wallet.enc`, 이전 설치는 `~/.jigap/wallet.enc`) 밖으로 새는 경로
- 비밀번호 없이 서명하거나 송금할 수 있는 경로
- MCP로 사람의 승인 없이 결제가 나가는 경로. 승인 창을 건너뛰거나 요청을 위조하는 경우
- 한도(전역 건당·하루 · 자율 건당·하루), 긴급 잠금, 허용 판매자 `(origin, pay_to)`·신뢰 주소, 자율 결제 조건(반복·금액/주소 변경·오염·IDN 도메인 재승인)을 우회하는 방법
- 승인 창이 실제와 다른 금액이나 주소를 보여 주게 만드는 방법
- AI 예산(위임장)이나 프로젝트 예산 밖의 결제를 통과시키는 방법, 다른 에이전트로 행세하는 방법
- 격리 자동화 워커 규칙(`worker_rules.json`)의 무결성 검증을 우회하거나, 무인 요청(`headless_auto_only`)으로 승인 창·자율 한도를 건너뛰는 방법
- 온체인 개인 금고(`KuraVault`)의 한도·소유자 검증·유사 주소 확인을 우회하거나 의도와 다른 콜데이터를 서명하게 만드는 방법
- 등록 ERC-20 토큰의 온체인 기호·소수점 검증을 속이거나 Windows 설치·AI 연결 경로에서 명령을 주입하는 방법
- 배포본의 서명, 공증, 업데이트 경로를 깨는 방법

## Kura가 막지 못하는 것

- 이미 뚫린 기기(macOS · Windows). 키로거나 화면 녹화, 임의 코드 실행이 가능한 상태라면 비밀번호를 입력하는 순간 막을 수 없습니다. 같은 계정 권한의 다른 프로그램이 로컬 파일이나 OS 보안 저장소(macOS 키체인 · Windows Credential Manager)를 변조하려는 시도는 계정 0 서명 기준값과 HMAC 체크포인트로 탐지하지만, 실행 중 프로세스 메모리 침해 자체는 로컬 지갑의 한계입니다.
- 비밀번호를 잊었는데 12단어도 없는 경우. 되살릴 방법이 있다면 남도 같은 방법을 쓸 수 있어, 일부러 복구 수단을 두지 않았습니다.
- 사용자가 승인한 결제. AI가 속아서 요청했더라도, 승인 창에서 금액과 주소를 보고 비밀번호를 넣는 것은 사람의 결정입니다.
- RPC 서버와 체인이 보는 것. 잔액 조회, 입금 찾기, 송금은 설정에서 고른 RPC 서버를 거칩니다. 입금 찾기는 앱이 켜져 있으면 창이 닫혀 있어도 돕니다. RPC 서버는 IP와 주소를 볼 수 있고, 거래는 공개 블록체인에 영구히 남습니다. 키가 내 맥에 있다고 해서 활동까지 비공개인 것은 아닙니다.
- 같은 사용자 권한으로 도는 다른 프로그램이 에이전트 키(`~/.kura/agents/`, 이전 설치는 `~/.jigap/agents/`)를 읽는 경우. 이 키는 지갑 키가 아니라 요청이 어느 에이전트에서 왔는지 가리는 용도입니다. 키를 가진 쪽도 그 에이전트의 AI 예산과 승인 규칙 밖으로는 결제할 수 없습니다.
- 다른 지갑, 거래소, x402 상대방의 문제.

## 온체인 빌더 코드(ERC-8021)

Kura가 직접 제출하는 온체인 트랜잭션(USDC · 등록 ERC-20 `transfer`, EOA 대상 ETH 송금, 온체인 개인 금고 `KuraVault` · `KuraVaultFactory` 실행 및 외부 소유자 콜데이터)의 calldata 끝에는 Base Builder Codes(ERC-8021 Schema 0) 공개 식별자(`bc_gdvtjrbf`, 29바이트 접미사)를 항상 붙입니다. 별도의 끄기 옵션은 두지 않습니다.

- 이 접미사에는 앱 공통 공개 코드만 담습니다. 지갑 주소, 기기, 계정, 거래 메모 같은 개인 식별 정보는 넣지 않습니다. 다만 체인을 보는 누구나 그 주소의 직접 송금을 Kura에서 보냈다는 사실은 확인할 수 있습니다.
- 서명 전 검증에서 Kura가 조립한 고정 29바이트 접미사만 통과시키며, 접미사가 빠지거나 임의 바이트·다른 빌더 코드가 섞인 calldata는 차단합니다.
- 오프체인 서명인 x402(EIP-3009) 인가에는 붙이지 않습니다. 컨트랙트 주소 대상 ETH 송금 차단(`CONTRACT_RECIPIENT`) 규칙도 그대로 유지합니다.

## 배포본이 진짜인지 확인

설치한 앱은 아래 명령으로 확인할 수 있습니다.

```bash
codesign --verify --deep --strict /Applications/Kura.app
codesign -dv --verbose=2 /Applications/Kura.app 2>&1 | grep -E "TeamIdentifier|Authority=Developer ID"
spctl -a -vv /Applications/Kura.app
```

첫 줄은 아무것도 출력하지 않고 끝나야 통과입니다. 서명 뒤에 바뀐 부분이 있는지는 이 줄이 검사합니다. 둘째 줄은 서명 정보를 출력하며, 팀 ID가 `74ZAMXKVXN`이어야 합니다. 셋째 줄은 `accepted`와 `source=Notarized Developer ID`가 나와야 합니다. 하나라도 다르면 쓰지 말고 알려 주십시오.

### Windows 설치본

Windows용 `Kura_<버전>_x64-setup.exe`는 1.0부터 함께 배포합니다. 아직 Windows 코드 서명 인증서가 없어서, 내려받아 처음 열면 SmartScreen이 'Windows의 PC 보호' 창을 띄우고 게시자를 '알 수 없는 게시자'로 표시합니다. 이 창만으로는 진짜 Kura와 가짜를 가릴 수 없으니, 실행하기 전에 PowerShell에서 해시를 확인해 주십시오.

```powershell
Get-FileHash .\Kura_1.0.0_x64-setup.exe -Algorithm SHA256
```

나온 값이 같은 버전의 [릴리스](https://github.com/dinggi5/kura/releases) 본문에 적힌 `sha256(Kura_…_x64-setup.exe)`와 같아야 합니다(대소문자는 상관없습니다). 같으면 '추가 정보' → '실행'으로 설치하고, 다르면 열지 말고 알려 주십시오. SmartScreen이나 백신을 끌 필요는 없습니다. 다만 Windows 11의 스마트 앱 컨트롤이 켜진 PC에서는 '실행' 선택지 없이 막힐 수 있습니다. Kura 때문에 이 기능을 끄는 것은 권하지 않습니다.

해시는 릴리스에 올라간 파일을 그대로 받았는지 확인하는 값입니다. 릴리스 페이지 자체가 바뀐 경우까지 막지는 못합니다. 설치한 뒤의 업데이트는 아래 서명 검사를 거칩니다.

Kura는 [GitHub Releases](https://github.com/dinggi5/kura/releases)와 Homebrew tap(`dinggi5/tap`)으로만 배포합니다. 다른 곳에서 받은 Kura는 제가 만든 것이 아닙니다.

## 업데이트

0.1.1부터 Kura는 스스로 업데이트합니다. 편한 대신, 지갑을 믿을 이유가 하나 더 늘어납니다. 업데이트 서명 키를 가진 사람은 이미 설치된 Kura에 아무 코드나 넣을 수 있고, 그 코드는 `~/.kura/wallet.enc`(이전 설치는 `~/.jigap/wallet.enc`)를 읽을 수 있습니다. Developer ID 인증서가 새면 제 이름으로 서명된 새 앱이 생기지만, 이 키가 새면 이미 믿고 쓰는 지갑이 표적이 됩니다. 그래서 이 키를 인증서만큼 무겁게 다룹니다.

다음 장치로 막아 두었습니다.

- 서명 검사는 끌 수 없습니다. 받은 파일은 앱에 들어 있는 공개키(minisign)로 검증되어야만 설치되며, 설정에도 코드에도 이를 건너뛰는 길은 없습니다.
- 몰래 설치되지 않습니다. 자동 확인을 켠 경우에도 자동으로 하는 일은 새 버전이 있는지 확인하는 데까지입니다. 내려받고 설치하는 작업은 사람이 버전과 바뀐 내용을 보고 버튼을 눌러야 시작됩니다.
- 화면(웹뷰)은 업데이터를 직접 부를 수 없습니다. 위 규칙을 지키는 앱 쪽 명령만 부를 수 있으므로, 화면 코드에 문제가 생겨도 규칙을 건너뛸 수 없습니다.
- 승인을 기다리는 결제가 있으면 설치하지 않습니다. 설치가 끝나면 앱이 다시 시작되는데, 그때 기다리던 요청이 응답 없이 끊기지 않게 하기 위해서입니다.
- 자동 확인은 신규 설치에서 기본으로 꺼져 있습니다(이전 설치는 기존 설정 유지). 설정 → 정보 → '시작할 때 확인'을 켜거나 수동으로 확인하지 않으면 GitHub로 나가는 통신이 없습니다.
- Windows 설치본은 GitHub Actions에서 서명 없이 만듭니다. 개발자 맥이 같은 커밋에서 나온 파일인지와 SHA-256을 확인한 뒤에만 업데이트 서명을 붙입니다. 이 확인은 파일이 도중에 바뀌지 않았다는 뜻일 뿐이라, Windows판은 GitHub의 빌드 환경까지 믿어야 합니다. 위 규칙은 macOS와 Windows에 똑같이 적용됩니다.
- 서명 키는 개발자 맥에 암호를 걸어 보관하고 CI에는 두지 않습니다. 배포 스크립트는 매번 산출물의 서명이 앱에 든 공개키와 짝이 맞는지 대조하고, 맞지 않으면 배포를 멈춥니다.

직접 확인하고 싶다면 릴리스의 `latest.json`에 든 서명과 `src-tauri/tauri.conf.json`의 `plugins.updater.pubkey`를 대조해 보십시오. 둘 다 공개되어 있습니다.

업데이트를 아예 쓰고 싶지 않다면 '시작할 때 확인'을 꺼 둔 채로 두고, 새 버전은 Releases에서 직접 받거나 `brew upgrade --cask --greedy dinggi5/tap/kura`로 설치하면 됩니다.

---

## English

Kura handles private keys. If you find a vulnerability, please report it privately before opening an issue.

### Reporting

Use Security → Report a vulnerability on this repository, or email `dinggi5@proton.me`. This is a one-person project, so I aim to reply within a week. If you don't hear back, please send it again. Please don't publish details until a fix ships. I'm happy to credit you in the release notes. There's no bug bounty.

Security fixes go into the latest release only. On fresh installs, automatic update checks are off by default (earlier installs keep their existing setting), and Kura contacts GitHub only when you turn on "Check at startup" in Settings → About or check manually. If you don't use automatic checks, watch [Releases](https://github.com/dinggi5/kura/releases). With Homebrew, plain `brew upgrade` skips Kura because the cask updates itself; use `brew upgrade --cask --greedy dinggi5/tap/kura`.

### What I most want to hear about

- The private key or recovery words leaving `~/.kura/wallet.enc` (or `~/.jigap/wallet.enc` on earlier installs)
- Signing or sending without the password
- A payment going out over MCP without a person approving it
- Getting around the limits (global & autopay per-tx/daily), the emergency lock, allowed `(origin, pay_to)` sellers or trusted addresses, or the autopay conditions (repeat, amount/recipient change, taint, or IDN domains always re-prompt)
- Making the approval window show a different amount or address from what gets signed
- Getting a payment past an AI budget (mandate) or project budget, or posing as a different agent
- Bypassing integrity pinning on isolated worker rules (`worker_rules.json`) or getting a headless worker request (`headless_auto_only`) past autopay bounds or into a human approval prompt
- Bypassing `KuraVault` on-chain vault limits, owner checks, or lookalike-address verification, or inducing malformed calldata signing
- Spoofing registered ERC-20 token metadata (`symbol` / `decimals`) or injecting commands via Windows install or AI client connection paths
- Breaking the signing, notarization, or update path of a release

### Out of scope

An already compromised machine (macOS or Windows — tampering with local files or the OS secure store such as macOS Keychain or Windows Credential Manager by another same-user process is detected via account-0 signed anchors and HMAC checkpoints, but keyloggers, screen capture, and live process memory compromise remain outside the local wallet boundary); a forgotten password with no 12-word backup (there's deliberately no recovery path); payments the user approved; another program running as the same user reading an agent key in `~/.kura/agents/` (or `~/.jigap/agents/` on earlier installs — those keys only say which agent sent a request and can't pay outside that agent's AI budget and approval rules); what the RPC server and the public chain can see; problems in other wallets, exchanges, or x402 counterparties.

### On-chain Builder Code (ERC-8021)

Every direct on-chain transaction submitted by Kura (USDC and registered ERC-20 `transfer`, ETH transfers to EOAs, and `KuraVault` / `KuraVaultFactory` transactions and external-owner calldata) appends Kura's public Base Builder Code (`bc_gdvtjrbf`, 29-byte ERC-8021 Schema 0 suffix) to calldata. There is no opt-out toggle.

- The suffix carries only the shared public app identifier and no personally identifying information such as wallet addresses, device details, accounts, or payment memos. Anyone inspecting the public chain can still tell that those direct transfers were sent from Kura.
- Pre-signing verification accepts only the exact 29-byte suffix assembled by Kura and fails closed on missing suffixes, foreign builder codes, or arbitrary trailing calldata.
- Off-chain x402 (EIP-3009) authorizations are not modified, and ETH transfers to contract recipients remain blocked (`CONTRACT_RECIPIENT`).

### Verify a build

Run the three commands in the Korean section above. The first should print nothing. The Team ID must be `74ZAMXKVXN`, and `spctl -a -vv` must report `accepted` with `source=Notarized Developer ID`.

#### Windows installer

The Windows installer (`Kura_<version>_x64-setup.exe`) ships from 1.0 and isn't code-signed yet, so SmartScreen shows "Windows protected your PC" with an unknown publisher. That screen can't tell a real Kura from a fake one, so check the hash before you run it:

```powershell
Get-FileHash .\Kura_1.0.0_x64-setup.exe -Algorithm SHA256
```

It must match the `sha256(Kura_…_x64-setup.exe)` line in that version's [release notes](https://github.com/dinggi5/kura/releases) (case doesn't matter). If it does, choose More info → Run anyway; if not, don't open it and let me know. You don't need to turn off SmartScreen or your antivirus. On PCs with Windows 11 Smart App Control turned on, the installer may be blocked with no Run anyway option; I don't recommend turning that feature off for Kura. The hash shows that you got the file that was uploaded; it can't protect you if the release page itself was altered.

Kura is distributed only through GitHub Releases and the `dinggi5/tap` Homebrew tap.

### Updates

Since 0.1.1 Kura updates itself, which makes the update signing key a second thing you have to trust: whoever holds it could push code into wallets that are already installed. So signature verification can't be turned off, and a download installs only if it verifies against the minisign public key built into the app. Nothing installs silently. Even with automatic checks enabled, only the check is automatic, and installing starts when a person reads the notes and presses the button. The webview has no updater permission. Installing is refused while a payment is waiting for approval. On fresh installs, Settings → About → Check at startup is off by default (earlier installs keep their existing setting), so Kura contacts GitHub only when you turn it on or check manually. If you don't use automatic checks, watch Releases and download new versions directly or run `brew upgrade --cask --greedy dinggi5/tap/kura`.

The Windows installer is built unsigned in GitHub Actions. The developer's Mac signs it for updates only after checking that it came from the same commit and that its SHA-256 matches. That shows the file wasn't swapped along the way, so on Windows you're also trusting GitHub's build environment. The rules above apply equally on macOS and Windows.

The signing key is kept on the developer's Mac under a passphrase and never goes into CI. The release script stops if an artifact's signature doesn't match the key built into the app. To check this yourself, compare the signature in the release's `latest.json` with `plugins.updater.pubkey` in `src-tauri/tauri.conf.json`. Both are public.
