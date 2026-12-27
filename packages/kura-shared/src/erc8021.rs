// ERC-8021 Schema 0 Base Builder Codes 인코더·역방향 디코더 단일 정본.
// 레이아웃(역방향 해석): payload || ascii(codes) || codesLength(1B) || schemaId(0x00, 1B) || marker(16B)

use std::fmt;

/// Kura 공식 Base Builder Code (11바이트 ASCII).
pub const KURA_BUILDER_CODE: &str = "bc_gdvtjrbf";

/// ERC-8021 16바이트 고정 꼬리 마커 (`0x8021` × 8).
pub const ERC8021_MARKER: [u8; 16] = [
    0x80, 0x21, 0x80, 0x21, 0x80, 0x21, 0x80, 0x21, 0x80, 0x21, 0x80, 0x21, 0x80, 0x21, 0x80, 0x21,
];

/// ERC-8021 Schema 0 (Canonical Registry Attribution).
pub const ERC8021_SCHEMA_0: u8 = 0x00;

/// 다중 빌더 코드 구분자(ASCII `,`, `0x2C`).
pub const ERC8021_DELIMITER: u8 = b',';

/// Schema 0 `codesLength`(1바이트)로 표현할 수 있는 최대 바이트 길이.
pub const ERC8021_MAX_CODES_BYTES: usize = u8::MAX as usize;

/// Kura 고정 ERC-8021 Schema 0 접미사 바이트 길이(11 + 1 + 1 + 16 = 29B).
pub const KURA_DATA_SUFFIX_LEN: usize = KURA_BUILDER_CODE.len() + 2 + ERC8021_MARKER.len();

const fn build_kura_suffix() -> [u8; KURA_DATA_SUFFIX_LEN] {
    let code = KURA_BUILDER_CODE.as_bytes();
    assert!(!code.is_empty() && code.len() <= ERC8021_MAX_CODES_BYTES);
    let mut out = [0u8; KURA_DATA_SUFFIX_LEN];
    let mut i = 0;
    while i < code.len() {
        assert!(code[i].is_ascii_graphic() && code[i] != ERC8021_DELIMITER);
        out[i] = code[i];
        i += 1;
    }
    out[code.len()] = code.len() as u8;
    out[code.len() + 1] = ERC8021_SCHEMA_0;
    let mut j = 0;
    while j < ERC8021_MARKER.len() {
        out[code.len() + 2 + j] = ERC8021_MARKER[j];
        j += 1;
    }
    out
}

/// Kura가 직접 제출하는 온체인 트랜잭션 끝에 붙이는 고정 29바이트 ERC-8021 Schema 0 접미사.
pub const KURA_DATA_SUFFIX: [u8; KURA_DATA_SUFFIX_LEN] = build_kura_suffix();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Erc8021Error {
    /// 빈 코드 목록이거나 빈 코드 항목(선행·후행·연속 쉼표 포함).
    EmptyCodes,
    /// 허용 범위(`0x21..=0x7E`, `,` 제외) 밖의 바이트 포함.
    InvalidCodeChar,
    /// 쉼표로 결합한 코드 바이트 길이가 255바이트 초과.
    CodesTooLong,
    /// 끝에 16바이트 `0x8021...8021` 마커가 없음.
    MissingMarker,
    /// 지원하지 않는 Schema ID(현재 Schema 0만 지원).
    UnsupportedSchema(u8),
    /// 스키마·길이 필드 또는 선언된 `codesLength`만큼의 바이트 부족.
    Truncated,
}

impl fmt::Display for Erc8021Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyCodes => f.write_str("ERC-8021 빌더 코드가 비어 있습니다"),
            Self::InvalidCodeChar => f.write_str("ERC-8021 빌더 코드에 허용되지 않은 문자가 있습니다"),
            Self::CodesTooLong => f.write_str("ERC-8021 빌더 코드 길이가 255바이트를 넘습니다"),
            Self::MissingMarker => f.write_str("ERC-8021 마커가 없습니다"),
            Self::UnsupportedSchema(id) => write!(f, "지원하지 않는 ERC-8021 스키마입니다: {id:#04x}"),
            Self::Truncated => f.write_str("ERC-8021 접미사 바이트가 잘렸습니다"),
        }
    }
}

impl std::error::Error for Erc8021Error {}

/// 역방향 디코딩한 ERC-8021 Schema 0 접미사 결과.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedSuffix<'a> {
    /// 접미사를 제거한 앞쪽 원본 calldata.
    pub payload: &'a [u8],
    /// 접미사에서 추출한 빌더 코드 목록.
    pub codes: Vec<&'a str>,
    /// 접미사 전체 바이트 길이(`codesLength + 2 + 16`).
    pub suffix_len: usize,
}

