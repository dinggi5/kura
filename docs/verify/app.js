// Kura 무서버 결제 검증 화면 제어.
// 판정은 verify.js · rpc.js · codec.js · crypto.js가 수행하고, 여기서는 입력·표시·로컬 SHA-256 대조만 담당한다.
// XSS 방지를 위해 모든 동적 텍스트는 textContent로만 삽입한다.

import { agentLabel, formatUnits, parseInput } from "./codec.js";
import { sha256Hex, utf8 } from "./crypto.js";
import { COPY, fmtDate, short } from "./i18n.js";
import { verifyOnChain } from "./rpc.js";
import { CHAINS } from "./verify.js";

let lang = (navigator.language || "").toLowerCase().startsWith("ko") ? "ko" : "en";
let lastState = null;
let activeRunId = 0;
let activeAbort = null;
let loading = false;
let netOverride = false;

function hashWithNet(frag, chainKey) {
  const sp = new URLSearchParams(frag);
  sp.set("net", chainKey);
  return `#${sp.toString()}`;
}

const $ = (id) => document.getElementById(id);
const el = (tag, cls, text) => {
  const n = document.createElement(tag);
  if (cls) n.className = cls;
  if (text !== undefined) n.textContent = text;
  return n;
};

function applyLang() {
  const T = COPY[lang];
  document.documentElement.lang = lang;
  document.title = T.pageTitle;
  $("lang").textContent = lang === "ko" ? "EN" : "한국어";
  $("q").placeholder = T.placeholder;
  $("q").setAttribute("aria-label", T.ariaQuery);
  $("net").setAttribute("aria-label", T.ariaNet);
  $("rpc").setAttribute("aria-label", T.ariaRpc);
  $("rpc").placeholder = CHAINS[$("net").value]?.rpc ?? CHAINS.mainnet.rpc;
  for (const node of document.querySelectorAll("[data-t]")) {
    const k = node.getAttribute("data-t");
    if (typeof T[k] === "string") node.textContent = T[k];
  }
  if (loading) $("go").textContent = T.loading;
  if (lastState?.kind === "error") renderError(lastState.key);
  else if (lastState?.kind === "result") renderResult(lastState.result);
}

function renderError(key) {
  lastState = { kind: "error", key };
  const T = COPY[lang];
  const out = $("out");
  out.replaceChildren();
  const card = el("div", "head head-fail");
  card.append(el("p", "state fail", T.stateFail));
  card.append(el("p", "sub", T[key] ?? T.errRpc));
  out.append(card);
}

function buildHashBox(receipt) {
  const T = COPY[lang];
  const box = el("div", "hash-box");
  box.append(el("h2", "", T.hashTitle));
  box.append(el("p", "", T.hashDesc));

  const actions = el("div", "hash-actions");
  const fileLabel = el("label", "file-btn", T.pickFile);
  const fileInput = el("input", "file-input");
  fileInput.type = "file";
  fileLabel.append(fileInput);

  const toggleBtn = el("button", "ghost-btn", T.pasteToggle);
  toggleBtn.type = "button";
  actions.append(fileLabel, toggleBtn);
  box.append(actions);

  const textWrap = el("div");
  textWrap.hidden = true;
  const ta = el("textarea", "hash-text");
  ta.rows = 4;
  ta.placeholder = T.textPlaceholder;
  const cmpBtn = el("button", "ghost-btn", T.checkText);
  cmpBtn.type = "button";
  textWrap.append(ta, cmpBtn);
  box.append(textWrap);

  const resEl = el("div", "hash-result");
  box.append(resEl);

  async function compareBytes(bytes) {
    resEl.replaceChildren();
    let digest;
    try {
      digest = await sha256Hex(bytes);
    } catch {
      resEl.append(el("strong", "fail", COPY[lang].hashUnsupported));
      return;
    }
    const cur = COPY[lang];
    const ok = digest === receipt.sha256 && bytes.length === receipt.bytes;
    const msg = ok ? cur.hashMatch(bytes.length) : cur.hashMismatch(digest, bytes.length);
    resEl.append(el("strong", ok ? "ok" : "fail", msg));
    if (!ok) resEl.append(el("span", "mono muted", `SHA-256: ${digest}`));
  }

  fileInput.addEventListener("change", async () => {
    const file = fileInput.files?.[0];
    fileInput.value = "";
    if (!file) return;
    await compareBytes(new Uint8Array(await file.arrayBuffer()));
  });

  toggleBtn.addEventListener("click", () => {
    textWrap.hidden = !textWrap.hidden;
    if (!textWrap.hidden) ta.focus();
  });

  cmpBtn.addEventListener("click", async () => {
    await compareBytes(utf8(ta.value));
  });

  return box;
}

