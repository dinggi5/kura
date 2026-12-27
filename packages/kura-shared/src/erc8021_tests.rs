// ERC-8021 Schema 0 공식 벡터 일치·역방향 디코딩·비정상 입력 거부 단위 테스트.

use crate::erc8021::{
    append_kura_suffix, decode_schema0_suffix, encode_schema0, is_valid_code, kura_data_suffix,
    strip_kura_suffix, DecodedSuffix, Erc8021Error, ERC8021_MARKER, ERC8021_MAX_CODES_BYTES,
    ERC8021_SCHEMA_0, KURA_BUILDER_CODE, KURA_DATA_SUFFIX, KURA_DATA_SUFFIX_LEN,
};

fn to_hex(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(2 + bytes.len() * 2);
    s.push_str("0x");
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(s, "{b:02x}");
    }
    s
}

#[test]
fn kura_builder_code_matches_official_base_dashboard_vector() {
    const EXPECTED_HEX: &str = "0x62635f676476746a7262660b0080218021802180218021802180218021";

    assert_eq!(KURA_BUILDER_CODE, "bc_gdvtjrbf");
    assert_eq!(KURA_DATA_SUFFIX_LEN, 29);
    assert_eq!(KURA_DATA_SUFFIX.len(), 29);
    assert_eq!(kura_data_suffix(), &KURA_DATA_SUFFIX);
    assert_eq!(to_hex(kura_data_suffix()), EXPECTED_HEX);

    let encoded = encode_schema0(&[KURA_BUILDER_CODE]).unwrap();
    assert_eq!(encoded.as_slice(), kura_data_suffix());
    assert_eq!(to_hex(&encoded), EXPECTED_HEX);

    // 추가 calldata 가스: non-zero 28B * 16 + zero 1B * 4 = 452 gas.
    let zero_bytes = KURA_DATA_SUFFIX.iter().filter(|&&b| b == 0).count();
    let nonzero_bytes = KURA_DATA_SUFFIX.len() - zero_bytes;
    assert_eq!((nonzero_bytes, zero_bytes), (28, 1));
    assert_eq!(nonzero_bytes * 16 + zero_bytes * 4, 452);

    let decoded = decode_schema0_suffix(&encoded).unwrap();
    assert_eq!(
        decoded,
        DecodedSuffix {
            payload: &[],
            codes: vec![KURA_BUILDER_CODE],
            suffix_len: 29,
        }
    );
}

#[test]
fn roundtrips_single_and_multiple_codes_with_payload() {
    // 단일 코드 + ERC-20 transfer 크기(68B) payload.
    let payload = [0xab; 68];
    let with_kura = append_kura_suffix(&payload);
    assert_eq!(with_kura.len(), 68 + 29);
    assert_eq!(strip_kura_suffix(&with_kura), Some(payload.as_slice()));
    let decoded = decode_schema0_suffix(&with_kura).unwrap();
    assert_eq!(decoded.payload, payload.as_slice());
    assert_eq!(decoded.codes, vec![KURA_BUILDER_CODE]);
    assert_eq!(decoded.suffix_len, 29);

    // 다중 코드(쉼표 구분).
    let multi_suffix = encode_schema0(&["bc_gdvtjrbf", "baseapp"]).unwrap();
    let mut multi_tx = vec![0xa9, 0x05, 0x9c, 0xbb];
    multi_tx.extend_from_slice(&multi_suffix);
    let decoded_multi = decode_schema0_suffix(&multi_tx).unwrap();
    assert_eq!(decoded_multi.payload, &[0xa9, 0x05, 0x9c, 0xbb]);
    assert_eq!(decoded_multi.codes, vec!["bc_gdvtjrbf", "baseapp"]);
    assert_eq!(decoded_multi.suffix_len, multi_suffix.len());
    assert_eq!(strip_kura_suffix(&multi_tx), None);

    // 최대 길이 경계(정확히 255바이트).
    let max_code = "a".repeat(ERC8021_MAX_CODES_BYTES);
    let max_suffix = encode_schema0(&[max_code.as_str()]).unwrap();
    assert_eq!(max_suffix.len(), 255 + 2 + 16);
    assert_eq!(
        decode_schema0_suffix(&max_suffix).unwrap().codes,
        vec![max_code.as_str()]
    );
}

