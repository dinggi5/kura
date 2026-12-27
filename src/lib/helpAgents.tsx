// 도움말 — AI 예산·자율 결제·프로젝트 예산·내역·백업·빌더 코드. 두 언어를 나란히 둔다.

import { Briefcase, Gauge, History, KeyRound, Tag, Zap } from "lucide-react";
import type { HelpSection } from "./helpContent";
import { t } from "./i18n";
import { isWindow } from "./win";

const em = "font-semibold text-ink-900";

export const MANDATE_HELP: HelpSection = {
  id: "mandate",
  group: "safety",
  icon: <Gauge size={22} />,
  title: t("AI 예산", "AI budget"),
  body: t(
    <div className="space-y-2.5">
      <p>
        AI마다 <b className={em}>총액 · 하루 한도 · 자율 건당 한도 · 판매자 · 기간</b>을 정해 둘 수 있습니다.
        총액·하루·판매자·기간을 벗어난 결제는 묻지 않고 막고, 자율 건당 한도를 정한 AI는 세션 해제 상태에서
        허용 판매자 소액 결제만 비밀번호 없이 승인합니다.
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
        Give each AI a <b className={em}>total, daily limit, autopay per-tx cap, sellers and period</b>.
        Payments outside the budget are blocked without asking; an AI with an autopay per-tx cap can
        auto-approve small payments to allowed sellers while autopay is unlocked.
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
    group: "safety",
    icon: <Zap size={22} />,
    title: t("자율 결제", "Autopay"),
    body: t(
      <div className="space-y-2.5">
        <p>
          비밀번호를 한 번 넣어 자율 결제를 풀면, 전역 <b className={em}>USDC 한도(또는 별도 소액 상한)</b>와 AI 예산의{" "}
          <b className={em}>자율 건당 한도</b> 중 작은 값 이하의 결제를 비밀번호 없이 승인합니다. 기본 설정에서는
          승인 창에서 명시적으로 허용한 <b className={em}>x402 판매자(도메인·수취 주소 쌍)</b>와{" "}
          <b className={em}>신뢰 주소</b>만 해당합니다.
        </p>
        <p>
          비밀번호 승인만으로는 자동 허용되지 않으며, 승인 창의 체크박스를 켠 경우에만 추가됩니다. 설정 → 결제 →{" "}
          <b className={em}>주소록 · 허용 판매자</b>에서 확인하고 철회할 수 있습니다. 한도를 높이거나 허용 판매자를
          추가하면 보안을 위해 비밀번호 재인증이 필요하며 기존 자율 세션은 즉시 잠깁니다.
        </p>
        <p className="text-ink-500">
          외부 응답 오염, 수취 주소 변경, 금액 변경, 반복 결제, 국제화 도메인(Punycode) 및 ETH 결제는 자율 결제
          중에도 항상 비밀번호를 묻습니다. 마지막 결제 뒤 자동 잠금 시간이 지나거나, 앱을 종료하거나, 긴급 잠금을
          켜면 다시 잠깁니다.
        </p>
      </div>,
      <div className="space-y-2.5">
        <p>
          Unlock autopay once with your password and payments within the smaller of your global{" "}
          <b className={em}>USDC limits (or custom lower cap)</b> and each AI's{" "}
          <b className={em}>autopay per-tx cap</b> go through without asking. By default, only{" "}
          <b className={em}>x402 sellers (domain + recipient pair)</b> and{" "}
          <b className={em}>trusted addresses</b> you explicitly allowed qualify.
        </p>
        <p>
          Password approval alone no longer auto-trusts recipients; check the box in the approval
          window to add one. Review or remove entries in Settings → Payments →{" "}
          <b className={em}>Address book · Allowed sellers</b>. Relaxing limits or adding allowed
          sellers requires your password and immediately locks any active autopay session.
        </p>
        <p className="text-ink-500">
          Tainted requests, changed recipient addresses, changed amounts, repeated payments,
          internationalized (Punycode) domains, and ETH transfers always require your password.
          Autopay locks again after the auto-lock time, when you quit, or with emergency lock.
        </p>
      </div>,
    ),
  },
  {
    id: "project",
    group: "safety",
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
  group: "pay",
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

export const BACKUP_HELP: HelpSection = {
  id: "backup",
  group: "safety",
  icon: <KeyRound size={22} />,
  title: t("복구 문구 백업 (가장 중요)", "Back up your recovery phrase (most important)"),
  body: t(
    <div className="space-y-2.5">
      <p>
        복구 문구(보통 12단어)가 자산의 <b className={em}>진짜 소유 증명</b>입니다. 비밀번호를 잊으면 이
        복구 문구로만 자산을 되찾을 수 있습니다.
      </p>
      <p>
        <b className={em}>비밀번호는 복구 수단이 아닙니다.</b> 잊으면 이 지갑 파일은 다시 열 수 없습니다.
        복구 문구가 있다면 지갑 파일을 지워 처음 상태로 되돌린 뒤 첫 화면의{" "}
        <b className={em}>가져오기</b>를 쓰거나(방법은 GitHub 문서), 다른 BIP-39 표준 지갑에 넣으면
        됩니다.
      </p>
      <p>
        <b className={em}>복구 문구 없이 지갑 파일을 지우면 자산을 영영 잃습니다.</b> 종이에 적어 안전한
        곳에 보관하십시오.
      </p>
      <p className="text-ink-500">
        {isWindow ? "왼쪽 메뉴" : "헤더"}의 열쇠 버튼에서 언제든 다시 볼 수 있습니다.
      </p>
    </div>,
    <div className="space-y-2.5">
      <p>
        Your recovery phrase (usually 12 words) is <b className={em}>the real proof that the funds are yours</b>.
        If you forget your password, it's the only way back to them.
      </p>
      <p>
        <b className={em}>A password is not a recovery method.</b> Forget it and this wallet file stays
        closed for good. With the recovery phrase, delete the wallet file to start fresh and use{" "}
        <b className={em}>Import</b> on the first screen (the GitHub docs show how), or restore it in
        any standard BIP-39 wallet.
      </p>
      <p>
        <b className={em}>Delete the wallet file without the recovery phrase and the funds are gone for
        good.</b> Write it on paper and keep it somewhere safe.
      </p>
      <p className="text-ink-500">
        The key button in the {isWindow ? "left rail" : "header"} shows it again any time.
      </p>
    </div>,
  ),
};

export const BUILDER_CODE_HELP: HelpSection = {
  id: "builder-code",
  group: "safety",
  icon: <Tag size={22} />,
  title: t("온체인 빌더 코드", "On-chain builder code"),
  body: t(
    <div className="space-y-2.5">
      <p>
        Kura가 직접 보내는 온체인 송금(USDC · ETH)에는 Base 공개 빌더 코드(
        <code className="font-mono text-ink-900">bc_gdvtjrbf</code>, ERC-8021 29바이트)를 항상
        붙입니다. 별도 해제 설정은 없습니다.
      </p>
      <p>
        이 코드에는 <b className={em}>앱 공통 공개 식별자만</b> 담으며 지갑 주소, 기기, 계정, 거래
        메모 같은 <b className={em}>개인 식별 정보는 넣지 않습니다.</b> 다만 체인을 보는 누구나 그
        주소의 직접 송금을 Kura에서 보냈다는 사실은 확인할 수 있습니다.
      </p>
      <p className="text-ink-500">
        오프체인 서명인 x402 결제에는 붙이지 않습니다. 서명 전 검증에서 Kura가 조립한 접미사 외의
        임의 바이트나 다른 코드는 모두 차단합니다.
      </p>
    </div>,
    <div className="space-y-2.5">
      <p>
        Direct on-chain transfers submitted by Kura (USDC and ETH) always append Kura's public Base
        Builder Code (<code className="font-mono text-ink-900">bc_gdvtjrbf</code>, 29-byte
        ERC-8021 suffix). There is no opt-out toggle.
      </p>
      <p>
        It carries <b className={em}>only the shared public app identifier</b> and{" "}
        <b className={em}>no personal or account-identifying data</b> such as your address, device,
        or memo. Anyone inspecting the public chain can still tell that those direct transfers were
        sent from Kura.
      </p>
      <p className="text-ink-500">
        Off-chain x402 payments are not modified. Pre-signing checks reject any arbitrary trailing
        bytes or foreign codes outside Kura's exact suffix.
      </p>
    </div>,
  ),
};
