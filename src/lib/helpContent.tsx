// 인앱 도움말(HelpScreen)과 환영 투어(WelcomeTour)가 공유하는 도움말 본문.
// 실제 사용 흐름 순서(채우기 → 연결 → AI 예산 → 승인 → 자율 결제 → 내역 → 복구)로 놓고,
// 두 언어의 내용이 어긋나지 않도록 섹션마다 나란히 둔다.

import { ArrowDownLeft, Bot, Compass, KeyRound, Plug, ShieldCheck, Stamp } from "lucide-react";

import { AUTOPAY_HELP, HISTORY_HELP, MANDATE_HELP } from "./helpAgents";
import { t } from "./i18n";
import { isWindow } from "./win";

export const GITHUB_URL = "https://github.com/dinggi5/kura";

export type HelpSection = {
  id: string;
  icon: React.ReactNode;
  title: string;
  body: React.ReactNode;
};

const em = "font-semibold text-ink-900";

const WHAT: HelpSection = {
  id: "what",
  icon: <Bot size={22} />,
  title: t("Kura는 이런 지갑입니다", "What Kura is"),
  body: t(
    <div className="space-y-2.5">
      <p>
        Kura는 <b className={em}>AI를 위한 지갑</b>입니다. Claude 같은 AI가 인터넷에서 값을 치러야 할 때
        직접 결제하지 않고 <b className={em}>요청</b>하며, 당신이 <b className={em}>비밀번호로 승인</b>하면
        실행됩니다.
      </p>
      <p>
        돈을 움직이는 키는 <b className={em}>이 컴퓨터를 떠나지 않습니다.</b> 클라우드에도, 채팅창에도
        올라가지 않습니다.
      </p>
      <p>
        Kura는 <b className={em}>메뉴 막대에 머뭅니다.</b> 열쇠구멍 아이콘을 누르면 열리고, 다른 곳을 누르면
        닫힙니다. 닫혀 있어도 결제 요청을 기다리다가 필요할 때 앞으로 나옵니다.
      </p>
    </div>,
    <div className="space-y-2.5">
      <p>
        Kura is <b className={em}>a wallet for AI</b>. When an AI like Claude needs to pay for something
        online, it <b className={em}>asks</b> instead of paying, and the payment goes through once you{" "}
        <b className={em}>approve it with your password</b>.
      </p>
      <p>
        The key that moves the money <b className={em}>never leaves this computer.</b> It never goes to
        a cloud or into a chat window.
      </p>
      <p>
        Kura <b className={em}>lives in the menu bar.</b> Click the keyhole icon to open it and click
        anywhere else to close it. Even closed, it waits for payment requests and comes forward when
        it needs you.
      </p>
    </div>,
  ),
};

const USES: HelpSection = {
  id: "uses",
  icon: <Compass size={22} />,
  title: t("Kura로 할 수 있는 일", "What you can do with Kura"),
  body: t(
    <div className="space-y-2.5">
      <p>
        x402로 값을 받는 서비스라면 AI가 Kura로 <b className={em}>건마다 결제하고</b> 결과를 받아 옵니다.
        가입이나 API 키 없이 쓸 수 있는 곳이 많습니다.
      </p>
      <ul className="space-y-1.5">
        <li>
          <b className={em}>검색 · 웹 본문 추출</b> — Exa 같은 서비스에서 최신 자료를 찾거나 웹페이지
          본문만 깨끗이 가져옵니다.
        </li>
        <li>
          <b className={em}>LLM · 이미지 생성</b> — BlockRun으로 다른 모델을 호출하거나, AiSpace로
          이미지를 만들어 다운로드 안 Kura 폴더에 저장합니다.
        </li>
        <li>
          <b className={em}>저장 · 실시간 데이터 · 테스트넷 연습</b> — Pinata IPFS 업로드, WeatherXM
          기상 조회를 쓰고, Base Sepolia에서는 WeatherXM 테스트넷으로 실제 자금 없이 연습합니다.
        </li>
      </ul>
      <p>
        AI에게 «Kura 서비스 목록 보여 줘»라고 물으면 <b className={em}>list_services</b> 도구로 현재
        네트워크의 검증된 예시 목록을 바로 볼 수 있습니다. 터미널에서는{" "}
        <b className={em}>kura services</b> 명령으로 확인합니다.
      </p>
      <p className="text-ink-500">
        목록의 서비스는 예시일 뿐이며 자동 신뢰나 자동 승인을 주지 않습니다. 값과 네트워크는 바뀔 수
        있으니 402 응답과 승인 창의 금액·주소를 보고 정하십시오.
      </p>
    </div>,
    <div className="space-y-2.5">
      <p>
        Any service that charges over x402 lets the AI <b className={em}>pay per request</b> through
        Kura and bring back the result. Many need no sign-up or API key.
      </p>
      <ul className="space-y-1.5">
        <li>
          <b className={em}>Search &amp; page extraction</b> — query recent sources or pull clean page
          text from services like Exa.
        </li>
        <li>
          <b className={em}>LLMs &amp; images</b> — call models on BlockRun or generate images with
          AiSpace, saved to a Kura folder in Downloads.
        </li>
        <li>
          <b className={em}>Storage, live data &amp; testnet practice</b> — pin files with Pinata IPFS,
          read live WeatherXM stations, or practice without real funds on Base Sepolia with WeatherXM
          Testnet.
        </li>
      </ul>
      <p>
        Ask your AI to list Kura services to inspect verified examples for the active network via{" "}
        <b className={em}>list_services</b>, or run <b className={em}>kura services</b> in your
        terminal.
      </p>
      <p className="text-ink-500">
        Listed services are examples only — they are never auto-trusted or auto-approved. Prices and
        networks can change, so decide from the live 402 response and the approval window.
      </p>
    </div>,
  ),
};