#[test]
fn encode_rejects_empty_non_ascii_delimiter_and_oversized_codes() {
    assert_eq!(encode_schema0(&[]), Err(Erc8021Error::EmptyCodes));
    assert_eq!(encode_schema0(&[""]), Err(Erc8021Error::EmptyCodes));
    assert_eq!(encode_schema0(&["ok", ""]), Err(Erc8021Error::EmptyCodes));
    assert_eq!(encode_schema0(&["", "ok"]), Err(Erc8021Error::EmptyCodes));

    for bad in [
        "a,b",
        "has space",
        "tab\there",
        "nl\nhere",
        "nul\0byte",
        "del\x7fchar",
        "쿠라",
    ] {
        assert!(!is_valid_code(bad), "{bad:?}");
        assert_eq!(
            encode_schema0(&[bad]),
            Err(Erc8021Error::InvalidCodeChar),
            "{bad:?}"
        );
    }

    let over = "a".repeat(ERC8021_MAX_CODES_BYTES + 1);
    assert_eq!(encode_schema0(&[&over]), Err(Erc8021Error::CodesTooLong));

    // 구분자 쉼표 포함 합계가 256바이트인 경우도 거부한다.
    let part_a = "a".repeat(200);
    let part_b = "b".repeat(55);
    assert_eq!(
        encode_schema0(&[&part_a, &part_b]),
        Err(Erc8021Error::CodesTooLong)
    );
}

#[test]
fn decode_rejects_missing_marker_unsupported_schema_truncation_and_malformed_codes() {
    // 마커 없음 또는 끝 바이트 변조·추가.
    assert_eq!(decode_schema0_suffix(&[]), Err(Erc8021Error::MissingMarker));
    assert_eq!(
        decode_schema0_suffix(&ERC8021_MARKER[..15]),
        Err(Erc8021Error::MissingMarker)
    );
    let mut trailing = KURA_DATA_SUFFIX.to_vec();
    trailing.push(0x00);
    assert_eq!(
        decode_schema0_suffix(&trailing),
        Err(Erc8021Error::MissingMarker)
    );
    assert_eq!(strip_kura_suffix(&trailing), None);

    // 마커만 있거나 schema/len 바이트 부족.
    assert_eq!(
        decode_schema0_suffix(&ERC8021_MARKER),
        Err(Erc8021Error::Truncated)
    );
    let mut schema_only = vec![ERC8021_SCHEMA_0];
    schema_only.extend_from_slice(&ERC8021_MARKER);
    assert_eq!(
        decode_schema0_suffix(&schema_only),
        Err(Erc8021Error::Truncated)
    );

    // 지원하지 않는 Schema ID (Schema 1).
    let mut schema_1 = vec![b'a', 1, 0x01];
    schema_1.extend_from_slice(&ERC8021_MARKER);
    assert_eq!(
        decode_schema0_suffix(&schema_1),
        Err(Erc8021Error::UnsupportedSchema(0x01))
    );

    // codesLength == 0.
    let mut zero_len = vec![0x00, ERC8021_SCHEMA_0];
    zero_len.extend_from_slice(&ERC8021_MARKER);
    assert_eq!(
        decode_schema0_suffix(&zero_len),
        Err(Erc8021Error::EmptyCodes)
    );

    // codesLength가 실제 남은 바이트보다 큼.
    let mut truncated = vec![b'a', b'b', 5, ERC8021_SCHEMA_0];
    truncated.extend_from_slice(&ERC8021_MARKER);
    assert_eq!(
        decode_schema0_suffix(&truncated),
        Err(Erc8021Error::Truncated)
    );

    // 빈 세그먼트(선행·후행·연속 쉼표).
    for raw_codes in [b",a".as_slice(), b"a,", b"a,,b", b","] {
        let mut buf = raw_codes.to_vec();
        buf.push(raw_codes.len() as u8);
        buf.push(ERC8021_SCHEMA_0);
        buf.extend_from_slice(&ERC8021_MARKER);
        assert_eq!(
            decode_schema0_suffix(&buf),
            Err(Erc8021Error::EmptyCodes),
            "{raw_codes:?}"
        );
    }

    // 비ASCII·공백·제어문자 포함.
    for raw_codes in [b"a b".as_slice(), b"a\0b", b"a\x7fb", &[b'a', 0xff]] {
        let mut buf = raw_codes.to_vec();
        buf.push(raw_codes.len() as u8);
        buf.push(ERC8021_SCHEMA_0);
        buf.extend_from_slice(&ERC8021_MARKER);
        assert_eq!(
            decode_schema0_suffix(&buf),
            Err(Erc8021Error::InvalidCodeChar),
            "{raw_codes:?}"
        );
    }
}
