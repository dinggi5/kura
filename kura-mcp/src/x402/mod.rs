// x402 HTTP 결제 프로토콜 파싱 및 제출 조립(V1·V2 호환).
//
// 서명은 GUI 프로세스만 수행하며, 이 모듈은 402 요구 해석·필터링·결제 헤더 조립·정산 응답 파싱만 담당한다.
// V1/V2 차이:
//   - V1: 응답 본문 JSON, `maxAmountRequired`, 제출 `X-PAYMENT`, 정산 `X-PAYMENT-RESPONSE`
//   - V2: `payment-required` 헤더(base64 JSON), `amount`, 제출 `PAYMENT-SIGNATURE`, 정산 `PAYMENT-RESPONSE`
//   - V2 제출은 서버의 `resource`·`accepted`를 원시 JSON 그대로 에코해 미지 필드를 보존한다.

use crate::tf;
use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::chain::active_chain;

#[cfg(test)]
mod tests;

/// 지원하는 x402 결제 스킴.
pub const SCHEME: &str = "exact";

/// GUI가 서명해 반환한 EIP-3009 결제 인가(비밀 없음).
#[derive(Serialize, Deserialize, Clone)]
pub struct X402Authorization {
    pub from: String,
    pub to: String,
    pub value: String,
    #[serde(rename = "validAfter")]
    pub valid_after: String,
    #[serde(rename = "validBefore")]
    pub valid_before: String,
    pub nonce: String,
}

#[derive(Serialize, Deserialize, Clone)]
pub struct X402Payment {
    pub signature: String,
    pub authorization: X402Authorization,
}

/// 파싱된 402 결제 요구(V2 에코 시 미지 필드 보존을 위해 원시 JSON 유지).
pub struct PaymentRequired {
    raw: Value,
    /// 프로토콜 버전(누락 시 1).
    pub version: u8,
}

/// `accepts[]`에서 선택한 결제 요구 1건(`raw`는 V2 제출 시 그대로 에코).
pub struct Requirement {
    pub raw: Value,
    pub scheme: String,
    pub network: String,
    /// base unit 금액 문자열(V2 `amount` 또는 V1 `maxAmountRequired`).
    pub amount: String,
    pub pay_to: String,
}

/// 버전별 결제 제출 헤더와 정산 응답 헤더 이름.
pub struct Submission {
    pub header_name: &'static str,
    pub value: String,
    pub response_header: &'static str,
}

/// 네트워크 표기가 활성 체인과 일치하는지 판별한다(V1 단축명·V2 CAIP-2 허용, 빈 값 거부).
fn network_supported(raw: &str, chain: &crate::chain::ChainConfig) -> bool {
    let n = raw.trim();
    if n.is_empty() {
        return false;
    }
    n.eq_ignore_ascii_case(chain.x402_network_v1)
        || n.eq_ignore_ascii_case(chain.x402_network_caip2)
}

/// 요구의 `extra` EIP-712 서명 도메인이 활성 체인 USDC 도메인과 일치하는지 검증한다.
/// scheme·network·asset이 같아도 다른 도메인(예: GatewayWalletBatched)을 요구하는 경우
/// 승인 후 검증 실패를 막기 위해 사전에 걸러낸다. `extra`에 명시된 필드만 검사한다.
fn extra_domain_ok(entry: &Value, chain: &crate::chain::ChainConfig) -> bool {
    let Some(extra) = entry.get("extra") else {
        return true;
    };
    // name·version은 EIP-712 도메인 문자열이므로 대소문자까지 정확히 일치해야 한다.
    if let Some(name) = str_field(extra, "name") {
        if name != chain.usdc_eip712_name {
            return false;
        }
    }
    if let Some(version) = str_field(extra, "version") {
        if version != chain.usdc_eip712_version {
            return false;
        }
    }
    // 주소는 체크섬 대소문자를 무시하고 비교한다.
    if let Some(vc) = str_field(extra, "verifyingContract") {
        if vc.trim().to_lowercase() != chain.usdc_address.to_string().to_lowercase() {
            return false;
        }
    }
    true
}

fn str_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str)
}

/// 표준 페이실리테이터 정산 방식인지 검증한다(`extra.assetTransferMethod`가 없거나 비어 있어야 함).
/// 미지원 전송 방식은 승인 후 실패를 막기 위해 fail-closed로 거부한다.
fn transfer_method_ok(entry: &Value) -> bool {
    entry
        .get("extra")
        .and_then(|x| str_field(x, "assetTransferMethod"))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_none()
}

