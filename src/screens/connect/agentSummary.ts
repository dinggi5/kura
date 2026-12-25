// AI 연결 상세 화면 상태별 안내 문구 헬퍼.

import type { AgentId, AgentView } from "@/lib/agentTypes";
import { isOfficialAgent, type AgentState, type Registration } from "@/lib/agents";
import { t } from "@/lib/i18n";

function desktopSummary(state: AgentState, reg: Registration, view: AgentView | null): string {
  if (!reg.tool) {
    return t(
      "Claude 데스크톱 앱이 이 맥에 없습니다. 먼저 설치하고 다시 오십시오.",
      "The Claude Desktop app isn't on this Mac. Install it first, then come back.",
    );
  }
  if (reg.disabled) {
    return t(
      "확장이 설치되어 있지만 꺼져 있습니다. Claude 설정 → 확장 프로그램에서 Kura를 켜십시오.",
      "The extension is installed but turned off. Turn Kura on in Claude's Settings → Extensions.",
    );
  }
  if (state === "keyless") {
    if (!reg.keyed) {
      return t(
        "예전 확장으로 연결되어 있어 키가 없습니다. 확장을 다시 설치하면 이 AI만의 키가 연결됩니다.",
        "Connected with an older extension without a key. Reinstall the extension to link a key for this AI.",
      );
    }
    if (view?.registered && !view.key_file) {
      return t(
        "이 맥에서 키 파일을 찾지 못했거나 손상되었습니다. 확장을 다시 설치하면 새 키를 만들고 연결합니다.",
        "The key file on this Mac is missing or damaged. Reinstall the extension to create and link a new key.",
      );
    }
    if (view?.alive && !view.keyed) {
      return t(
        "실행 중인 Claude 데스크톱이 키를 읽지 못했습니다. Claude 데스크톱을 다시 시작하십시오.",
        "The running Claude Desktop couldn't read its key. Restart Claude Desktop.",
      );
    }
    return t(
      "이 지갑에 등록된 키가 없습니다. 확장을 다시 설치하면 이 AI만의 키를 만듭니다.",
      "No key is registered in this wallet. Reinstall the extension to create a key for this AI.",
    );
  }
  if (state === "live" || state === "set") {
    return t(
      "이 AI의 키로 서명한 요청만 이 AI의 결제로 봅니다.",
      "Only requests signed with this AI's key count as its payments.",
    );
  }
  return t(
    "버튼을 누르면 키를 만들고 Claude 데스크톱에 확장 설치 창을 엽니다. 거기서 «설치»를 누르십시오.",
    "Press the button to create a key and open Claude Desktop's extension installer. Press Install there.",
  );
}

function customSummary(state: AgentState, view: AgentView | null): string {
  if (state === "live" || state === "set") {
    return t(
      "이 AI의 키로 서명한 요청만 이 AI의 결제로 봅니다.",
      "Only requests signed with this AI's key count as its payments.",
    );
  }
  if (view?.registered && !view.key_file) {
    return t(
      "이 맥에서 키 파일을 찾지 못했습니다. 키를 다시 만들면 새로 서명할 수 있습니다.",
      "Couldn't find the key file on this Mac. Recreate the key to sign requests again.",
    );
  }
  if (view?.alive && !view.keyed) {
    return t(
      "실행 중인 AI가 키를 읽지 못했습니다. AI 앱을 다시 시작하십시오.",
      "The running AI couldn't read its key. Restart the AI app.",
    );
  }
  return t(
    "아래 설정 항목을 MCP 클라이언트에 넣으면 이 AI의 키로 연결됩니다.",
    "Add the entry below to your MCP client to connect with this AI's key.",
  );
}

export function agentSummary(id: AgentId, state: AgentState, reg: Registration, view: AgentView | null): string {
  if (id === "claude-desktop") return desktopSummary(state, reg, view);
  if (!isOfficialAgent(id)) return customSummary(state, view);
  if (state === "stale") {
    return t(
      "옛 설치 경로를 가리키고 있습니다. 다시 등록하면 이 앱으로 바로잡습니다.",
      "It points at an older install. Register again to point it at this app.",
    );
  }
  if (state === "keyless") {
    if (reg.keyed && view?.registered && !view.key_file) {
      return t(
        "이 맥에서 키 파일을 찾지 못했거나 손상되었습니다. 다시 등록하면 새 키를 만듭니다.",
        "The key file on this Mac is missing or damaged. Register again to create a new key.",
      );
    }
    return view?.alive && !view.keyed && reg.keyed
      ? t("실행 중인 AI가 키를 읽지 못했습니다. AI를 다시 시작하십시오.", "The running AI couldn't read its key. Restart the AI.")
      : t(
          "키 없이 등록된 연결입니다. 다시 등록하면 이 AI만의 키가 생깁니다.",
          "It's registered without a key. Register again to give this AI a key of its own.",
        );
  }
  if (state === "live" || state === "set") {
    return t("이 AI의 키로 서명한 요청만 이 AI의 결제로 봅니다.", "Only requests signed with this AI's key count as its payments.");
  }
  if (!reg.tool) {
    if (id === "antigravity") {
      return t("이 맥에서 Antigravity를 찾지 못했습니다. 직접 등록할 수도 있습니다.", "Antigravity isn't on this Mac. You can still register it yourself.");
    }
    if (id === "cursor") {
      return t("이 맥에서 Cursor를 찾지 못했습니다. 직접 등록할 수도 있습니다.", "Cursor isn't on this Mac. You can still register it yourself.");
    }
    const cli = id === "codex" ? "codex" : "claude";
    return t(`${cli} 명령을 찾지 못했습니다. 직접 등록할 수도 있습니다.`, `Couldn't find the ${cli} command. You can still register it yourself.`);
  }
  return t("한 번 누르면 등록하고 이 AI만의 키를 만듭니다.", "One press registers it and gives this AI a key of its own.");
}
