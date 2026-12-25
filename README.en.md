<p align="center">
  <img src="src-tauri/icons/128x128@2x.png" width="96" alt="Kura icon" />
</p>

<h1 align="center">Kura</h1>

<p align="center">A local Base wallet for AI agents — payments stay under human approval</p>

<p align="center">
  <a href="https://github.com/dinggi5/kura/actions/workflows/check.yml"><img src="https://img.shields.io/github/actions/workflow/status/dinggi5/kura/check.yml?branch=main&label=CI%20check&logo=github&labelColor=48484A&color=3182F6" alt="CI check" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki"><img src="https://img.shields.io/static/v1?label=Wiki&message=Docs&color=3182F6&labelColor=48484A" alt="Official Wiki" /></a>&nbsp;
  <a href="LICENSE"><img src="https://img.shields.io/static/v1?label=License&message=MIT&color=1D1D1F&labelColor=48484A" alt="MIT License" /></a>
</p>

<p align="center">
  <a href="https://github.com/dinggi5/kura/releases/latest"><img src=".github/readme/btn-macos-en.svg" height="44" alt="Download for macOS" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki"><img src=".github/readme/btn-wiki-en.svg" height="44" alt="Official Wiki" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki/Roadmap"><img src=".github/readme/btn-roadmap-en.svg" height="44" alt="View Roadmap" /></a>
</p>

<p align="center">
  <sub>한국어: <a href="README.md">README.md</a></sub>
</p>

<br />

### Overview

Kura is a non-custodial macOS desktop wallet that lets **AI agents pay for APIs over `x402` while keeping keys, limits, and final approval in human hands**. By default, when an AI agent hits a paid endpoint, Kura opens a menu-bar approval prompt on your Mac and signs only after you enter your password (if you explicitly enable autopay, payments within your configured limits can auto-approve). Keys never leave your Mac, with no server or account to sign up for.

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
      <td>Apple Silicon Mac (macOS 11+ · Developer ID signed &amp; Apple notarized · Homebrew Cask / DMG)</td>
    </tr>
    <tr>
      <td nowrap><strong>Network</strong></td>
      <td><strong>Base</strong> USDC (<code>x402</code> · EIP-3009 signatures · gasless facilitator settlement)</td>
    </tr>
    <tr>
      <td nowrap><strong>Trust Boundary</strong></td>
      <td><code>kura-mcp</code> handles AI stdio and seller HTTP without key access; <code>Kura.app</code> solely holds encrypted keys, enforces limits, and signs</td>
    </tr>
    <tr>
      <td nowrap><strong>AI &amp; CLI</strong></td>
      <td>One-click Antigravity · Claude Code · Codex · Cursor setup (a signing key per agent) · Claude desktop (<code>.mcpb</code>) · custom agents · bundled <code>kura</code> terminal CLI</td>
    </tr>
    <tr>
      <td nowrap><strong>Documentation</strong></td>
      <td><a href="https://github.com/dinggi5/kura/wiki/Architecture">Architecture</a> · <a href="https://github.com/dinggi5/kura/wiki/x402-Payment-and-Settlement">x402 Settlement</a> · <a href="https://github.com/dinggi5/kura/wiki/Security-Model">Security Model</a> · <a href="https://github.com/dinggi5/kura/wiki/Roadmap">Roadmap</a></td>
    </tr>
  </tbody>
</table>

<br />

### How it works

1. An AI agent calls a paid API through `x402_fetch` and receives `402 Payment Required` with payment terms.
2. `kura-mcp` writes the request to `~/.kura/` (existing installs keep `~/.jigap/`) and `Kura.app` checks limits and lock state before opening the approval prompt.
3. You inspect the amount and recipient and enter your password in `Kura.app` to sign an EIP-3009 authorization (requests expire after 5 minutes).
4. `kura-mcp` retries the original request with the payment signature, the facilitator settles USDC on Base, and the response is returned to the AI.

Signing happens exclusively inside `Kura.app`. Neither the AI agent nor `kura-mcp` ever sees your private key or password.

<p align="center">
  <img src=".github/readme/architecture-en.svg" width="100%" alt="Kura System Architecture" />
</p>

