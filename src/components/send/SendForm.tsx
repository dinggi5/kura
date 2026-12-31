import { useState } from "react";
import { useAddressBook } from "@/lib/addressBook";
import { useChain } from "@/lib/chain";
import { cn } from "@/lib/cn";
import { fmtExact, formatBaseUnits, isAddressLike, parseBaseUnits } from "@/lib/format";
import { t } from "@/lib/i18n";
import type { Settings, SpendView } from "@/lib/types";
import type { useSimilarAddress } from "@/lib/useSimilarAddress";
import { FieldHint, inputBase, primaryBtn } from "../ui";

type SendToken = "USDC" | "ETH";

export function SendForm({
  usdcBalance, ethBalance, settings, spend, token, setToken, to, setTo, amount, setAmount, similar, prefilled = false, onNext,
}: {
  usdcBalance?: string;
  ethBalance?: string;
  settings: Settings | null;
  spend: SpendView | null;
  token: SendToken;
  setToken: (token: SendToken) => void;
  to: string;
  setTo: (value: string) => void;
  amount: string;
  setAmount: (value: string) => void;
  similar: ReturnType<typeof useSimilarAddress>;
  /** 채워 온 값은 손대지 않아도 잘못된 이유를 바로 보여 준다. */
  prefilled?: boolean;
  onNext: () => void;
}) {
  const chain = useChain();
  const book = useAddressBook();
  const toName = book.nameOf(to);
  const [toTouched, setToTouched] = useState(prefilled);
  const [amountTouched, setAmountTouched] = useState(prefilled);

  const cfg =
    token === "USDC"
      ? { balance: usdcBalance, decimals: 6 }
      : { balance: ethBalance, decimals: 18 };

  const singleRaw = token === "USDC" ? settings?.single_usdc : settings?.single_eth;
  const dailyRaw = token === "USDC" ? settings?.daily_usdc : settings?.daily_eth;
  const singleUnits = parseBaseUnits(singleRaw, cfg.decimals);
  const dailyUnits = parseBaseUnits(dailyRaw, cfg.decimals);
  const spentUnits = parseBaseUnits(token === "USDC" ? spend?.usdc : spend?.eth, cfg.decimals);

  const allowUnlimited = chain.testnet;
  const mainnetZeroLimit =
    settings != null && !allowUnlimited && (singleUnits === 0n || dailyUnits === 0n);
  const limitsBlocked =
    settings != null && (singleUnits === null || dailyUnits === null || mainnetZeroLimit);
  const singleUnlimited = allowUnlimited && singleUnits === 0n;
  const dailyUnlimited = allowUnlimited && dailyUnits === 0n;
  const remainingUnits =
    !limitsBlocked && !dailyUnlimited && dailyUnits != null && spentUnits != null
      ? dailyUnits > spentUnits
        ? dailyUnits - spentUnits
        : 0n
      : null;
  const singleLabel = singleUnits != null ? fmtExact(formatBaseUnits(singleUnits, cfg.decimals)) : null;
  const remainingLabel =
    remainingUnits != null ? fmtExact(formatBaseUnits(remainingUnits, cfg.decimals)) : null;

  const amountUnits = parseBaseUnits(amount, cfg.decimals);
  const amountPositive = amountUnits != null && amountUnits > 0n;
  const overSingle =
    amountPositive && !limitsBlocked && !singleUnlimited && singleUnits != null && amountUnits > singleUnits;
  const amountOk = settings != null && amountPositive && !limitsBlocked && !overSingle;
  const toOk = isAddressLike(to);
  const balUnits = parseBaseUnits(cfg.balance, cfg.decimals);
  const overBalance = amountPositive && balUnits != null && amountUnits > balUnits;
  const overDaily = amountPositive && remainingUnits != null && amountUnits > remainingUnits;
  const ethUnits = parseBaseUnits(ethBalance, 18);
  const noGas = token === "USDC" && ethUnits === 0n;

  function switchToken(nextToken: SendToken) {
    setToken(nextToken);
    setAmount("");
    setAmountTouched(false);
    setToTouched(false);
  }

  return (
    <div className="mt-6 space-y-4">
      <div className="grid grid-cols-2 gap-1 p-1 rounded-[var(--radius-control)] bg-bg border border-line">
        {(["USDC", "ETH"] as SendToken[]).map((tk) => (
          <button
            key={tk}
            type="button"
            onClick={() => switchToken(tk)}
            className={cn(
              "h-9 rounded-[var(--radius-control)] text-md tracking-tight",
              "transition-colors duration-[var(--duration-base)]",
              token === tk
                ? "bg-surface text-ink-900 font-medium"
                : "text-ink-500 hover:text-ink-900",
            )}
          >
            {tk}
          </button>
        ))}
      </div>

      <div>
        <label htmlFor="send-recipient" className="text-sm text-ink-500">{t("받는 주소", "Recipient address")}</label>
        <input id="send-recipient"
          value={to}
          onChange={(e) => {
            setTo(e.target.value);
            setToTouched(false);
          }}
          onBlur={() => setToTouched(true)}
          placeholder={t("0x…", "0x…")}
          spellCheck={false}
          list="send-address-book"
          className={cn(inputBase, "mt-1.5 font-mono text-md")}
        />
        <datalist id="send-address-book">
          {Object.entries(book.shown).map(([addr, name]) => <option key={addr} value={addr} label={name} />)}
        </datalist>
        {toOk && toName && <p className="mt-1.5 text-sm text-ink-700"><bdi>{toName}</bdi></p>}
        {toTouched && to.length > 0 && !toOk && (
          <FieldHint>
            {t("0x로 시작하는 유효한 주소를 입력하십시오.", "Enter a valid address starting with 0x.")}
          </FieldHint>
        )}
        {toOk && similar.loading && <p className="mt-1.5 text-sm text-ink-500">{t("주소 확인 중…", "Checking address…")}</p>}
        {toOk && similar.failed && (
          <FieldHint>
            {t("주소를 확인하지 못했습니다.", "Couldn't check the address.")}{" "}
            <button type="button" className="underline" onClick={similar.refresh}>{t("다시 확인", "Check again")}</button>
          </FieldHint>
        )}
        {toOk && similar.needsAddrConfirm && (
          <FieldHint>{t("다음 단계에서 주소 전체를 대조하십시오.", "Check the full address in the next step.")}</FieldHint>
        )}
      </div>

      <div>
        <label htmlFor="send-amount" className="text-sm text-ink-500">{t(`금액 (${token})`, `Amount (${token})`)}</label>
        <input id="send-amount"
          value={amount}
          onChange={(e) => {
            setAmount(e.target.value);
            setAmountTouched(false);
          }}
          onBlur={() => setAmountTouched(true)}
          placeholder={token === "USDC" ? t("1.00", "1.00") : t("0.001", "0.001")}
          inputMode="decimal"
          className={cn(inputBase, "mt-1.5 num text-md")}
        />
        <div className="mt-1.5 flex flex-wrap items-center justify-between gap-x-3 gap-y-0.5 text-sm text-ink-500">
          <span>
            {limitsBlocked
              ? t("건당 한도 확인 필요", "Check per-payment limit")
              : t(
                  `건당 한도 ${singleUnlimited ? "무제한" : `${singleLabel ?? "—"} ${token}`}`,
                  `Per-payment limit ${singleUnlimited ? "unlimited" : `${singleLabel ?? "—"} ${token}`}`,
                )}
          </span>
          <span className="num">
            {t(`보유 ${fmtExact(cfg.balance)} ${token}`, `Balance ${fmtExact(cfg.balance)} ${token}`)}
          </span>
        </div>
        {limitsBlocked ? (
          <p className="mt-1.5 text-sm text-danger">
            {mainnetZeroLimit
              ? t(
                  "메인넷에서는 한도를 0(무제한)으로 둘 수 없습니다. 설정에서 한도를 0보다 크게 저장해 주십시오.",
                  "Base Mainnet doesn't allow a 0 (unlimited) limit. Save a limit greater than 0 in Settings.",
                )
              : t(
                  "설정에서 한도를 읽지 못해 보낼 수 없습니다. 설정에서 한도를 다시 저장해 주십시오.",
                  "Limits couldn't be read from Settings. Save your limits again in Settings.",
                )}
          </p>
        ) : dailyUnlimited ? (
          <div className="mt-0.5 text-sm text-ink-500">
            {t("하루 누적 한도 무제한", "Daily total unlimited")}
          </div>
        ) : remainingLabel != null ? (
          <div className="mt-0.5 text-sm text-ink-500 num">
            {t(`오늘 남은 한도 ${remainingLabel} ${token}`, `${remainingLabel} ${token} left today`)}
          </div>
        ) : null}
        {amountTouched && amount.length > 0 && !limitsBlocked && !amountOk && (
          <FieldHint>
            {overSingle && singleLabel != null
              ? t(`${singleLabel} ${token} 이하로 입력하십시오.`, `Enter ${singleLabel} ${token} or less.`)
              : t(
                  `0보다 큰 금액을 소수 ${cfg.decimals}자리 이내로 입력하십시오.`,
                  `Enter an amount greater than 0 (up to ${cfg.decimals} decimals).`,
                )}
          </FieldHint>
        )}
        {amountTouched && amountOk && overDaily && remainingLabel != null && (
          <FieldHint>
            {t(
              `하루 한도를 넘습니다 (오늘 남은 한도 ${remainingLabel} ${token}).`,
              `That's over today's limit (${remainingLabel} ${token} left).`,
            )}
          </FieldHint>
        )}
        {amountTouched && amountOk && !overDaily && overBalance && (
          <FieldHint>
            {t(`보유 ${token}보다 많습니다.`, `That's more ${token} than you have.`)}
          </FieldHint>
        )}
        {noGas && (
          <p className="mt-1.5 text-sm text-danger">
            {t(
              "USDC를 보내려면 수수료로 쓸 ETH가 필요합니다.",
              "You need ETH to pay the network fee for USDC transfers.",
            )}
          </p>
        )}
      </div>

      <button
        type="button"
        onClick={onNext}
        disabled={!toOk || !amountOk || overDaily || overBalance || !similar.similarCheck?.review_id}
        className={cn(primaryBtn, "mt-2")}
      >
        {t("다음", "Next")}
      </button>
    </div>
  );
}
