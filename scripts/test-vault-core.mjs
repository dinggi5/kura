// 온체인 금고 순수 도메인 코어(`src/lib/vaultCore.ts`) 단위 테스트.
// Node 20/22/24 모두 동작하도록 저장소 devDep TypeScript 로 트랜스파일해 실행한다.
// 실행: node --test scripts/test-vault-core.mjs

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import ts from "typescript";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "..");
const src = readFileSync(path.join(root, "src/lib/vaultCore.ts"), "utf8");
const js = ts.transpileModule(src, {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
}).outputText;
const core = await import(`data:text/javascript;base64,${Buffer.from(js).toString("base64")}`);

const ADDR_A = "0x1111111111111111111111111111111111111111";
const ADDR_B = "0x2222222222222222222222222222222222222222";
const VAULT = "0x3333333333333333333333333333333333333333";

test("parseVaultErrorCode · extractVaultErrorDetail: 커스텀·보안·손상 오류를 정확히 분류한다", () => {
  assert.equal(
    core.parseVaultErrorCode("SIMULATION_BLOCKED: 1회 충전 한도를 넘습니다. (EXCEEDS_PER_TX_LIMIT)"),
    "EXCEEDS_PER_TX_LIMIT",
  );
  assert.equal(
    core.parseVaultErrorCode("SIMULATION_BLOCKED: 금고 팩토리를 확인하지 못했습니다. (FACTORY_MISMATCH)"),
    "FACTORY_MISMATCH",
  );
  assert.equal(
    core.parseVaultErrorCode("SIMULATION_BLOCKED: 금고가 이 작업을 거부했습니다. (EXECUTION_FAILED)"),
    "EXECUTION_FAILED",
  );
  assert.equal(
    core.parseVaultErrorCode("SIMULATION_BLOCKED: RPC 응답을 검증하지 못했습니다. (MULTICALL_CODE)"),
    "MULTICALL_CODE",
  );
  assert.equal(
    core.parseVaultErrorCode("SIMULATION_BLOCKED: RPC와 선택한 네트워크가 다릅니다. (CHAIN_ID)"),
    "CHAIN_ID",
  );
  assert.equal(
    core.extractVaultErrorDetail("SIMULATION_BLOCKED: 받는 주소가 ETH 를 받지 못했습니다. (ETH_TRANSFER_FAILED)"),
    "받는 주소가 ETH 를 받지 못했습니다.",
  );
  assert.equal(core.extractVaultErrorDetail("raw rpc failure"), null);
  assert.equal(core.parseVaultErrorCode("REVIEW_CHANGED"), "REVIEW_CHANGED");
  assert.equal(
    core.parseVaultErrorCode("EXTERNAL_OWNER_CONFIRMATION_REQUIRED"),
    "EXTERNAL_OWNER_CONFIRMATION_REQUIRED",
  );
  assert.equal(core.parseVaultErrorCode("금고 연결 정보를 읽지 못했습니다."), "STORAGE_CORRUPT");
  assert.equal(core.parseVaultErrorCode("network timeout"), "UNKNOWN");
});

test("canDisconnectOnVaultError · isPendingDeployStale: 복구 경계를 판정한다", () => {
  assert.equal(core.canDisconnectOnVaultError("FACTORY_MISMATCH"), true);
  assert.equal(core.canDisconnectOnVaultError("VAULT_UNAVAILABLE"), true);
  assert.equal(core.canDisconnectOnVaultError("NOT_KURA_VAULT"), true);
  assert.equal(core.canDisconnectOnVaultError("VAULT_TOKEN_MISMATCH"), true);
  assert.equal(core.canDisconnectOnVaultError("STORAGE_CORRUPT"), false);
  assert.equal(core.canDisconnectOnVaultError("UNKNOWN"), false);

  assert.equal(core.isPendingDeployStale(1_000, 1_599), false);
  assert.equal(core.isPendingDeployStale(1_000, 1_600), true);
});