/// 402 응답에서 결제 요구를 파싱한다(V2 `payment-required` 헤더 우선, 없으면 V1 본문 JSON).
pub fn parse_required(header: Option<&str>, body: &str) -> Result<PaymentRequired, String> {
    let raw: Value = match header.map(str::trim).filter(|s| !s.is_empty()) {
        Some(h) => {
            let bytes = B64.decode(h).map_err(|e| {
                tf!(
                    "payment-required 헤더 base64 디코드 실패: {e}",
                    "Couldn't base64-decode the payment-required header: {e}"
                )
            })?;
            serde_json::from_slice(&bytes).map_err(|e| {
                tf!(
                    "payment-required 헤더 JSON 파싱 실패: {e}",
                    "Couldn't parse the payment-required header as JSON: {e}"
                )
            })?
        }
        None => serde_json::from_str(body).map_err(|e| {
            tf!(
                "402 본문 파싱 실패: {e}",
                "Couldn't parse the 402 body: {e}"
            )
        })?,
    };
    let version = raw.get("x402Version").and_then(Value::as_u64).unwrap_or(1) as u8;
    Ok(PaymentRequired { raw, version })
}

/// 활성 체인 기준으로 처리 가능한 요구(`exact`·USDC·EIP-3009)를 선택한다.
pub fn pick_requirement(pr: &PaymentRequired) -> Result<Requirement, String> {
    pick_requirement_for(pr, &active_chain())
}

/// 지정 체인 스냅샷 기준으로 처리 가능한 요구를 선택한다.
pub fn pick_requirement_for(pr: &PaymentRequired, chain: &crate::chain::ChainConfig) -> Result<Requirement, String> {
    let usdc_lower = chain.usdc_address.to_string().to_lowercase();
    let accepts = pr.raw.get("accepts").and_then(Value::as_array);
    if let Some(list) = accepts {
        for entry in list {
            let scheme = str_field(entry, "scheme").unwrap_or("");
            let network = str_field(entry, "network").unwrap_or("");
            let asset = str_field(entry, "asset").unwrap_or("");
            if !transfer_method_ok(entry) {
                continue; // 미지원 전송 방식
            }
            if scheme.eq_ignore_ascii_case(SCHEME)
                && network_supported(network, chain)
                && asset.to_lowercase() == usdc_lower
                && extra_domain_ok(entry, chain)
            {
                let amount = str_field(entry, "amount")
                    .or_else(|| str_field(entry, "maxAmountRequired"))
                    .unwrap_or("")
                    .to_string();
                return Ok(Requirement {
                    raw: entry.clone(),
                    scheme: scheme.to_string(),
                    network: network.to_string(),
                    amount,
                    pay_to: str_field(entry, "payTo").unwrap_or("").to_string(),
                });
            }
        }
    }
    // 미선택 사유(미지원 전송 방식·서명 도메인 불일치)를 에러 메시지에 포함한다.
    let offered: Vec<String> = accepts
        .map(|l| {
            l.iter()
                .map(|e| {
                    let base = format!(
                        "{}/{}/{}",
                        str_field(e, "scheme").unwrap_or("?"),
                        str_field(e, "network").unwrap_or("?"),
                        str_field(e, "asset").unwrap_or("?")
                    );
                    if !transfer_method_ok(e) {
                        let m = e
                            .get("extra")
                            .and_then(|x| str_field(x, "assetTransferMethod"))
                            .unwrap_or("?");
                        tf!(
                            "{base} (전송 방식 {m} — 지원하지 않는 방식이에요)",
                            "{base} (asset transfer method {m} — not supported by Kura)"
                        )
                    } else if extra_domain_ok(e, chain) {
                        base
                    } else {
                        let name = e
                            .get("extra")
                            .and_then(|x| str_field(x, "name"))
                            .unwrap_or("?");
                        tf!(
                            "{base} (서명 도메인이 {name} — 우리는 USDC 에 서명해요)",
                            "{base} (asks to sign the {name} domain — Kura signs USDC itself)"
                        )
                    }
                })
                .collect()
        })
        .unwrap_or_default();
    Err(tf!(
        "지원하는 결제 요구가 없어요. 우리는 exact 스킴 · {} · 그 체인의 USDC · USDC 자체 서명(EIP-3009)만 지원합니다. 서버 제시: [{}]",
        "No supported payment requirement. Kura supports the exact scheme on {} with that chain's USDC, signed against USDC itself (EIP-3009). Server offered: [{}]",
        chain.x402_network_caip2,
        offered.join(", ")
    ))
}

