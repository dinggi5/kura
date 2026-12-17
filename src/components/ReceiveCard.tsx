// 받기 카드 — 주소 QR + 복사 + (테스트넷) 테스트 코인 Faucet / (메인넷) 거래소 입금 안내.

import { invoke } from "@tauri-apps/api/core";
import { openUrl } from "@tauri-apps/plugin-opener";
import { motion } from "framer-motion";
import { Check, Copy, Droplets, Fuel } from "lucide-react";
import { QRCodeSVG } from "qrcode.react";
import { cn } from "@/lib/cn";
import { useChain } from "@/lib/chain";
import { useCopy } from "@/lib/useCopy";
import { cardBase, enter, secondaryBtn, CloseButton, FaucetButton } from "@/components/ui";
import { t } from "@/lib/i18n";
import type { WalletStatus } from "@/lib/types";
import { WalletPasswordAction } from "./WalletPasswordAction";

export function ReceiveCard({ address, activeAccount, accountsVerified, onVerified, onClose }: {
  address: string;
  activeAccount: number;
  accountsVerified: boolean;
  onVerified: (status: WalletStatus) => void;
  onClose: () => void;
}) {
  const chain = useChain();
  const [copied, copy] = useCopy();

  async function verify(password: string) {
    const status = await invoke<WalletStatus>("verify_wallet_accounts", { password });
    if (status.state !== "encrypted" || !status.accounts_verified || !status.address) {
      throw t("계정 주소를 확인하지 못했어요.", "Couldn't verify the account addresses.");
    }
    onVerified(status);
  }

  if (activeAccount > 0 && !accountsVerified) {
    return (
      <motion.section {...enter} className={cn(cardBase, "relative space-y-4 p-7 win:p-9")}>
        <CloseButton onClose={onClose} />
        <h2 className="pr-6 text-md font-medium">{t("받는 주소 확인", "Verify receiving address")}</h2>
        <p className="text-sm leading-relaxed text-ink-700">
          {t("비밀번호를 입력하면 복구 문구에서 계정 주소를 다시 계산해요. 저장된 주소가 다르면 바로잡은 뒤 받는 주소를 표시해요.",
            "Enter your password to derive account addresses from your recovery phrase. We'll correct any mismatches before showing the receiving address.")}
        </p>
        <WalletPasswordAction key={activeAccount} label={t("계정 주소 확인", "Verify addresses")} run={verify} />
      </motion.section>
    );
  }

  async function openFaucet(url: string) {
    navigator.clipboard?.writeText(address).catch(() => {});
    try {
      await openUrl(url);
    } catch {
      /* opener 실패는 조용히 무시 */
    }
  }

  return (
    <motion.section {...enter} className={cn(cardBase, "relative px-7 py-7 win:px-9 win:py-9")}>
      <CloseButton onClose={onClose} />

      <p className="text-sm font-medium text-ink-500">{t("받는 주소", "Receiving address")}</p>

      <div className="mt-6 flex justify-center">
        <div className="p-4 rounded-[var(--radius-control)] bg-qr-bg text-qr-fg border border-line">
          <QRCodeSVG value={address} size={176} bgColor="transparent" fgColor="currentColor" level="M" />
        </div>
      </div>

      <p className="mt-6 text-sm font-mono text-ink-700 break-all leading-relaxed text-center select-all">
        {address}
      </p>

      <button
        type="button"
        onClick={() => copy(address)}
        className={cn(secondaryBtn, "mt-4 w-full bg-bg border border-line hover:not-disabled:bg-surface-hover")}
      >
        {copied ? (
          <>
            <Check size={14} className="text-ok" />
            {t("복사됨", "Copied")}
          </>
        ) : (
          <>
            <Copy size={14} />
            {t("주소 복사", "Copy address")}
          </>
        )}
      </button>

      {chain.testnet ? (
        <div className="mt-7">
          <p className="text-sm font-medium text-ink-700">{t("테스트 코인 받기", "Get test coins")}</p>
          <p className="mt-1.5 text-sm leading-relaxed text-ink-500">
            {t(
              `주소가 복사돼요. 열리는 페이지에 붙여넣고 네트워크를 고르세요 — ${chain.name}.`,
              `Your address is copied. Paste it on the page that opens and pick ${chain.name}.`,
            )}
          </p>
          <div className="mt-3 grid grid-cols-2 gap-2.5">
            {chain.usdcFaucet && (
              <FaucetButton
                icon={<Droplets size={14} />}
                label="USDC"
                sub="Circle"
                onClick={() => openFaucet(chain.usdcFaucet!)}
              />
            )}
            {chain.gasFaucet && (
              <FaucetButton
                icon={<Fuel size={14} />}
                label="ETH"
                sub="Base"
                onClick={() => openFaucet(chain.gasFaucet!)}
              />
            )}
          </div>
        </div>
      ) : (
        <div className="mt-7">
          <p className="text-sm font-medium text-ink-700">{t("USDC 충전", "Adding USDC")}</p>
          <p className="mt-1.5 text-sm leading-relaxed text-ink-500">
            {t(
              <>
                거래소·다른 지갑에서 이 주소로 보낼 때 반드시{" "}
                <b className="font-semibold text-ink-900">{chain.depositNetwork ?? chain.name}</b>{" "}
                네트워크를 고르세요. 다른 네트워크(이더리움 등)로 보내면 자금을 잃을 수 있어요.
                에이전트 운영 예산만 소액 충전하세요.
              </>,
              <>
                When sending from an exchange or another wallet, you must pick the{" "}
                <b className="font-semibold text-ink-900">{chain.depositNetwork ?? chain.name}</b>{" "}
                network. Sending over a different network (Ethereum, for example) can lose the
                funds. Top up only what the agent needs to spend.
              </>,
            )}
          </p>
        </div>
      )}
    </motion.section>
  );
}
