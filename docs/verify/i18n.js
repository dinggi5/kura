// Kura 무서버 결제 검증 페이지 한/영 문구 사전(합니다체 통일).

import { agentLabel, formatUnits } from "./codec.js";

export function short(addr) {
  if (!addr || addr.length <= 14) return addr ?? "";
  return `${addr.slice(0, 8)}…${addr.slice(-6)}`;
}

export function fmtDate(ts, l) {
  return new Date(ts * 1000).toLocaleString(l === "ko" ? "ko-KR" : "en-US", {
    year: "numeric",
    month: "short",
    day: "numeric",
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

export const COPY = {
  ko: {
    pageTitle: "Kura — 결제 검증",
    eyebrow: "Kura 결제 검증",
    title: "결제 검증",
    lede: "Kura 검증 링크나 Base 거래 해시를 붙여 넣으십시오. 서버를 거치지 않고 브라우저가 체인과 서명을 직접 확인합니다.",
    go: "검증",
    loading: "확인 중…",
    placeholder: "검증 링크(#…) 또는 Base 거래 해시(0x…)",
    ariaQuery: "검증 링크 또는 Base 거래 해시",
    ariaNet: "네트워크 선택",
    ariaRpc: "사용자 지정 HTTPS RPC 주소",
    hint: "검증 링크의 # 뒤 데이터(AI 예산 · 조달 영수증)는 이 브라우저 안에서만 해석되며 서버로 전송되지 않습니다.",
    foot1: "이 페이지는 서버가 없습니다. 브라우저는 선택한 Base RPC로만 직접 조회합니다.",
    rpc: "RPC 주소 바꾸기",
    rpcHint: "비워 두면 선택한 네트워크의 공식 Base RPC를 씁니다. https:// 주소만 허용합니다.",
    home: "Kura 홈",
    privacy: "개인정보 처리방침",
    errBadInput: "검증 링크나 66자리 Base 거래 해시(0x…)를 알아볼 수 없습니다.",
    errRpcUrl: "RPC 주소는 인증 정보 없는 https:// 주소여야 합니다.",
    errChainMismatch: "RPC 서버가 고른 네트워크와 다른 체인을 돌려주었습니다.",
    errNotFound: "선택한 네트워크에서 이 거래를 찾지 못했습니다. 네트워크를 바꿔 보십시오.",
    errPending: "아직 블록에 담기지 않았거나 확인 중인 거래입니다. 잠시 뒤 다시 확인하십시오.",
    errRpc: "RPC 서버에 연결하지 못했습니다. 잠시 뒤 다시 시도하거나 RPC 주소를 바꿔 보십시오.",
    stateOk: "✓ 검증됨",
    stateWarn: "일부 확인 못 함",
    stateFail: "✕ 검증 실패",
    testnetBadge: "테스트 네트워크 (Base Sepolia)",
    failSummary: "아래에서 맞지 않는 항목을 확인하십시오.",
    kindLabel: { x402: "x402 정산 (EIP-3009)", usdc: "직접 USDC 송금", eth: "직접 ETH 송금" },
    rows: {
      settled: "체인에서 정산됨",
      payment: "결제 내용",
      mandate: "AI 예산 서명",
      receipt: "조달 영수증",
      link: "결제 ↔ AI 예산 연결",
      scope: "AI 예산 범위 안",
    },
    why: {
      "settled:": (d) =>
        `블록 #${d.blockNumber}` +
        (d.blockTime ? ` · ${fmtDate(d.blockTime, "ko")}` : "") +
        (d.confirmations ? ` · ${d.confirmations}블록 확인` : ""),
      "settled:failed": () => "체인에서 실패(reverted)한 거래입니다 — 금액이 결제되지 않았습니다.",
      "payment:": (d) =>
        `${formatUnits(d.amount, d.decimals)} ${d.token} → ${short(d.payTo)} (${COPY.ko.kindLabel[d.kind]})`,
      "payment:failed": () => "실패한 거래라 결제 내용을 확정하지 않았습니다.",
      "payment:batch": (d) =>
        `한 거래에 x402 정산 ${d.count}건이 함께 들어 있습니다. 특정 결제를 확인하려면 영수증이 담긴 검증 링크를 사용하십시오.`,
      "payment:nonce": () => "이 거래 안에 영수증의 인가 nonce와 일치하는 x402 정산 기록이 없습니다.",
      "payment:self": () => "보낸 주소와 받는 주소가 같은 자기 이체입니다.",
      "payment:unsupported": () => "공식 Base USDC 정산·송금이나 직접 ETH 송금 형태가 아닙니다.",
      "mandate:": (d) => {
        const name = agentLabel(d.body.agent);
        const budget = `${formatUnits(BigInt(d.body.budget), 6)} USDC`;
        const daily = d.body.daily !== "0" ? ` · 하루 ${formatUnits(BigInt(d.body.daily), 6)} USDC` : "";
        const auto = d.body.auto_per_tx ? ` · 자율 건당 ${formatUnits(BigInt(d.body.auto_per_tx), 6)} USDC` : "";
        return `${name} · 총액 ${budget}${daily}${auto} · 지갑 ${short(d.signer)} 서명 일치`;
      },
      "mandate:signature": () => "AI 예산 서명이 맞지 않거나 문서 형식이 손상되었습니다.",
      "mandate:signer": (d) =>
        `AI 예산을 서명한 지갑(${short(d.signer)})과 체인에서 결제한 지갑(${short(d.payer)})이 다릅니다.`,
      "receipt:": (d) => `${d.body.url || "(URL 없음)"} · 응답 SHA-256 ${d.body.sha256.slice(0, 16)}…`,
      "receipt:signature": () => "조달 영수증 서명이 맞지 않거나 문서 형식이 손상되었습니다.",
      "receipt:chain": () => "영수증에 적힌 네트워크가 선택한 네트워크와 다릅니다.",
      "receipt:tx": () => "영수증에 적힌 정산 tx가 조회한 거래 해시와 다릅니다.",
      "receipt:failed": () => "실패한 거래라 영수증을 체인 정산과 대조하지 않았습니다.",
      "receipt:batch": () => "배치 거래 안에 같은 조건의 정산이 여러 건 있어 영수증을 하나로 특정하지 못했습니다.",
      "receipt:not-x402": () => "영수증은 x402 정산에만 붙일 수 있습니다.",
      "receipt:nonce": () => "영수증의 인가 nonce가 체인 정산 로그와 다릅니다.",
      "receipt:terms": () => "영수증의 금액이나 받는 주소가 체인 정산 내용과 다릅니다.",
      "link:receipt-signed": (d) =>
        `지갑이 승인한 AI 예산의 ${agentLabel(d.agent)} 키(${short(d.signer)})가 이 정산의 영수증에 서명했습니다.`,
      "link:agent": () => "AI 예산에 적힌 에이전트 키와 조달 영수증을 서명한 키가 다릅니다.",
      "link:no-receipt": () =>
        "조달 영수증이 없어 이 결제가 AI 예산으로 실행된 결제인지 체인만으로는 연결하지 못했습니다.",
      "link:no-mandate": (d) =>
        `영수증 내용과 체인 사실은 맞지만, AI 예산이 없어 서명 키(${short(d.signer)})를 어느 지갑이 승인했는지 확인하지 못했습니다.`,
      "scope:": () =>
        "허용 판매자 · 기간 · 단건 금액이 모두 AI 예산 안입니다. (누적 사용액은 체인 단독으로 확인하지 않습니다.)",
      "scope:revoked": () => "종료(해지)된 AI 예산입니다.",
      "scope:chain": () => "AI 예산의 네트워크가 선택한 네트워크와 다릅니다.",
      "scope:token": () => "AI 예산은 USDC 결제에만 적용됩니다.",
      "scope:budget": () => "이 결제 한 건이 AI 예산 총액보다 큽니다.",
      "scope:daily": () => "이 결제 한 건이 AI 예산 하루 한도보다 큽니다.",
      "scope:time": () => "블록 시각을 읽지 못해 AI 예산 기간 안인지 확인하지 못했습니다.",
      "scope:before": () => "AI 예산을 서명하기 전 블록에 정산된 결제입니다.",
      "scope:expired": () => "AI 예산 기간이 끝난 뒤 정산된 결제입니다.",
      "scope:seller": () => "AI 예산이 허용한 판매자 목록에 없는 대상입니다.",
      "scope:seller-unknown": () =>
        "허용 판매자가 도메인으로 지정되어 있어 조달 영수증 없이는 판매자 일치 여부를 확인하지 못했습니다.",
    },
    hashTitle: "응답 원본 대조 (선택)",
    hashDesc: "AI가 받은 파일이나 응답 텍스트를 고르면 이 브라우저에서 SHA-256을 계산해 영수증과 대조합니다. 파일은 밖으로 나가지 않습니다.",
    pickFile: "파일 선택",
    pasteToggle: "텍스트 붙여넣기",
    textPlaceholder: "응답 원문 텍스트를 붙여 넣으십시오…",
    checkText: "텍스트 대조",
    hashMatch: (bytes) => `✓ 원본 일치 (${bytes.toLocaleString()} 바이트 · SHA-256 일치)`,
    hashMismatch: (got, bytes) =>
      `✕ 원본과 다릅니다 (계산값 ${got.slice(0, 16)}… · ${bytes.toLocaleString()} 바이트)`,
    hashUnsupported: "이 브라우저 환경(비보안 HTTP 등)에서는 SHA-256 계산을 지원하지 않습니다.",
    details: "자세히 보기",
    d: {
      tx: "정산 tx",
      payer: "보낸 지갑",
      payTo: "받는 주소",
      amount: "금액",
      kind: "결제 방식",
      nonce: "인가 nonce",
      block: "블록",
      time: "블록 시각",
      agent: "AI",
      project: "프로젝트",
      mandate: "AI 예산 ID",
      autoPerTx: "자율 건당 한도",
      url: "리소스 URL",
      sha256: "응답 SHA-256",
      bytes: "응답 크기",
      contentType: "콘텐츠 종류",
      explorer: "Basescan에서 보기 ↗",
    },
  },
  en: {
    pageTitle: "Kura — Payment Verifier",
    eyebrow: "Kura Payment Verifier",
    title: "Verify a payment",
    lede: "Paste a Kura verification link or a Base transaction hash. Your browser checks the chain and signatures directly, with no server.",
    go: "Verify",
    loading: "Checking…",
    placeholder: "Verification link (#…) or Base tx hash (0x…)",
    ariaQuery: "Verification link or Base transaction hash",
    ariaNet: "Select network",
    ariaRpc: "Custom HTTPS RPC URL",
    hint: "Data after # in a verification link (AI budget and receipt) stays in this browser and is never sent to a server.",
    foot1: "This page has no backend. Your browser talks only to the selected Base RPC.",
    rpc: "Change RPC URL",
    rpcHint: "Leave blank to use the official Base RPC for the selected network. Only https:// URLs are allowed.",
    home: "Kura home",
    privacy: "Privacy policy",
    errBadInput: "That does not look like a verification link or a 66-character Base tx hash (0x…).",
    errRpcUrl: "The RPC URL must be a plain https:// URL without credentials.",
    errChainMismatch: "The RPC returned a different chain ID than the selected network.",
    errNotFound: "Transaction not found on this network. Try switching the network.",
    errPending: "This transaction is not yet confirmed in a block. Try again shortly.",
    errRpc: "Could not reach the RPC server. Try again shortly or change the RPC URL.",
    stateOk: "✓ Verified",
    stateWarn: "Partly unverified",
    stateFail: "✕ Verification failed",
    testnetBadge: "Test network (Base Sepolia)",
    failSummary: "See the mismatched item below.",
    kindLabel: { x402: "x402 settlement (EIP-3009)", usdc: "Direct USDC transfer", eth: "Direct ETH transfer" },
    rows: {
      settled: "Settled on-chain",
      payment: "Payment details",
      mandate: "AI budget signature",
      receipt: "Procurement receipt",
      link: "Payment ↔ AI budget",
      scope: "Within AI budget",
    },
    why: {
      "settled:": (d) =>
        `Block #${d.blockNumber}` +
        (d.blockTime ? ` · ${fmtDate(d.blockTime, "en")}` : "") +
        (d.confirmations ? ` · ${d.confirmations} confirmations` : ""),
      "settled:failed": () => "The transaction reverted on-chain — no payment was settled.",
      "payment:": (d) =>
        `${formatUnits(d.amount, d.decimals)} ${d.token} → ${short(d.payTo)} (${COPY.en.kindLabel[d.kind]})`,
      "payment:failed": () => "Payment details were skipped because the transaction failed.",
      "payment:batch": (d) =>
        `This transaction batches ${d.count} x402 settlements. Use a verification link with a receipt to identify one payment.`,
      "payment:nonce": () => "No x402 settlement in this transaction matches the receipt's authorization nonce.",
      "payment:self": () => "Sender and recipient are the same address (self-transfer).",
      "payment:unsupported": () => "Not a standard Base USDC settlement/transfer or direct ETH transfer.",
      "mandate:": (d) => {
        const name = agentLabel(d.body.agent);
        const budget = `${formatUnits(BigInt(d.body.budget), 6)} USDC`;
        const daily = d.body.daily !== "0" ? ` · daily ${formatUnits(BigInt(d.body.daily), 6)} USDC` : "";
        const auto = d.body.auto_per_tx ? ` · autopay ${formatUnits(BigInt(d.body.auto_per_tx), 6)} USDC/tx` : "";
        return `${name} · total ${budget}${daily}${auto} · signed by ${short(d.signer)}`;
      },
      "mandate:signature": () => "The AI budget signature is invalid or the document is malformed.",
      "mandate:signer": (d) =>
        `The AI budget signer (${short(d.signer)}) does not match the paying wallet on-chain (${short(d.payer)}).`,
      "receipt:": (d) => `${d.body.url || "(no URL)"} · SHA-256 ${d.body.sha256.slice(0, 16)}…`,
      "receipt:signature": () => "The procurement receipt signature is invalid or the document is malformed.",
      "receipt:chain": () => "The receipt's chain ID does not match the selected network.",
      "receipt:tx": () => "The receipt's settlement tx does not match the queried transaction.",
      "receipt:failed": () => "Skipped receipt comparison because the transaction reverted.",
      "receipt:batch": () => "Multiple matching settlements exist in this batch transaction, so the receipt could not be pinned to one.",
      "receipt:not-x402": () => "A procurement receipt only applies to x402 settlements.",
      "receipt:nonce": () => "The receipt's authorization nonce does not match the on-chain settlement log.",
      "receipt:terms": () => "The receipt's amount or recipient does not match the on-chain settlement.",
      "link:receipt-signed": (d) =>
        `The ${agentLabel(d.agent)} key (${short(d.signer)}) approved in the AI budget signed this settlement's receipt.`,
      "link:agent": () => "The receipt was not signed by the agent key authorized in the AI budget.",
      "link:no-receipt": () =>
        "Without a procurement receipt, the chain alone cannot tie this payment to the AI budget.",
      "link:no-mandate": (d) =>
        `Receipt matches the chain, but without an AI budget we cannot confirm which wallet authorized key ${short(d.signer)}.`,
      "scope:": () =>
        "Allowed seller, period, and single-payment amount are within the AI budget. (Cumulative spend cannot be proven from one tx alone.)",
      "scope:revoked": () => "This AI budget has been revoked.",
      "scope:chain": () => "The AI budget belongs to a different network.",
      "scope:token": () => "AI budgets only cover USDC payments.",
      "scope:budget": () => "This single payment exceeds the total AI budget.",
      "scope:daily": () => "This single payment exceeds the AI budget's daily limit.",
      "scope:time": () => "Block timestamp was unavailable, so the budget period could not be checked.",
      "scope:before": () => "This payment settled before the AI budget was signed.",
      "scope:expired": () => "This payment settled after the AI budget expired.",
      "scope:seller": () => "This seller is not in the AI budget's allowed list.",
      "scope:seller-unknown": () =>
        "Allowed sellers are restricted by domain, which cannot be checked without a procurement receipt.",
    },
    hashTitle: "Check original response (optional)",
    hashDesc: "Select a file or paste text to compute its SHA-256 locally in this browser and compare it against the receipt. Nothing is uploaded.",
    pickFile: "Choose file",
    pasteToggle: "Paste text",
    textPlaceholder: "Paste the raw response text…",
    checkText: "Compare text",
    hashMatch: (bytes) => `✓ Exact match (${bytes.toLocaleString()} bytes · SHA-256 matches)`,
    hashMismatch: (got, bytes) =>
      `✕ Does not match (got ${got.slice(0, 16)}… · ${bytes.toLocaleString()} bytes)`,
    hashUnsupported: "SHA-256 hashing is unavailable in this browser context (requires HTTPS or localhost).",
    details: "Details",
    d: {
      tx: "Settlement tx",
      payer: "Payer",
      payTo: "Recipient",
      amount: "Amount",
      kind: "Type",
      nonce: "Auth nonce",
      block: "Block",
      time: "Block time",
      agent: "AI",
      project: "Project",
      mandate: "AI budget ID",
      autoPerTx: "Autopay per tx",
      url: "Resource URL",
      sha256: "Response SHA-256",
      bytes: "Response size",
      contentType: "Content-Type",
      explorer: "View on Basescan ↗",
    },
  },
};