const FUND: HelpSection = {
  id: "fund",
  icon: <ArrowDownLeft size={22} />,
  title: t("지갑 채우기", "Adding money"),
  body: t(
    <div className="space-y-2.5">
      <p>
        결제하려면 지갑에 <b className={em}>USDC</b>(디지털 달러)가 있어야 합니다.{" "}
        <b className={em}>받기</b>를 누르면 지갑 주소와 QR이 나옵니다.
      </p>
      <p>
        거래소나 다른 지갑에서 보낼 때는 <b className={em}>받기 화면에 적힌 네트워크</b>를 그대로
        고르십시오. 다른 네트워크로 보내면 자금을 잃을 수 있습니다.
      </p>
      <p>
        x402 결제는 수수료(가스)를 따로 내지 않습니다. 일반 송금(보내기 화면이나 AI의 송금 요청)에는
        ETH가 조금 듭니다.
      </p>
      <p className="text-ink-500">
        메인넷에서는 설정 → 앱 → 보조 통화에서 통화를 고르면 잔액 아래에 대략 금액이 보입니다.
        테스트넷에서는 받기 화면의 Faucet으로 무료 테스트 코인을 받아 연습할 수 있습니다.
      </p>
    </div>,
    <div className="space-y-2.5">
      <p>
        To pay, the wallet needs <b className={em}>USDC</b>, a digital dollar. Click{" "}
        <b className={em}>Receive</b> to see your address and its QR code.
      </p>
      <p>
        When sending from an exchange or another wallet, pick{" "}
        <b className={em}>the network named on the Receive screen</b>. Sending over a different network
        can lose the funds.
      </p>
      <p>
        x402 payments need no gas from you. Regular transfers, from Send or requested by an AI, need
        a little ETH.
      </p>
      <p className="text-ink-500">
        On mainnet, pick a currency in Settings → App → Secondary currency to see a rough amount under
        your balance. On testnet, the Faucet buttons on the Receive screen give free test coins.
      </p>
    </div>,
  ),
};

const CONNECT: HelpSection = {
  id: "connect",
  icon: <Plug size={22} />,
  title: t("AI 연결", "Connecting an AI"),
  body: t(
    <div className="space-y-2.5">
      <p>
        AI에게 Kura를 <b className={em}>한 번만 등록</b>하면 그다음부터 알아서 붙습니다. 이 등록 방식을
        MCP라고 부릅니다. AI 앱이 지갑 같은 바깥 도구를 쓰는 표준입니다.
      </p>
      <p>
        처음 지갑을 만들 때 환영 투어에서 한 번 묻습니다. 건너뛰었다면 홈 위쪽의{" "}
        <b className={em}>AI 연결 필요</b> 배지를 누르십시오.
      </p>
      <ul className="space-y-1.5">
        <li>
          <b className={em}>Antigravity · Claude Code · Codex · Cursor</b> — «연결» 한 번으로 등록되고,
          AI마다 따로 키를 받습니다. 그래서 어느 AI가 결제를 요청했는지 알 수 있습니다.
        </li>
        <li>
          <b className={em}>Claude 데스크톱</b> — AI 연결 화면에서 «Claude 데스크톱에 연결»을 눌러 키를
          만들고 확장을 설치합니다.
        </li>
      </ul>
      <p>
        배지가 <b className={em}>준비됨</b>이면 더 할 일이 없습니다. Kura가 꺼져 있어도 AI가 결제를 요청할
        때 깨우고, 앱을 옮기거나 업데이트해도 Kura가 등록을 스스로 바로잡습니다.
      </p>
      <p className="text-ink-500">
        다른 MCP 앱도 AI 연결 화면의 «다른 앱»에서 사용자 지정 키를 만들어 붙이면 AI 예산과 프로젝트 예산을
        쓸 수 있습니다. 키 없이 서버 경로만 등록할 수도 있습니다.
      </p>
    </div>,
    <div className="space-y-2.5">
      <p>
        <b className={em}>Register Kura with your AI once</b> and it attaches on its own after that.
        This registration is called MCP, the standard way AI apps reach outside tools like a wallet.
      </p>
      <p>
        The welcome tour asks once when you create the wallet. If you skipped it, click the{" "}
        <b className={em}>Connect an AI</b> badge at the top of Home.
      </p>
      <ul className="space-y-1.5">
        <li>
          <b className={em}>Antigravity · Claude Code · Codex · Cursor</b> — one click of «Connect»
          registers it and gives each AI a key of its own, so you know which AI asked to pay.
        </li>
        <li>
          <b className={em}>Claude Desktop</b> — press «Connect Claude Desktop» on the Connect an AI
          screen to create its key and install the extension.
        </li>
      </ul>
      <p>
        When the badge says <b className={em}>Ready</b>, there's nothing left to do. The AI wakes Kura
        when it needs to pay, and if you move or update the app, Kura fixes the entry itself.
      </p>
      <p className="text-ink-500">
        For other MCP apps, create a custom key under «Other apps» on the Connect an AI screen to use
        AI and project budgets, or register the server path without a key.
      </p>
    </div>,
  ),
};