impl PaymentRequired {
    /// 결제 사유 후보를 추출한다(요구별 `description` 우선, 없으면 V2 `resource.description`).
    pub fn description(&self, req: &Requirement) -> String {
        if let Some(s) = str_field(&req.raw, "description") {
            if !s.trim().is_empty() {
                return s.trim().to_string();
            }
        }
        self.raw
            .get("resource")
            .and_then(|r| r.get("description"))
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    }

    /// 서명된 결제를 버전별 제출 헤더(V2: `PAYMENT-SIGNATURE`, V1: `X-PAYMENT`)로 조립한다.
    pub fn build_submission(
        &self,
        req: &Requirement,
        payment: &X402Payment,
    ) -> Result<Submission, String> {
        let (json, header_name, response_header) = if self.version >= 2 {
            let body = serde_json::json!({
                "x402Version": self.version,
                "resource": self.raw.get("resource").cloned().unwrap_or(Value::Null),
                "accepted": req.raw,
                "payload": payment,
            });
            (body, "PAYMENT-SIGNATURE", "PAYMENT-RESPONSE")
        } else {
            let body = serde_json::json!({
                "x402Version": self.version,
                "scheme": req.scheme,
                "network": req.network,
                "payload": payment,
            });
            (body, "X-PAYMENT", "X-PAYMENT-RESPONSE")
        };
        let bytes = serde_json::to_vec(&json).map_err(|e| {
            tf!(
                "payload 직렬화 실패: {e}",
                "Couldn't serialize the payload: {e}"
            )
        })?;
        Ok(Submission {
            header_name,
            value: B64.encode(bytes),
            response_header,
        })
    }
}

/// base unit 정수 문자열을 USDC 십진수 문자열로 변환한다.
pub fn base_units_to_usdc(base: &str) -> Result<String, String> {
    let dec = active_chain().usdc_decimals as usize;
    let scale = 10u128.pow(dec as u32);
    let n: u128 = base.trim().parse().map_err(|_| {
        tf!(
            "금액 형식 오류: {base}",
            "That amount isn't a valid number: {base}"
        )
    })?;
    let whole = n / scale;
    let frac = n % scale;
    if frac == 0 {
        Ok(whole.to_string())
    } else {
        let s = format!("{whole}.{frac:0width$}", width = dec);
        Ok(s.trim_end_matches('0').trim_end_matches('.').to_string())
    }
}

/// 정산 응답 헤더(base64 JSON)에서 정산 tx 해시(`transaction` 또는 `txHash`)와 성공 여부를 추출한다.
/// - `success != false`: `0x` + 16진수 64자 형식의 tx 해시가 있을 때만 `Some((tx, true))`를 반환한다.
/// - `success == false`: 유효하지 않은 해시는 빈 문자열로 정제해 실패 보고(`Some((tx, false))`)를 보존한다.
pub fn parse_settlement(b64: &str) -> Option<(String, bool)> {
    let bytes = B64.decode(b64.trim()).ok()?;
    let v: Value = serde_json::from_slice(&bytes).ok()?;
    let success = v.get("success").and_then(Value::as_bool).unwrap_or(true);
    let tx = v
        .get("transaction")
        .or_else(|| v.get("txHash"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| is_tx_hash(s))
        .map(str::to_string);
    if success {
        Some((tx?, true))
    } else {
        Some((tx.unwrap_or_default(), false))
    }
}

/// `0x` + 16진수 64자 형식의 tx 해시인지 검증한다.
pub fn is_tx_hash(s: &str) -> bool {
    s.len() == 66 && s.starts_with("0x") && s[2..].bytes().all(|b| b.is_ascii_hexdigit())
}

/// 정산 응답 헤더에 `success: false`가 명시되어 있는지 판별한다(tx 유무와 무관).
pub fn settlement_says_failed(b64: &str) -> bool {
    B64.decode(b64.trim())
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|v| v.get("success").and_then(Value::as_bool))
        == Some(false)
}

/// 서명된 인가 전송 후 무응답 시 이중 결제 방지를 위해 표시하는 안내 문구.
pub fn signed_unknown_notice(err: &str) -> String {
    tf!(
        "서명한 결제 인가를 보냈는데 응답을 받지 못했어요({err}). 서버가 이미 정산했을 수 있습니다 — \
         **다시 요청하면 두 번 결제될 수 있어요.** 다시 시도하기 전에 사용자에게 알리고 지갑 내역(정산 여부)을 확인하세요.",
        "The signed payment authorization was sent but no reply came back ({err}). The server may already have \
         settled it — **asking again may pay twice.** Tell the user and check the wallet history (settlement) before retrying."
    )
}