test("vaultStatusToLoadState: 4가지 서버 상태를 상호 배타적 상태 머신으로 사상한다", () => {
  assert.deepEqual(
    core.vaultStatusToLoadState({
      connected: false,
      chainId: 8453,
      factoryAvailable: false,
      factoryAddress: null,
      vault: null,
    }),
    { kind: "unavailable", chainId: 8453 },
  );

  assert.deepEqual(
    core.vaultStatusToLoadState({
      connected: false,
      chainId: 84532,
      factoryAvailable: true,
      factoryAddress: ADDR_A,
      vault: null,
    }),
    { kind: "disconnected", chainId: 84532, factoryAddress: ADDR_A },
  );

  const pending = {
    address: VAULT,
    factory: ADDR_A,
    txHash: `0x${"a".repeat(64)}`,
    connectedAt: 1000,
    failed: false,
  };
  assert.equal(
    core.vaultStatusToLoadState({
      connected: true,
      chainId: 84532,
      factoryAvailable: true,
      factoryAddress: ADDR_A,
      vault: null,
      pendingDeploy: pending,
    }).kind,
    "pending_deploy",
  );
});

test("vaultPreviewExpired: 30초 TTL 및 시계 역행(-5초 초과)을 차단한다", () => {
  const checkedAt = 1_700_000_000;
  assert.equal(core.vaultPreviewExpired({ checkedAt }, checkedAt * 1000), false);
  assert.equal(core.vaultPreviewExpired({ checkedAt }, checkedAt * 1000 + 29_999), false);
  assert.equal(core.vaultPreviewExpired({ checkedAt }, checkedAt * 1000 + 30_000), true);
  assert.equal(core.vaultPreviewExpired({ checkedAt }, checkedAt * 1000 - 4_000), false);
  assert.equal(core.vaultPreviewExpired({ checkedAt }, checkedAt * 1000 - 5_001), true);
});

test("validatePolicyDraft: 컨트랙트와 동일한 경계 규칙을 검증한다", () => {
  const ok = core.validatePolicyDraft(
    {
      spender: ADDR_A,
      destination: ADDR_B,
      perTxLimitUsdc: "0",
      periodLimitUsdc: "100.5",
      periodDurationSecs: 86_400,
      validUntil: null,
    },
    VAULT,
    1_700_000_000,
  );
  assert.equal(ok.ok, true);

  const badLimits = core.validatePolicyDraft(
    {
      spender: ADDR_A,
      destination: VAULT,
      perTxLimitUsdc: "20",
      periodLimitUsdc: "10",
      periodDurationSecs: 0,
      validUntil: 1_700_000_000,
    },
    VAULT,
    1_700_000_000,
  );
  assert.equal(badLimits.ok, false);
  assert.equal(badLimits.errors.destination, "self_destination");
  assert.equal(badLimits.errors.perTxLimitUsdc, "exceeds_period");
  assert.equal(badLimits.errors.periodDurationSecs, "invalid_duration");
  assert.equal(badLimits.errors.validUntil, "invalid_expiry");
});

test("기간 분해·합성 · 만료 판정 · 오류 파싱 · salt 생성", () => {
  assert.equal(core.isVaultPolicyExpired({ validUntil: null, isUnlimitedExpiry: true }, 9_999_999_999), false);
  assert.equal(core.isVaultPolicyExpired({ validUntil: 100, isUnlimitedExpiry: false }, 100), false);
  assert.equal(core.isVaultPolicyExpired({ validUntil: 100, isUnlimitedExpiry: false }, 101), true);

  assert.deepEqual(core.asVaultExecFail({ msg: "fail", unknownHash: "0x123" }), {
    msg: "fail",
    unknownHash: "0x123",
  });
  assert.deepEqual(core.asVaultExecFail("plain"), { msg: "plain", unknownHash: null });

  const salt = core.generateVaultSalt((buf) => buf.fill(0xab));
  assert.equal(salt, `0x${"ab".repeat(32)}`);
  assert.equal(core.isValidVaultSalt(salt), true);

  assert.deepEqual(core.decomposeDurationSecs(86_400), { value: 1, unit: "day" });
  assert.deepEqual(core.decomposeDurationSecs(5_400), { value: 90, unit: "min" });
  assert.deepEqual(core.decomposeDurationSecs(90), { value: 90, unit: "sec" });
  assert.equal(core.composeDurationSecs("90", "min"), 5_400);
  assert.equal(core.composeDurationSecs("0", "hour"), 0);
  assert.equal(core.composeDurationSecs("1.5", "hour"), 0);
});
