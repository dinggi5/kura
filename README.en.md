<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="96" alt="Kura icon" />
</p>

<h1 align="center">Kura</h1>

<p align="center">A Base blockchain wallet built for AI agents — payments stay under human control</p>

<p align="center">
  <a href="https://github.com/dinggi5/kura/actions/workflows/check.yml"><img src="https://img.shields.io/github/actions/workflow/status/dinggi5/kura/check.yml?branch=main&label=CI%20check&logo=github&labelColor=48484A&color=3182F6" alt="CI check" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki"><img src="https://img.shields.io/static/v1?label=Wiki&message=Docs&color=3182F6&labelColor=48484A" alt="Official Wiki" /></a>&nbsp;
  <a href="LICENSE"><img src="https://img.shields.io/static/v1?label=License&message=MIT&color=1D1D1F&labelColor=48484A" alt="MIT License" /></a>
</p>

<p align="center">
  <a href="https://github.com/dinggi5/kura/releases/latest"><img src=".github/readme/btn-download-en.svg" height="44" alt="Download (macOS · Windows)" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki"><img src=".github/readme/btn-wiki-en.svg" height="44" alt="Official Wiki" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki/Roadmap"><img src=".github/readme/btn-roadmap-en.svg" height="44" alt="View Roadmap" /></a>
</p>

<p align="center">
  <sub>한국어: <a href="README.md">README.md</a></sub>
</p>

<br />

### Overview

**Kura** is a Base blockchain wallet built for AI agents. AI agents can use Kura's `x402` payment flow to pay with USDC and other stablecoins and call paid data APIs.

Private keys and payment approvals stay strictly on your local machine, with no accounts or hosted relay servers. By default, Kura opens an approval prompt and signs only after you enter your password. When you opt into autopay, AI budgets, isolated worker rules, or an on-chain personal vault, automation runs strictly within the bounds you set.

<p align="center">
  <img src=".github/readme/hero-home-en.png" width="100%" alt="Kura v1.0 dual home — balance, command bar, isolated worker, and recent activity" />
</p>

<table>
  <thead>
    <tr>
      <th align="left" width="180" nowrap>Area</th>
      <th align="left">Details</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td nowrap><strong>Platform</strong></td>
      <td><strong>macOS</strong> (Apple Silicon · Developer ID signed &amp; notarized · Homebrew / DMG) · <strong>Windows</strong> (10/11 x64 · per-user NSIS installer)</td>
    </tr>
    <tr>
      <td nowrap><strong>Payments &amp; Assets</strong></td>
      <td><strong>Base</strong> USDC (<code>x402</code> EIP-3009 gasless settlement) · ETH · custom ERC-20 transfers · on-chain personal vault (<code>KuraVault</code>)</td>
    </tr>
    <tr>
      <td nowrap><strong>Trust Boundary</strong></td>
      <td><code>kura-mcp</code> and <code>kura-cli</code> handle AI, worker, and seller HTTP without key access; the wallet app solely holds encrypted keys, enforces limits, and signs</td>
    </tr>
    <tr>
      <td nowrap><strong>AI &amp; Automation</strong></td>
      <td>One-click Antigravity · Claude Code · Codex setup · Claude desktop (<code>.mcpb</code>) · custom agents · isolated worker · command bar (<code>⌘K</code> / <code>Ctrl+K</code>) · <code>kura</code> CLI</td>
    </tr>
    <tr>
      <td nowrap><strong>Wiki</strong></td>
      <td><a href="https://github.com/dinggi5/kura/wiki/Architecture">Architecture</a> · <a href="https://github.com/dinggi5/kura/wiki/x402-Payment-and-Settlement">x402 Settlement</a> · <a href="https://github.com/dinggi5/kura/wiki/Security-Model">Security Model</a> · <a href="https://github.com/dinggi5/kura/wiki/Roadmap">Roadmap</a></td>
    </tr>
  </tbody>
</table>

<br />

### How it works

1. An AI agent (or isolated worker rule) calls a paid API and receives `402 Payment Required` with payment terms.
2. `kura-mcp` or `kura-cli` forwards the request over local file IPC; Kura verifies seals, limits, risk guards, and on-chain state before opening the approval prompt (or auto-approving only when every autopay condition matches).
3. You review the amount and recipient and enter your password to sign an EIP-3009 authorization (requests expire after 5 minutes).
4. The adapter retries the request with the signature, the facilitator settles USDC on Base without requiring ETH gas, and the response is returned.

