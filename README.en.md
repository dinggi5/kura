# Kura

A crypto wallet on your Mac for AI agents. When an AI like Claude pays for an API over x402, Kura handles the payment, and a person approves it with a password before any money leaves.

The key stays on your Mac. There's no server and no account to sign up for. You choose between Base and Arc, and payments on both are in USDC.

한국어: [README.md](README.md)

## How it works

The AI asks for a payment over MCP. Kura opens a window showing how much is going where. You type your password, Kura signs and sends it, and the result goes back to the AI. If nobody approves within five minutes, the request is rejected.

You type the password only in the Kura window. It never goes into a chat or a config file.

## Install

Kura runs on Apple Silicon Macs with macOS 11 or later.

```bash
brew install --cask dinggi5/tap/kura
```

Without Homebrew, download `Kura_<version>_aarch64.dmg` from [Releases](https://github.com/dinggi5/kura/releases/latest) and drag Kura into Applications. [SECURITY.md](SECURITY.md#verify-a-build) has the commands to check that the app you downloaded is genuine.

To build from source, see [CONTRIBUTING.md](CONTRIBUTING.md).

## First run

Kura lives in the menu bar. Click the keyhole icon and the window drops down; click anywhere else and it closes. The app keeps running with the window closed, so it can still receive payment requests. To quit, right-click the icon and choose Quit. For a bigger view of your history, choose Open in Window from the same menu. Approvals still come to the menu-bar window.

On the first run the window opens by itself and walks you through three steps.

1. Choose a password of at least 8 characters. You'll type it to approve each payment, and the key is stored in `~/.jigap/wallet.enc`, encrypted with it.
2. Write down your 12 recovery words. They bring the wallet back if you forget the password, and they work in any other BIP-39 wallet too.
3. Partway through a short tour, Kura asks whether to connect Claude. Pressing Connect hooks up Claude desktop and Claude Code on this Mac and starts Kura when you log in.

The ⓘ button in the header shows the tour again.

If you forget your password, quit the app, make sure you have your 12 words, delete `~/.jigap/wallet.enc`, and open Kura again. Enter the words under Import on the first screen. If you delete that file without the words, the money in that wallet can't be recovered.

## Adding money

Press Receive in the app to see your address and a QR code. When you send USDC from an exchange or another wallet, pick the network shown on the Receive screen (Base or Arc). Sending on a different network loses the money.

Kura starts on mainnet, so this is real money. It's early software, so keep only what the AI needs and what you could afford to lose. To practice first, switch to testnet in Settings and get free test coins from the Faucet buttons on the Receive screen.

On Base, x402 payments work with no ETH at all, because the facilitator pays the fee. You only need a little ETH for gas, around a cent, when you send money yourself from the Send screen.

On Arc, gas is paid in USDC too, so USDC is all you need, and fees come out of the same balance as the payment. On Arc, Kura puts x402 payments on-chain itself, with no facilitator.

## Connecting Claude

Once connected, Claude starts Kura whenever you open Claude, so it doesn't matter whether Kura is already running. The MCP server ships inside the app, so there's nothing else to install.

The badge at the top of the main screen shows where things stand. Tap it only when it says Connect an AI. Ready or Claude in use means there's nothing to do.

- Claude desktop: press Connect and Claude opens its extension installer. Press Install and you're done.
- Claude Code: one button registers it. The app runs `claude mcp add` for you.

If you move or update the app and the path registered in Claude Code goes stale, Kura fixes it when it starts. It never creates a registration that isn't there.

### Connecting by hand

For Claude desktop, double-click `kura-<version>.mcpb` from [Releases](https://github.com/dinggi5/kura/releases/latest) and Claude asks whether to install it. The extension contains no executable. It checks that the MCP server inside the installed Kura.app is still signed and runs it, so Kura itself has to be installed first.

For Claude Code:

```bash
claude mcp add --scope user kura -- /Applications/Kura.app/Contents/MacOS/kura-mcp
```

Leave out `--scope user` to use it only in the current folder.

Other MCP apps take a config like this:

```json
{
  "mcpServers": {
    "kura": {
      "command": "/Applications/Kura.app/Contents/MacOS/kura-mcp"
    }
  }
}
```

Restart the AI app after registering so it picks up Kura.

## Tools

The AI gets seven tools. The read-only ones never move money and need no approval.

| Tool | What it does |
|---|---|
| `get_wallet_status` | Reads the wallet's state and address |
| `get_balances` | Reads the USDC and gas balances |
| `get_history` | Reads the transaction history |
| `request_payment` | Asks to send money to an address. A person approves it in the app |
| `x402_fetch` | Calls a URL or API and asks for payment if it answers 402. Supports GET, or POST and others with a JSON body. Files such as images are saved |
| `x402_resubmit` | Re-sends the proof of a payment the wallet already put on-chain to get the result. No new payment |
| `lookup_agent` | Reads an ERC-8004 agent record on-chain |

## What it's for

Any service that charges over x402 lets the AI pay per request and bring back the result, often with no sign-up or API key. The services below are examples. Prices, networks and addresses vary by service and can change, so check each one's docs. Many take USDC on Base mainnet.

- Finding sources: [Exa](https://exa.ai/docs/reference/x402-guide). The AI sends `{"query": "…"}` to `POST https://api.exa.ai/search`. When the 402 comes back, you approve the price of one search and the same request goes out again.
- Making images: [AiSpace](https://x402.aispace.bot/). Images are saved to `~/Downloads/Kura/`. PNG, JPEG, GIF and WebP files up to 3 MB are also shown to the AI as images.

You can just ask Claude:

```text
Find 5 recent sources on x402 with Exa
Make a picture of a cat at the beach with AiSpace
```

If Kura can't confirm right away that a payment reached the chain, the history marks it as unconfirmed. The app checks the chain again and changes it to sent or reverted. A reverted payment moves no money, only the fee. The AI is told not to retry these on its own and to let you know instead.

## Safeguards

- By default every payment needs your password. The key is encrypted with Argon2id and AES-256-GCM, decrypted only to sign, and wiped right after.
- You can set limits per payment and per day. The defaults are 5 and 20 USDC.
- The shield button in the header blocks all payments at once.
- With autopay on, a payment can go out without a password, but only when the session is unlocked, the amount is under the small limit, and the address is trusted. While the session is open, the key stays in memory. The same amount to the same address again within 10 minutes goes to a person even with autopay on.
- One set of 12 words can hold several accounts. The AI uses only the one you picked, and only you can switch accounts, in the app.
- Every payment received or sent, every blocked attempt, and every signature goes into the history. Kura finds incoming payments straight from the RPC, going back 90 days the first time. Money that never left because a payment reverted or expired goes back into that day's limit.
- The paid retry of an x402 request goes out with the same method, headers and body as the first request. A request carrying a payment, or one where the method, headers or body were set explicitly, doesn't follow redirects; Kura reports the new address instead.

The app connects to the internet in three places: the RPC server it uses to read balances, find incoming payments and send money; the x402 addresses the AI asks for; and the update check on GitHub, which sees your IP and current version. There are no analytics and no usage data is sent anywhere. The typeface ships with the app, so the interface works offline.

[SECURITY.md](SECURITY.md) lists what Kura can't protect you from.

## Updates

Kura tells you when a new version is out. Open Settings → About, read what changed, and press Install now and restart. Only the check is automatic; installing always takes your press. A download installs only if its signature checks out, and that check can't be turned off. If you'd rather not have the check either, turn off Check at startup in Settings → About. [SECURITY.md](SECURITY.md#updates) has the details.

## Uninstalling

Deleting the app leaves the wallet in place. Your key, settings and history live in `~/.jigap`, outside the app, so removing the app by mistake can't lose your money. `brew uninstall --zap` leaves that folder alone too.

```bash
brew uninstall --cask dinggi5/tap/kura
```

If you installed from the DMG, drag Kura from Applications to the Trash. Reinstall later and you pick up where you left off.

To remove the wallet as well, go in this order.

1. Make sure you have your 12 words. The key button in the header shows them.
2. Move any remaining money to another wallet.
3. Quit Kura. While it runs it writes to `~/.jigap` every few seconds, so a deleted folder comes right back.
4. Quit any AI app you connected Kura to.
5. If you turned on start at login, turn it off or delete `~/Library/LaunchAgents/Kura.plist`. Dragging the app to the Trash leaves this file behind; `brew uninstall --cask` removes it.
6. `rm -rf ~/.jigap`

Do the last step without your 12 words and nobody can recover the money in that wallet.

## Using it from the terminal

The `kura` command works with the same wallet. It's already inside the app, so you only need a link.

```bash
sudo mkdir -p /usr/local/bin
sudo ln -sf /Applications/Kura.app/Contents/MacOS/kura-cli /usr/local/bin/kura
kura status
```

There's also `kura balance`, `kura history --limit 10`, `kura pay <address> <amount> --token usdc` and `kura fetch <URL>`. `pay` and `fetch` never ask for your password in the terminal. The Kura app has to be running, and you approve in its window.

## Languages

The app and the `kura` command speak Korean and English. Choose in Settings → App → Language; otherwise they follow your macOS language. To get English for a single command, put `KURA_LANG=en` in front of it.

The MCP tool descriptions are in English only, since a model reads them. Claude still answers you in your language.

## License

[MIT](LICENSE). It's code that handles keys and money, so anyone should be able to read it, check it and change it.

If you find a vulnerability, please use the private route in [SECURITY.md](SECURITY.md) instead of opening an issue.

The bundled [Pretendard](https://github.com/orioncactus/pretendard) typeface is under the SIL Open Font License 1.1. [Full text](public/fonts/LICENSE-Pretendard.txt)