/// 단일 빌더 코드가 쉼표 없는 비공백 7비트 출력 가능 ASCII(`0x21..=0x7E`)인지 검증한다.
pub fn is_valid_code(code: &str) -> bool {
    !code.is_empty()
        && code
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != ERC8021_DELIMITER)
}

/// 하나 이상의 빌더 코드를 ERC-8021 Schema 0 접미사 바이트로 인코딩한다.
pub fn encode_schema0(codes: &[&str]) -> Result<Vec<u8>, Erc8021Error> {
    if codes.is_empty() {
        return Err(Erc8021Error::EmptyCodes);
    }
    let mut joined_len = 0usize;
    for (idx, code) in codes.iter().enumerate() {
        if code.is_empty() {
            return Err(Erc8021Error::EmptyCodes);
        }
        if !code
            .bytes()
            .all(|b| b.is_ascii_graphic() && b != ERC8021_DELIMITER)
        {
            return Err(Erc8021Error::InvalidCodeChar);
        }
        if idx > 0 {
            joined_len = joined_len
                .checked_add(1)
                .ok_or(Erc8021Error::CodesTooLong)?;
        }
        joined_len = joined_len
            .checked_add(code.len())
            .ok_or(Erc8021Error::CodesTooLong)?;
        if joined_len > ERC8021_MAX_CODES_BYTES {
            return Err(Erc8021Error::CodesTooLong);
        }
    }

    let mut out = Vec::with_capacity(joined_len + 2 + ERC8021_MARKER.len());
    for (idx, code) in codes.iter().enumerate() {
        if idx > 0 {
            out.push(ERC8021_DELIMITER);
        }
        out.extend_from_slice(code.as_bytes());
    }
    out.push(joined_len as u8);
    out.push(ERC8021_SCHEMA_0);
    out.extend_from_slice(&ERC8021_MARKER);
    Ok(out)
}

/// calldata 끝에서 역방향으로 ERC-8021 Schema 0 접미사를 디코딩한다.
pub fn decode_schema0_suffix(calldata: &[u8]) -> Result<DecodedSuffix<'_>, Erc8021Error> {
    let before_marker = calldata
        .strip_suffix(&ERC8021_MARKER)
        .ok_or(Erc8021Error::MissingMarker)?;
    let (&schema_id, before_schema) = before_marker
        .split_last()
        .ok_or(Erc8021Error::Truncated)?;
    if schema_id != ERC8021_SCHEMA_0 {
        return Err(Erc8021Error::UnsupportedSchema(schema_id));
    }
    let (&codes_len, before_len) = before_schema
        .split_last()
        .ok_or(Erc8021Error::Truncated)?;
    let codes_len = codes_len as usize;
    if codes_len == 0 {
        return Err(Erc8021Error::EmptyCodes);
    }
    if before_len.len() < codes_len {
        return Err(Erc8021Error::Truncated);
    }
    let (payload, codes_raw) = before_len.split_at(before_len.len() - codes_len);
    let mut codes = Vec::new();
    for segment in codes_raw.split(|&b| b == ERC8021_DELIMITER) {
        if segment.is_empty() {
            return Err(Erc8021Error::EmptyCodes);
        }
        if !segment.iter().all(|b| b.is_ascii_graphic()) {
            return Err(Erc8021Error::InvalidCodeChar);
        }
        let code = std::str::from_utf8(segment).map_err(|_| Erc8021Error::InvalidCodeChar)?;
        codes.push(code);
    }
    Ok(DecodedSuffix {
        payload,
        codes,
        suffix_len: codes_len + 2 + ERC8021_MARKER.len(),
    })
}

/// Kura 고정 ERC-8021 Schema 0 접미사(29바이트)를 반환한다.
pub const fn kura_data_suffix() -> &'static [u8] {
    &KURA_DATA_SUFFIX
}

/// 원본 payload 뒤에 Kura 고정 ERC-8021 접미사를 이어 붙인다.
pub fn append_kura_suffix(payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(payload.len() + KURA_DATA_SUFFIX_LEN);
    out.extend_from_slice(payload);
    out.extend_from_slice(&KURA_DATA_SUFFIX);
    out
}

/// calldata가 정확히 Kura 고정 ERC-8021 접미사로 끝날 때만 앞쪽 payload 슬라이스를 돌려준다.
pub fn strip_kura_suffix(calldata: &[u8]) -> Option<&[u8]> {
    calldata.strip_suffix(&KURA_DATA_SUFFIX)
}