const FLOW: HelpSection = {
  id: "flow",
  icon: <Stamp size={22} />,
  title: t("결제 승인", "Approving a payment"),
  body: t(
    <ol className="space-y-1.5">
      <li>
        <b className={em}>①</b> AI가 결제를 요청합니다.
      </li>
      <li>
        <b className={em}>②</b> 승인 창이 떠서 <b className={em}>얼마를, 어디로</b> 보내는지 보여 줍니다.
      </li>
      <li>
        <b className={em}>③</b> 비밀번호를 넣고 승인합니다.
      </li>
      <li>
        <b className={em}>④</b> 결제가 실행되고, 결과가 AI에게 돌아갑니다.
      </li>
      <li className="pt-1 text-ink-500">5분 안에 승인하지 않으면 자동으로 거부됩니다.</li>
      <li className="text-ink-500">
        승인 창의 경고는 받는 주소가 아는 주소와 비슷하거나, 외부 응답에서 이어진 결제일 때 등에 뜹니다.
      </li>
    </ol>,
    <ol className="space-y-1.5">
      <li>
        <b className={em}>①</b> The AI asks to pay.
      </li>
      <li>
        <b className={em}>②</b> The approval window shows <b className={em}>how much, and to whom</b>.
      </li>
      <li>
        <b className={em}>③</b> You enter your password and approve.
      </li>
      <li>
        <b className={em}>④</b> The payment goes out, and the result goes back to the AI.
      </li>
      <li className="pt-1 text-ink-500">If you don't approve within five minutes, it's rejected.</li>
      <li className="text-ink-500">
        The approval window warns you when the recipient looks like a known address, or when the
        payment came from an external response, among other cases.
      </li>
    </ol>,
  ),
};

const SAFETY: HelpSection = {
  id: "safety",
  icon: <ShieldCheck size={22} />,
  title: t("안전장치", "What keeps you safe"),
  body: t(
    <ul className="space-y-2">
      <li>
        <b className={em}>비밀번호 승인</b> — 기본으로 모든 결제에 비밀번호를 묻습니다. 자율 결제를 켠
        경우만 예외입니다.
      </li>
      <li>
        <b className={em}>한도</b> — 건당 한도와 하루 한도를 설정에서 정합니다. 넘는 결제는 막습니다.
      </li>
      <li>
        <b className={em}>긴급 잠금</b> — {isWindow ? "왼쪽 메뉴" : "헤더"}의 방패 버튼을 켜면 모든 결제와
        송금을 바로 막습니다.
      </li>
      <li>
        <b className={em}>설정 보호</b> — 한도 같은 중요한 설정은 비밀번호로 서명해 둡니다. 앱 밖에서
        바뀌면 확인할 때까지 결제를 멈춥니다.
      </li>
    </ul>,
    <ul className="space-y-2">
      <li>
        <b className={em}>Password approval</b> — by default every payment asks for your password.
        Autopay is the only exception.
      </li>
      <li>
        <b className={em}>Limits</b> — set a per-payment and a daily limit in Settings. Anything over
        them is blocked.
      </li>
      <li>
        <b className={em}>Emergency lock</b> — the shield button in the{" "}
        {isWindow ? "left rail" : "header"} blocks all payments and transfers at once.
      </li>
      <li>
        <b className={em}>Settings protection</b> — key settings such as limits are signed with your
        password. If they change outside the app, payments pause until you review them.
      </li>
    </ul>,
  ),
};

const BACKUP: HelpSection = {
  id: "backup",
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

export const HELP_SECTIONS: HelpSection[] = [
  WHAT,
  USES,
  FUND,
  CONNECT,
  MANDATE_HELP,
  FLOW,
  SAFETY,
  ...AUTOPAY_HELP,
  HISTORY_HELP,
  BACKUP,
];