<p align="center">
  <img src=".github/readme/architecture-en.svg" width="100%" alt="Kura System Architecture" />
</p>

> Architecture & settlement details: [**Architecture (Wiki)**](https://github.com/dinggi5/kura/wiki/Architecture) · [**x402 Payment & Settlement (Wiki)**](https://github.com/dinggi5/kura/wiki/x402-Payment-and-Settlement)

<br />

### Key Features

- **Gasless `x402` Payments**: Pay Base APIs per call in USDC with no accounts or API keys. Ships with 7 offline-verified starter endpoints, paid GET response caching, a 10/min per-seller hard cap, and paid-retry redirect blocking.
- **On-Chain Personal Vault (`KuraVault`)**: Keep larger balances in a non-custodial on-chain vault and top up your local wallet within per-tx and periodic limits. Supports external cold-wallet owners with offline calldata generation.
- **Isolated Worker & Command Bar (`⌘K` / `Ctrl+K`)**: Run scheduled or on-demand paid data calls in an isolated `kura-worker` process supervised by the wallet app. Trigger `/run`, `/send`, `/lock`, and `/pause` from the home command bar; rule files are integrity-pinned in the OS secure store.
- **AI Budgets, Project Budgets & Serverless Verification**: Constrain each agent with signed mandates (total, daily, and autopay per-tx caps) and sign SHA-256 procurement receipts verifiable directly in the browser via the [Payment Verifier](https://dinggi5.github.io/kura/verify/).
- **Direct Transfers & History Filters**: Send Base ETH, USDC, and registered ERC-20 tokens (verified on-chain for `symbol` and `decimals`), filter history by general, vault, or time range, and export CSV or printable HTML statements.

<p align="center">
  <img src=".github/readme/hero-showcase-en.png" width="100%" alt="Kura v1.0 On-Chain Personal Vault (KuraVault) and x402 Payment Approval Popover" />
</p>

<br />

### Install

**macOS (Apple Silicon · macOS 11+)**

```bash
brew install --cask dinggi5/tap/kura
```

Or download `Kura_<version>_aarch64.dmg` from [Releases](https://github.com/dinggi5/kura/releases/latest) and drag Kura to Applications. See [SECURITY.md](SECURITY.md#verify-a-build) to verify the code signature and Apple notarization.

**Windows (10/11 · x64)**

Download `Kura_<version>_x64-setup.exe` from [Releases](https://github.com/dinggi5/kura/releases/latest). It installs per-user under `%LOCALAPPDATA%\Kura` with no administrator rights required. The Windows installer is not Authenticode-signed yet, so verify its SHA-256 in PowerShell before clicking through SmartScreen — see [SECURITY.md](SECURITY.md#windows-installer).

#### Getting Started

1. **Password & 12-word backup**: Choose a password (8+ characters) and write down your 12 BIP-39 recovery words. Keys stay encrypted in `~/.kura` on macOS (existing installs keep `~/.jigap`) or `%USERPROFILE%\.kura` on Windows.
2. **Connect your AI**: Connect **Antigravity**, **Claude Code**, and **Codex** in one click from the AI connection screen, or install the Claude desktop (`.mcpb`) bundle and custom agent keys (up to 32).
3. **Fund with Base USDC**: Deposit only what you want your AI to spend. `x402` calls need no ETH; a small amount of ETH is only needed for direct transfers or vault transactions. Switch to Base Sepolia in Settings to test first.

#### Terminal CLI & Uninstalling

- **CLI (`kura`)**: Homebrew links `kura` automatically (`kura status`, `kura balance`, `kura history`, `kura pay`, `kura fetch`, `kura services`). Direct DMG installs use `/Applications/Kura.app/Contents/MacOS/kura-cli`; Windows installs use `%LOCALAPPDATA%\Kura\kura-cli.exe`.
- **Uninstalling**: Removing the app keeps `~/.kura` (`%USERPROFILE%\.kura`) intact so funds cannot be lost by accident. To wipe wallet data completely, **confirm you have your 12 recovery words and move remaining funds out**, quit Kura and connected AI apps, and delete the data folder.

<br />

### AI Clients & MCP Tools

The AI connection screen discovers installed clients and registers Kura with a dedicated signing key per agent. For manual MCP setup, point your client at `kura-mcp`:

- **macOS**: `/Applications/Kura.app/Contents/MacOS/kura-mcp`
- **Windows**: `%LOCALAPPDATA%\Kura\kura-mcp.exe`

Seven MCP tools are exposed to AI agents. Read-only tools never move funds.

| Tool | What it does |
| :--- | :--- |
| `get_wallet_status` | Reads wallet lock state, active network, and address |
| `get_balances` | Reads USDC and gas balances for the active account |
| `get_history` | Reads payment, transfer, and blocked attempt history |
| `list_services` | Lists verified `x402` example endpoints for the active Base network (offline) |
| `request_payment` | Requests a transfer to an address (requires app approval) |
| `x402_fetch` | Calls a paid API and requests payment on HTTP 402 (GET, POST JSON, file saving, `project`, `fresh`) |
| `lookup_agent` | Reads an on-chain ERC-8004 agent record |

<br />

### Security Summary

<table>
  <thead>
    <tr>
      <th align="left" width="180" nowrap>Defense Layer</th>
      <th align="left">Controls</th>
    </tr>
  </thead>
  <tbody>
    <tr>
      <td nowrap><strong>Process &amp; Key Isolation</strong></td>
      <td><code>kura-mcp</code>, <code>kura-cli</code>, and the isolated worker never see keys or passwords. Private keys use Argon2id + AES-256-GCM and are wiped right after signing by default (kept in memory only during an unlocked autopay session)</td>
    </tr>
    <tr>
      <td nowrap><strong>Seals &amp; OS Secure Store</strong></td>
      <td>Limits, allowed sellers, agent registry, and worker rules are bound with account-0 signatures (<code>AnchorV2</code>) and HMAC checkpoints (<code>HEAD_V2</code>) pinned in macOS Data Protection Keychain or Windows Credential Manager</td>
    </tr>
    <tr>
      <td nowrap><strong>Limits, Vault &amp; Guards</strong></td>
      <td>Global/autopay per-tx and daily caps, on-chain vault periodic caps, emergency shield lock, four always-on guards (burst, pay-to pinning, lookalike address, taint tracking), and pre-sign on-chain simulation including ERC-20 symbol/decimals checks</td>
    </tr>
    <tr>
      <td nowrap><strong>Signed Releases &amp; Updates</strong></td>
      <td>Apple Developer ID signed &amp; notarized macOS builds, PowerShell SHA-256 verification for Windows, and mandatory minisign signature checks on in-app updates (no silent install, blocked during active approvals)</td>
    </tr>
  </tbody>
</table>

> Threat model & known limitations: [**SECURITY.md**](SECURITY.md) · [**Security Model (Wiki)**](https://github.com/dinggi5/kura/wiki/Security-Model)

<br />

### Development & Verification

```bash
npm ci
npm run sidecars
npm run tauri dev

# Full check (docs · design rules · tsc · frontend/release tests · Rust clippy -D warnings · all unit tests)
npm run check
```

> Source build, contract tests, and releases: [**CONTRIBUTING.md**](CONTRIBUTING.md) · [**Build & Release (Wiki)**](https://github.com/dinggi5/kura/wiki/Build-and-Release) · [**Roadmap (Wiki)**](https://github.com/dinggi5/kura/wiki/Roadmap)

<br />

### License & Policies

[MIT](LICENSE) · [Security Policy](SECURITY.md) · [Privacy Policy](https://dinggi5.github.io/kura/privacy/) · [Pretendard OFL 1.1](public/fonts/LICENSE-Pretendard.txt)

<br />

<p align="center">
  <a href="https://github.com/dinggi5/kura/releases/latest"><img src=".github/readme/btn-download-en.svg" height="44" alt="Download (macOS · Windows)" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki"><img src=".github/readme/btn-wiki-en.svg" height="44" alt="Official Wiki" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki/Roadmap"><img src=".github/readme/btn-roadmap-en.svg" height="44" alt="View Roadmap" /></a>
</p>
