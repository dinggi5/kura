// 도움말 — AI 예산·자율 결제·프로젝트 예산·내역. 두 언어를 나란히 둔다.

import { Briefcase, Gauge, History, Zap } from "lucide-react";
import type { HelpSection } from "./helpContent";
import { t } from "./i18n";

const em = "font-semibold text-ink-900";

export const MANDATE_HELP: HelpSection = {
  id: "mandate",
  icon: <Gauge size={22} />,
  title: t("AI 예산", "AI budget"),
  body: t(
    <div className="space-y-2.5">
      <p>
        AI마다 <b className={em}>총액 · 하루 한도 · 판매자 · 기간</b>을 정해 둘 수 있습니다. 이 범위를 벗어난
        결제는 묻지 않고 막습니다.
      </p>
      <p>
        AI 연결 화면에서 AI를 고른 뒤 정합니다. 지갑 비밀번호로 서명해 남기므로 앱 밖에서 바꿀 수
        없습니다.
      </p>
      <p className="text-ink-500">
        키 없이 서버 경로만 등록한 AI는 키 없는 연결이라 AI 예산과 프로젝트 예산을 쓸 수 없습니다. 다른 앱도
        «다른 앱»에서 사용자 지정 키를 만들면 쓸 수 있습니다.
      </p>
    </div>,
    <div className="space-y-2.5">
      <p>
        Give each AI a <b className={em}>total, daily limit, sellers and period</b>. Payments outside
        it are blocked without asking.
      </p>
      <p>
        Set it per AI on the Connect an AI screen. It's signed with your wallet password, so nothing
        outside the app can change it.
      </p>
      <p className="text-ink-500">
        AIs registered with only the server path have no key, so AI and project budgets don't apply.
        Create a custom key under «Other apps» to use budgets with other apps too.
      </p>
    </div>,
  ),
};

export const AUTOPAY_HELP: HelpSection[] = [
  {
    id: "autopay",
    icon: <Zap size={22} />,
    title: t("자율 결제", "Autopay"),
    body: t(
      <div className="space-y-2.5">
        <p>
          비밀번호를 한 번 넣어 자율 결제를 풀면, <b className={em}>자율 결제 한도</b> 이하의 결제는 비밀번호
          없이 승인합니다. 기본 설정에서는 <b className={em}>신뢰 주소</b>로 가는 결제만 해당합니다.
        </p>
        <p>
          신뢰 주소는 비밀번호로 승인한 적 있는 주소입니다. 설정 → 결제 → <b className={em}>주소록</b>에서
          방패 표시로 보이고, 이름을 붙여 둘 수 있습니다. 신뢰를 철회할 때는 비밀번호를 다시 묻습니다.
        </p>
        <p className="text-ink-500">
          승인 창에 경고가 뜨는 결제(예: 같은 곳에 같은 금액을 10분 안에 또 보낼 때)와 ETH 결제는 자율 결제 중에도 비밀번호를 묻습니다. 마지막 결제 뒤 자동 잠금 시간이
          지나거나, 앱을 종료하거나, 긴급 잠금을 켜면 다시 잠깁니다.
        </p>
      </div>,
      <div className="space-y-2.5">
        <p>
          Unlock autopay once with your password and payments up to your{" "}
          <b className={em}>autopay limit</b> go through without it. By default, only payments to{" "}
          <b className={em}>trusted addresses</b> qualify.
        </p>
        <p>
          A trusted address is one you've approved with your password before. They carry a shield in
          Settings → Payments → <b className={em}>Address book</b>, where you can name them. Removing
          trust asks for your password again.
        </p>
        <p className="text-ink-500">
          Payments that raise a warning (such as the same amount to the same place within ten minutes) and ETH payments still ask for your password during autopay. Autopay locks
          again after the auto-lock time since your last payment, when you quit, or with emergency
          lock.
        </p>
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
          예산이 열립니다.
        </p>
        <p>
          자율 결제가 켜져 있으면 그 예산 안에서 승인한 판매자에게 같은 AI가 하는 결제는 다시 묻지
          않습니다. 홈의 프로젝트 줄에서 언제든 끝낼 수 있습니다.
        </p>
      </div>,
      <div className="space-y-2.5">
        <p>
          When an AI pays several times for one task, pick <b className={em}>Whole project</b> in the
          approval window to open a budget.
        </p>
        <p>
          While autopay is on, that AI's payments to sellers you approved within the budget don't ask
          again. End it any time from the project bar on Home.
        </p>
      </div>,
    ),
  },
];

export const HISTORY_HELP: HelpSection = {
  id: "history",
  icon: <History size={22} />,
  title: t("거래 내역", "History"),
  body: t(
    <div className="space-y-2.5">
      <p>
        받은 돈, 보낸 결제와 송금, 막힌 시도가 모두 남습니다. 주소록에 이름을 붙인 주소는 이름으로
        보입니다.
      </p>
      <p>
        나갔는지 바로 확인되지 않은 결제는 <b className={em}>확인 필요</b>로 남고, 앱이 체인에서 다시 확인해
        바로잡습니다. 다시 보내기 전에 먼저 내역을 확인하십시오.
      </p>
      <p>
        <b className={em}>내보내기</b>에서 기간과 프로젝트를 골라 CSV 로 저장하거나 인쇄용 정산서를 열 수
        있습니다. 실제로 오간 돈만 담으며 세금 계산은 하지 않습니다. 파일은 보통 다운로드 폴더의 Kura 에 저장됩니다.
      </p>
      <p className="text-ink-500">
        AI가 방금 산 결과를 다시 부르면, 판매자가 허락한 시간 안에서는 저장해 둔 결과를 돌려주고 돈은
        나가지 않습니다. 이렇게 아낀 금액은 내역 맨 위에 보입니다.
      </p>
    </div>,
    <div className="space-y-2.5">
      <p>
        Money you receive, payments and transfers you send, and blocked attempts all stay here.
        Addresses you've named in the address book show by name.
      </p>
      <p>
        A payment that can't be confirmed right away is marked <b className={em}>Unconfirmed</b>, and
        the app rechecks it on-chain and sets it right. Check History before sending again.
      </p>
      <p>
        Use <b className={em}>Export</b> to pick a period and project, then save a CSV or open a
        printable statement. Only money that actually moved is included, and tax isn't calculated.
        Files usually go to the Kura folder in Downloads.
      </p>
      <p className="text-ink-500">
        If the AI asks again for something it just bought, Kura returns the saved result while the
        seller allows it, and no money moves. What you saved shows at the top of History.
      </p>
    </div>,
  ),
};