function renderResult(result) {
  lastState = { kind: "result", result };
  const T = COPY[lang];
  const out = $("out");
  out.replaceChildren();

  const { verdict, chain, txFact, mandate, receipt, rows } = result;
  const card = el("div", verdict === "fail" ? "head head-fail" : "head");
  const stateCls = verdict === "ok" ? "ok" : verdict === "fail" ? "fail" : "muted";
  const stateText = verdict === "ok" ? T.stateOk : verdict === "fail" ? T.stateFail : T.stateWarn;
  card.append(el("p", `state ${stateCls}`, stateText));

  if (txFact.succeeded && !txFact.shape && txFact.amount !== null) {
    const amt = `${formatUnits(txFact.amount, txFact.decimals)} ${txFact.token}`;
    card.append(el("p", "who", `${amt} → ${short(txFact.payTo)}`));
    card.append(el("p", "sub mono", `${short(txFact.payer)} → ${txFact.payTo}`));
  } else {
    card.append(el("p", "who", T.failSummary));
  }

  if (chain.testnet) card.append(el("span", "badge", T.testnetBadge));
  out.append(card);

  const list = el("ul", "rows");
  for (const r of rows) {
    const li = el("li");
    const markText = r.status === "ok" ? "✓" : r.status === "fail" ? "✕" : "·";
    const markCls = r.status === "ok" ? "ok" : r.status === "fail" ? "fail" : "muted";
    li.append(el("span", `mark ${markCls}`, markText));
    li.append(el("span", "label", T.rows[r.id] ?? r.id));
    const fn = T.why[`${r.id}:${r.code}`];
    if (fn) li.append(el("span", "detail", fn(r.data)));
    list.append(li);
  }
  out.append(list);

  if (receipt) out.append(buildHashBox(receipt));

  const det = el("details");
  det.append(el("summary", "", T.details));
  const dl = el("dl");
  const addRow = (k, v, mono = false, href = null) => {
    if (!v) return;
    dl.append(el("dt", "", k));
    const dd = el("dd", mono ? "mono" : "");
    if (href) {
      const a = el("a", "", v);
      a.href = href;
      a.target = "_blank";
      a.rel = "noopener noreferrer";
      dd.append(a);
    } else {
      dd.textContent = v;
    }
    dl.append(dd);
  };

  addRow(T.d.tx, txFact.txHash, true, `${chain.explorerTx}${txFact.txHash}`);
  if (txFact.kind) addRow(T.d.kind, T.kindLabel[txFact.kind]);
  if (txFact.payer) addRow(T.d.payer, txFact.payer, true);
  if (txFact.payTo) addRow(T.d.payTo, txFact.payTo, true);
  if (txFact.amount !== null) addRow(T.d.amount, `${formatUnits(txFact.amount, txFact.decimals)} ${txFact.token}`);
  if (txFact.nonce) addRow(T.d.nonce, txFact.nonce, true);
  if (txFact.blockNumber !== null) addRow(T.d.block, `#${txFact.blockNumber}`, true);
  if (txFact.blockTime !== null) addRow(T.d.time, fmtDate(txFact.blockTime, lang));
  if (mandate?.agent || receipt?.agent) {
    const id = mandate?.agent ?? receipt?.agent;
    addRow(T.d.agent, agentLabel(id));
  }
  if (receipt?.project) addRow(T.d.project, receipt.project);
  if (mandate?.id) addRow(T.d.mandate, mandate.id, true);
  if (mandate?.auto_per_tx) addRow(T.d.autoPerTx, `${formatUnits(BigInt(mandate.auto_per_tx), 6)} USDC`);
  if (receipt?.url) addRow(T.d.url, receipt.url, true);
  if (receipt?.sha256) addRow(T.d.sha256, receipt.sha256, true);
  if (receipt) addRow(T.d.bytes, `${receipt.bytes.toLocaleString()} bytes`);
  if (receipt?.content_type) addRow(T.d.contentType, receipt.content_type);
  addRow("", T.d.explorer, false, `${chain.explorerTx}${txFact.txHash}`);

  det.append(dl);
  out.append(det);
}

