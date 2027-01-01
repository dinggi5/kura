// 인앱 도움말(HelpScreen)과 금고/AI 연결 ? 힌트가 공유하는 미니멀 흐름 도식 및 온체인 금고 본문.

import { ArrowRight, Shield } from "lucide-react";
import { cn } from "./cn";
import type { HelpSection } from "./helpContent";
import { t } from "./i18n";

const em = "font-semibold text-ink-900";

function FlowNode({
  title,
  sub,
  accent = false,
}: {
  title: string;
  sub?: string;
  accent?: boolean;
}) {
  return (
    <div
      className={cn(
        "min-w-0 flex-1 rounded-[var(--radius-control)] px-3 py-2 text-center",
        accent ? "bg-ok-tint text-ok" : "bg-bg border border-line text-ink-900",
      )}
    >
      <span className="block text-sm font-semibold leading-snug">{title}</span>
      {sub && (
        <span className={cn("mt-0.5 block text-sm leading-tight", accent ? "text-ok/80" : "text-ink-500")}>
          {sub}
        </span>
      )}
    </div>
  );
}

function FlowArrow({ label }: { label?: string }) {
  return (
    <div className="shrink-0 flex flex-col items-center gap-0.5 text-ink-500">
      {label && <span className="text-sm whitespace-nowrap">{label}</span>}
      <ArrowRight size={13} aria-hidden className="text-ink-300" />
    </div>
  );
}

/** 온체인 금고 자금 흐름 미니멀 도식(금고 → 핫월렛 → 결제 + 소유자 긴급 회수). */
export function VaultFlowDiagram({ compact = false }: { compact?: boolean }) {
  return (
    <div
      className={cn(
        "rounded-[var(--radius-control)] space-y-2.5",
        compact ? "bg-bg/70 p-3" : "bg-surface p-4",
      )}
    >
      <div className="flex items-center gap-2 min-w-0">
        <FlowNode title={t("온체인 금고", "On-chain vault")} sub={t("큰 자금 보관", "Main funds")} accent />
        <FlowArrow label={t("한도 내 충전", "Pull within limit")} />
        <FlowNode title={t("핫월렛", "Hot wallet")} sub={t("AI 결제·송금", "Daily & AI")} />
      </div>
      <div className="flex items-center justify-between gap-2 text-sm text-ink-500 px-1">
        <span>{t("↑ 핫월렛에서 언제든 입금", "↑ Deposit from hot wallet anytime")}</span>
        <span className="text-ink-700">{t("소유자 정지 · 회수 →", "Owner pause · withdraw →")}</span>
      </div>
    </div>
  );
}

/** AI 연결(MCP) 프로세스 분리 아키텍처 미니멀 도식(README 구조와 일치). */
export function ConnectFlowDiagram({ compact = false }: { compact?: boolean }) {
  return (
    <div
      className={cn(
        "rounded-[var(--radius-control)] space-y-2.5",
        compact ? "bg-bg/70 p-3" : "bg-surface p-4",
      )}
    >
      <div className="flex items-center gap-1.5 min-w-0">
        <FlowNode title={t("AI 앱", "AI app")} sub={compact ? "MCP" : t("MCP 호출", "Calls MCP")} />
        <FlowArrow label={compact ? "" : "MCP"} />
        {!compact && (
          <>
            <FlowNode title="kura-mcp" sub={t("중계 · 키 없음", "Relay · no keys")} />
            <FlowArrow label={t("승인 요청", "Request")} />
          </>
        )}
        <FlowNode title="Kura" sub={t("키 보관 · 승인", "Keys & approval")} accent />
        <FlowArrow label={compact ? "" : t("정산", "Settle")} />
        <FlowNode title="Base" sub="USDC" />
      </div>
      <p className="text-sm text-ink-500 px-1">
        {t(
          "개인키와 비밀번호는 Kura 안에서만 쓰이며 AI 앱과 kura-mcp 는 키에 접근하지 못합니다.",
          "Private keys and passwords stay inside Kura; AI apps and kura-mcp never see them.",
        )}
      </p>
    </div>
  );
}

export const VAULT_HELP: HelpSection = {
  id: "vault",
  group: "safety",
  icon: <Shield size={22} />,
  title: t("온체인 금고", "On-chain vault"),
  body: t(
    <div className="space-y-3.5">
      <VaultFlowDiagram />
      <p>
        큰 자금을 평소 쓰는 핫월렛과 <b className={em}>온체인 컨트랙트 금고</b>에 분리해 보관하는
        비수탁 기능입니다.
      </p>
      <p>
        핫월렛(충전 계정)은 소유자가 정해 둔 <b className={em}>1회 한도 · 기간 한도 · 만료 시각</b>{" "}
        안에서만 금고에서 USDC를 꺼내 쓸 수 있습니다.
      </p>
      <p>
        금고 <b className={em}>소유자(owner)</b>는 언제든 정책을 바꾸거나 충전을 즉시 정지하고,
        정지 중에도 소유자 주소나 안전한 다른 주소로 전액을 회수할 수 있습니다. 외부 콜드 지갑을
        소유자로 지정하면 Kura가 서명용 콜데이터를 만들어 줍니다.
      </p>
      <p>
        이 지갑을 소유자로 두면 지갑 키가 샜을 때 <b className={em}>금고도 함께 비워질 수 있습니다.</b>{" "}
        큰 금액은 외부 지갑을 소유자로 두십시오.
      </p>
      <p className="text-ink-500">
        금고 배포와 입금·충전·관리는 Base 네트워크 수수료(소량의 ETH)가 들며, 현재 Base 테스트넷에서
        먼저 시험해 볼 수 있습니다.
      </p>
    </div>,
    <div className="space-y-3.5">
      <VaultFlowDiagram />
      <p>
        Keep larger balances in a <b className={em}>non-custodial on-chain vault</b> separate from
        your daily hot wallet.
      </p>
      <p>
        Your hot wallet (spender) can only pull USDC within the{" "}
        <b className={em}>per-pull limit, period limit, and expiry</b> enforced by the contract.
      </p>
      <p>
        The vault <b className={em}>owner</b> can update limits, pause pulls, or withdraw funds
        to the owner address or another safe address at any time — even while paused. If
        you assign an external cold wallet as owner, Kura builds ready-to-sign calldata for it.
      </p>
      <p>
        If this wallet is the owner, a leaked wallet key <b className={em}>can empty the vault too</b>.
        For larger amounts, use an external wallet as owner.
      </p>
      <p className="text-ink-500">
        Vault transactions require a small amount of ETH for Base gas. You can try the full flow on
        Base Testnet first.
      </p>
    </div>,
  ),
};