> Architecture & settlement details: [**Architecture (Wiki)**](https://github.com/dinggi5/kura/wiki/Architecture) · [**x402 Payment & Settlement (Wiki)**](https://github.com/dinggi5/kura/wiki/x402-Payment-and-Settlement)

<br />

### Install

```bash
brew install --cask dinggi5/tap/kura
```

Or download `Kura_<version>_aarch64.dmg` from [Releases](https://github.com/dinggi5/kura/releases/latest) and drag Kura into Applications. See [SECURITY.md](SECURITY.md#verify-a-build) to verify the code signature and Apple notarization.

1. **Password & 12-word backup**: Set a password (8+ characters) and write down your 12 BIP-39 recovery words. The key stays encrypted in `~/.kura/wallet.enc` (existing installs continue using `~/.jigap`).
2. **Connect your AI**: Connect the Antigravity, Claude Code, Codex, and Cursor installs Kura finds in one click during onboarding or from the status badge, and install the Claude desktop (`.mcpb`) extension.
3. **Fund with USDC on Base**: Send only what you want your AI to spend to your Base address. `x402` payments on Base require no ETH for gas; a small amount of ETH is only needed for manual transfers. Switch to Base Sepolia in Settings to test first.

You can also use the bundled `kura` CLI from the terminal (`kura status`, `kura balance`, `kura history`, `kura pay`, `kura fetch`). Installing via Homebrew (`brew install --cask dinggi5/tap/kura`) links `kura` automatically, so `kura status` works right away. Only create the symlink manually if you installed from the DMG:

```bash
sudo mkdir -p /usr/local/bin
sudo ln -sf /Applications/Kura.app/Contents/MacOS/kura-cli /usr/local/bin/kura
kura status
```

#### Uninstalling & Removing Data

Removing the app (`brew uninstall --cask dinggi5/tap/kura` or dragging Kura to the Trash) leaves `~/.kura` (or `~/.jigap` for earlier installs) intact so you cannot lose funds by accident. To wipe wallet data completely, **verify you have your 12 recovery words**, transfer remaining funds out, quit Kura and any connected AI apps, remove login autostart (`~/Library/LaunchAgents/Kura.plist`), and then remove the data folder (`rm -rf ~/.kura`, or `rm -rf ~/.jigap` on earlier installs). Deleting it without your 12 words makes the wallet unrecoverable.

<br />

### Connecting AI Clients

The AI connection screen finds installed apps and registers Kura in one click. Each agent gets its own signing key, so the app can tell which agent a payment request came from. If an update or a move leaves a registration pointing at an old path, Kura fixes it on the next launch.

- **Antigravity**: adds a `kura` entry to `~/.gemini/config/mcp_config.json`.
- **Claude Code**:
  ```bash
  claude mcp add --scope user kura -e KURA_AGENT=claude-code -- /Applications/Kura.app/Contents/MacOS/kura-mcp
  ```
- **Codex**:
  ```bash
  codex mcp add kura --env KURA_AGENT=codex -- /Applications/Kura.app/Contents/MacOS/kura-mcp
  ```
- **Claude desktop**: Double-click `kura-<version>.mcpb` from [Releases](https://github.com/dinggi5/kura/releases/latest) and confirm the install prompt in Claude. You can issue and seal a signing key for Claude desktop from the AI connection screen; the bundle contains no Mach-O executable — only a shell launcher that verifies the Apple Developer ID signature of your installed `Kura.app` and launches its embedded `kura-mcp`.
- **Cursor**: adds a `kura` entry to `~/.cursor/mcp.json`.
- **Custom agents** (`custom-<slug>`): create a signing key with your chosen slug on the AI connection screen and pass the shown `KURA_AGENT` environment variable to your MCP client (up to 32 agents).
- **Other MCP clients**:
  ```json
  {
    "mcpServers": {
      "kura": {
        "command": "/Applications/Kura.app/Contents/MacOS/kura-mcp"
      }
    }
  }
  ```

If you add `KURA_AGENT` by hand, create that agent's key on the AI connection screen first. Apps connected without a key can still pay, but can't use AI budgets or project budgets.

#### AI budgets & project budgets

- **AI budget**: Give each agent a total, a daily limit, an optional autopay per-tx cap, allowed sellers and a period. Payments outside the budget are refused without opening the approval window. The budget is signed with account 0's key and tied to the settings seal, so deleting the file or rolling it back doesn't work. A registered agent with an autopay per-tx cap auto-approves only when the session is unlocked, the `(origin, pay_to)` seller is explicitly allowed, and the payment fits within `min(global, AI)` per-tx and daily autopay limits; while any AI budget is active, keyless requests always open the approval window.
- **Project budget**: When an agent tags payments with the same `project` name and you approve one with «Whole project», later payments in that project — to sellers you've already approved, within what's left — go through on their own while the wallet is unlocked.
- **Procurement receipts & serverless verification**: Each settled payment gets a receipt with the SHA-256 of the response body, signed by the agent's key and kept in the history. Copy a **Verify link** from History or paste a Base transaction hash into the [Payment Verifier](https://dinggi5.github.io/kura/verify/) to verify Base settlement, AI budget signatures, procurement receipts, and response SHA-256 directly in the browser with no server. History can also be exported as generic CSV or a printable HTML statement.

<br />

## Tools

The AI gets seven MCP tools. Read-only tools never move money and need no approval.

| Tool | What it does |
| :--- | :--- |
| `get_wallet_status` | Reads wallet lock state, active network, and address |
| `get_balances` | Reads USDC and gas balances for the active account |
| `get_history` | Reads payment, transfer, and blocked attempt history |
| `list_services` | Lists verified x402 example endpoints for the active Base network (offline) |
| `request_payment` | Requests a transfer to an address (requires app approval) |
| `x402_fetch` | Calls a URL or API and requests payment on HTTP 402 (supports GET, POST JSON, and saving binary files such as images; `project` groups payments, `fresh` skips the cache) |
| `lookup_agent` | Reads an on-chain ERC-8004 agent record |

GET responses a seller allows with `Cache-Control: max-age` are kept locally for up to 24 hours, so buying the same thing again returns it without paying, and the amount saved shows above the history. More than 10 payments to the same seller within a minute are treated as a loop and refused.

Works out of the box with Base `x402` services such as [Exa](https://exa.ai/docs/reference/x402-guide) search and [AiSpace](https://x402.aispace.bot/) image generation (saved to `~/Downloads/Kura/`). Browse verified examples via `list_services` or `kura services` — examples are never auto-trusted or auto-approved.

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
      <td nowrap><strong>Process Isolation</strong></td>
      <td><code>kura-mcp</code> and <code>kura-cli</code> never see keys or passwords; keys are encrypted with Argon2id + AES-256-GCM, wiped right after signing by default, and kept in app memory only while an unlocked autopay session is active</td>
    </tr>
    <tr>
      <td nowrap><strong>Limits &amp; Lock</strong></td>
      <td>Per-payment (default 5 USDC) and daily (default 20 USDC) caps, instant emergency shield lock, automatic daily limit refund on reverted or expired settlements</td>
    </tr>
    <tr>
      <td nowrap><strong>Autopay &amp; Redirect Guard</strong></td>
      <td>Every payment requires your password by default. With autopay enabled and the session unlocked, payments within the smaller of your global per-tx/daily autopay caps and the agent's autopay per-tx cap auto-approve. x402 trust is bound to an <code>(origin, pay_to)</code> pair added only via the opt-in approval checkbox. Repeat payments, amount changes, recipient changes, tainted sources, and IDN/Punycode domains always re-prompt, while the 10-per-minute hard cap and paid-retry redirect block remain enforced</td>
    </tr>
    <tr>
      <td nowrap><strong>Signed Releases</strong></td>
      <td>Apple Developer ID signed &amp; notarized builds; mandatory minisign signature check on in-app updates (no silent install, blocked while an approval is pending)</td>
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

# Full check (docs · design rules · tsc · Rust clippy -D warnings · all unit tests)
npm run check
```

> Source build, signing, and roadmap: [**CONTRIBUTING.md**](CONTRIBUTING.md) · [**Build & Release (Wiki)**](https://github.com/dinggi5/kura/wiki/Build-and-Release) · [**Roadmap (Wiki)**](https://github.com/dinggi5/kura/wiki/Roadmap)

<br />

### License & Policies

[MIT](LICENSE) · [Security Policy](SECURITY.md) · [Privacy Policy](https://dinggi5.github.io/kura/privacy/) · [Pretendard OFL 1.1](public/fonts/LICENSE-Pretendard.txt)

<br />

<p align="center">
  <a href="https://github.com/dinggi5/kura/releases/latest"><img src=".github/readme/btn-macos-en.svg" height="44" alt="Download for macOS" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki"><img src=".github/readme/btn-wiki-en.svg" height="44" alt="Official Wiki" /></a>&nbsp;
  <a href="https://github.com/dinggi5/kura/wiki/Roadmap"><img src=".github/readme/btn-roadmap-en.svg" height="44" alt="View Roadmap" /></a>
</p>
