// Windows Credential Manager 보안 저장소(CredReadW · CredWriteW · CredDeleteW).
// 현재 로컬 사용자의 DPAPI 자격 증명 저장소에 CRED_PERSIST_LOCAL_MACHINE으로 영속 보관해
// 재부팅 후에도 유지하고 로밍/동기화로 기기 밖을 떠나지 않게 한다.
// 동일 사용자 권한의 다른 프로세스도 접근할 수 있으므로 StoreTier::Legacy로 보고한다.

use super::{StoreTier, StoredItem};
use crate::i18n::ts;
use std::ptr;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_NOT_FOUND};
use windows_sys::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_MAX_CREDENTIAL_BLOB_SIZE,
    CRED_MAX_GENERIC_TARGET_NAME_LENGTH, CRED_PERSIST_LOCAL_MACHINE, CRED_TYPE_GENERIC,
};
use zeroize::{Zeroize, Zeroizing};

const SERVICE: &str = "com.dinggi5.kura";
const USER_NAME: &str = "kura";

fn failed() -> String {
    ts!(
        "기기 보안 저장소에 접근하지 못했습니다.",
        "Couldn't access the device's secure storage."
    )
    .into()
}

/// `com.dinggi5.kura/{account}` 형식의 NUL 종료 UTF-16 대상 이름을 만든다.
/// 빈 계정·내부 NUL·Credential Manager 길이 상한 초과는 호출 전에 차단한다.
fn encode_target(account: &str) -> Result<Vec<u16>, String> {
    if account.is_empty() || account.contains('\0') {
        return Err(failed());
    }
    let full = format!("{SERVICE}/{account}");
    let mut wide: Vec<u16> = full.encode_utf16().collect();
    if wide.len() >= CRED_MAX_GENERIC_TARGET_NAME_LENGTH as usize {
        return Err(failed());
    }
    wide.push(0);
    Ok(wide)
}

fn encode_user_name() -> Vec<u16> {
    USER_NAME.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `CredReadW`가 할당한 `CREDENTIALW` 버퍼를 민감 바이트 소거 뒤 반드시 `CredFree`로 해제하는 가드.
struct CredGuard(*mut CREDENTIALW);

impl Drop for CredGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: CredReadW가 성공해 돌려준 유효한 CREDENTIALW 포인터이며
            // CredentialBlob은 CredFree가 함께 회수하는 동일 힙 블록의 가변 버퍼다.
            unsafe {
                let cred = &*self.0;
                if !cred.CredentialBlob.is_null() && cred.CredentialBlobSize > 0 {
                    let len = (cred.CredentialBlobSize as usize)
                        .min(CRED_MAX_CREDENTIAL_BLOB_SIZE as usize);
                    std::slice::from_raw_parts_mut(cred.CredentialBlob, len).zeroize();
                }
                CredFree(self.0.cast());
            }
        }
    }
}

pub(crate) fn is_protected() -> bool {
    false
}

pub(crate) fn get(account: &str) -> Result<Option<StoredItem>, String> {
    let target = encode_target(account)?;
    let mut ptr: *mut CREDENTIALW = ptr::null_mut();
    // SAFETY: target은 NUL 종료 UTF-16 슬라이스이고 ptr은 유효한 출력 포인터다.
    let ok = unsafe { CredReadW(target.as_ptr(), CRED_TYPE_GENERIC, 0, &mut ptr) };
    if ok == 0 {
        // SAFETY: 직전 Win32 API 실패의 스레드 오류 코드를 읽는다.
        let code = unsafe { GetLastError() };
        return if code == ERROR_NOT_FOUND {
            Ok(None)
        } else {
            Err(failed())
        };
    }
    if ptr.is_null() {
        return Err(failed());
    }
    let guard = CredGuard(ptr);
    // SAFETY: guard가 보유한 non-null CREDENTIALW를 읽기만 한다.
    let cred = unsafe { &*guard.0 };
    let len = cred.CredentialBlobSize as usize;
    if len == 0 {
        return Ok(Some(StoredItem {
            bytes: Vec::new(),
            tier: StoreTier::Legacy,
        }));
    }
    if cred.CredentialBlob.is_null() || len > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
        return Err(failed());
    }
    // SAFETY: len > 0이고 CredentialBlob이 non-null이며 OS가 len 바이트를 채웠다.
    let bytes = unsafe { std::slice::from_raw_parts(cred.CredentialBlob, len).to_vec() };
    Ok(Some(StoredItem {
        bytes,
        tier: StoreTier::Legacy,
    }))
}

pub(crate) fn set(account: &str, bytes: &[u8]) -> Result<(), String> {
    if bytes.len() > CRED_MAX_CREDENTIAL_BLOB_SIZE as usize {
        return Err(failed());
    }
    let mut target = encode_target(account)?;
    let mut user = encode_user_name();
    let mut blob = Zeroizing::new(bytes.to_vec());
    let cred = CREDENTIALW {
        Type: CRED_TYPE_GENERIC,
        TargetName: target.as_mut_ptr(),
        CredentialBlobSize: blob.len() as u32,
        CredentialBlob: if blob.is_empty() {
            ptr::null_mut()
        } else {
            blob.as_mut_ptr()
        },
        Persist: CRED_PERSIST_LOCAL_MACHINE,
        UserName: user.as_mut_ptr(),
        ..Default::default()
    };
    // SAFETY: target·user·blob은 CredWriteW 호출이 끝날 때까지 살아 있다.
    let ok = unsafe { CredWriteW(&cred, 0) };
    if ok == 0 {
        return Err(failed());
    }
    Ok(())
}

pub(crate) fn delete(account: &str) -> Result<(), String> {
    let target = encode_target(account)?;
    // SAFETY: target은 NUL 종료 UTF-16 슬라이스다.
    let ok = unsafe { CredDeleteW(target.as_ptr(), CRED_TYPE_GENERIC, 0) };
    if ok != 0 {
        return Ok(());
    }
    // SAFETY: 직전 Win32 API 실패의 스레드 오류 코드를 읽는다.
    let code = unsafe { GetLastError() };
    if code == ERROR_NOT_FOUND {
        Ok(())
    } else {
        Err(failed())
    }
}
