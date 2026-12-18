// 도움말 — AI 예산·프로젝트 예산·응답 캐시. 두 언어를 나란히 둔다.

import { Archive, Briefcase, Gauge } from "lucide-react";
import type { HelpSection } from "./helpContent";
import { t } from "./i18n";

const em = "font-semibold text-ink-900";

export const AGENT_HELP: HelpSection[] = [
  {
    id: "mandate",
    icon: <Gauge size={22} />,
    title: t("AI 예산", "AI budget"),
    body: t(
      <div className="space-y-2.5">
        <p>
          AI마다 <b className={em}>총액·하루 한도·판매자·기간</b>을 정해 둘 수 있어요. 그 밖의 결제는
          묻지 않고 막아요.
        </p>
        <p>AI 연결 화면에서 AI를 고른 뒤 정하고, 지갑 비밀번호로 서명해 바꿀 수 없게 남겨요.</p>
      </div>,
      <div className="space-y-2.5">
        <p>
          Give each AI a <b className={em}>total, daily cap, sellers and period</b>. Anything outside
          it is refused without asking.
        </p>
        <p>Set it per AI on the connect screen. It's signed with your wallet password so it can't be altered.</p>
      </div>,
    ),
  },
  {
    id: "project",
    icon: <Briefcase size={22} />,
    title: t("프로젝트 예산", "Project budget"),
    body: t(
      <div className="space-y-2.5">
        <p>
          AI가 한 가지 일에 여러 번 결제할 때, 승인 창에서 <b className={em}>프로젝트 전체</b>를 고르면
          예산이 열려요.
        </p>
        <p>
          자율 결제가 켜져 있으면 그 안에서 승인한 판매자에게 하는 결제는 다시 묻지 않아요. 메인 화면의
          프로젝트 줄에서 언제든 끝낼 수 있어요.
        </p>
      </div>,
      <div className="space-y-2.5">
        <p>
          When an AI pays several times for one task, pick <b className={em}>Whole project</b> in the
          approval window to open a budget.
        </p>
        <p>
          While autopay is on, payments to sellers you approved inside it don't ask again. End it any
          time from the project bar on the main screen.
        </p>
      </div>,
    ),
  },
  {
    id: "cache",
    icon: <Archive size={22} />,
    title: t("같은 결과는 다시 사지 않아요", "No paying twice for the same answer"),
    body: t(
      <div className="space-y-2.5">
        <p>
          AI가 방금 산 결과를 또 부르면, 판매자가 허락한 시간 안에서는 <b className={em}>저장해 둔 결과</b>를
          돌려줘요. 돈은 나가지 않아요.
        </p>
        <p>아낀 금액은 거래 내역 맨 위에 보여요.</p>
      </div>,
      <div className="space-y-2.5">
        <p>
          If the AI asks again for something it just bought, Kura returns the <b className={em}>saved
          result</b> while the seller allows it. No money moves.
        </p>
        <p>What you saved shows at the top of History.</p>
      </div>,
    ),
  },
];