async function runVerify(rawInput, syncHash = false) {
  activeAbort?.abort();
  const runId = ++activeRunId;
  const ctrl = new AbortController();
  activeAbort = ctrl;

  const parsed = parseInput(rawInput);
  if (!parsed) {
    loading = false;
    $("go").disabled = false;
    $("go").textContent = COPY[lang].go;
    renderError("errBadInput");
    return;
  }
  if (parsed.net && !netOverride) $("net").value = parsed.net;
  const chainKey = $("net").value;
  $("rpc").placeholder = CHAINS[chainKey]?.rpc ?? CHAINS.mainnet.rpc;

  const btn = $("go");
  loading = true;
  btn.disabled = true;
  btn.textContent = COPY[lang].loading;
  try {
    const customRpc = $("rpc").value.trim() || null;
    const res = await verifyOnChain({
      chainKey,
      txHash: parsed.tx,
      mandateNote: parsed.mandate,
      receiptNote: parsed.receipt,
      badMandate: Boolean(parsed.badMandate),
      badReceipt: Boolean(parsed.badReceipt),
      rpcUrl: customRpc,
      signal: ctrl.signal,
    });
    if (runId !== activeRunId || res.error === "aborted") return;
    if (res.error) {
      const map = {
        "rpc-url": "errRpcUrl",
        "chain-mismatch": "errChainMismatch",
        "not-found": "errNotFound",
        pending: "errPending",
      };
      renderError(map[res.error] ?? "errRpc");
    } else {
      renderResult(res.result);
      if (syncHash) {
        const nextHash = parsed.frag
          ? parsed.net === chainKey
            ? `#${parsed.frag}`
            : parsed.net
              ? hashWithNet(parsed.frag, chainKey)
              : `#net=${chainKey}&${parsed.frag}`
          : `#v=1&net=${chainKey}&tx=${parsed.tx}`;
        try {
          history.replaceState(null, "", nextHash);
        } catch {
          // 제한된 iframe 등 History API 불가 환경에서도 검증 결과 표시를 유지한다.
        }
      }
    }
  } catch {
    if (runId !== activeRunId) return;
    renderError("errRpc");
  } finally {
    if (runId === activeRunId) {
      loading = false;
      btn.disabled = false;
      btn.textContent = COPY[lang].go;
    }
  }
}

$("lang").addEventListener("click", () => {
  lang = lang === "ko" ? "en" : "ko";
  applyLang();
});

$("q").addEventListener("input", () => {
  netOverride = false;
});

$("net").addEventListener("change", () => {
  netOverride = true;
  $("rpc").placeholder = CHAINS[$("net").value]?.rpc ?? CHAINS.mainnet.rpc;
});

$("f").addEventListener("submit", (e) => {
  e.preventDefault();
  runVerify($("q").value, true);
});

function loadFromHash() {
  if (!location.hash || location.hash.length < 2) return;
  netOverride = false;
  $("q").value = location.href;
  runVerify(location.hash, false);
}

window.addEventListener("hashchange", loadFromHash);
applyLang();
loadFromHash();
