// Windows NTFS DACL 안전성 검사 — 외부 CLI 실행 파일·부모 폴더가 비특권 일반 주체에 쓰기 허용돼 있지 않은지 확인한다.

use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Foundation::{
    LocalFree, ERROR_SUCCESS, GENERIC_ALL, GENERIC_WRITE, HLOCAL,
};
use windows_sys::Win32::Security::Authorization::{GetNamedSecurityInfoW, SE_FILE_OBJECT};
use windows_sys::Win32::Security::{
    AclSizeInformation, CreateWellKnownSid, EqualSid, GetAce, GetAclInformation,
    WinAuthenticatedUserSid, WinBuiltinUsersSid, WinWorldSid, ACCESS_ALLOWED_ACE, ACE_HEADER, ACL,
    ACL_SIZE_INFORMATION, DACL_SECURITY_INFORMATION, INHERIT_ONLY_ACE, PSECURITY_DESCRIPTOR, PSID,
    SECURITY_MAX_SID_SIZE, WELL_KNOWN_SID_TYPE,
};
use windows_sys::Win32::Storage::FileSystem::{
    DELETE, FILE_APPEND_DATA, FILE_DELETE_CHILD, FILE_WRITE_ATTRIBUTES, FILE_WRITE_DATA,
    FILE_WRITE_EA, WRITE_DAC, WRITE_OWNER,
};

const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;

const DANGEROUS_WRITE_MASK: u32 = FILE_WRITE_DATA
    | FILE_APPEND_DATA
    | FILE_WRITE_EA
    | FILE_WRITE_ATTRIBUTES
    | FILE_DELETE_CHILD
    | DELETE
    | WRITE_DAC
    | WRITE_OWNER
    | GENERIC_WRITE
    | GENERIC_ALL;

#[repr(align(8))]
struct SidBuf([u8; SECURITY_MAX_SID_SIZE as usize]);

impl SidBuf {
    fn well_known(kind: WELL_KNOWN_SID_TYPE) -> Option<Self> {
        let mut buf = Self([0u8; SECURITY_MAX_SID_SIZE as usize]);
        let mut size = SECURITY_MAX_SID_SIZE;
        // SAFETY: buf는 SECURITY_MAX_SID_SIZE 바이트이며 8바이트 정렬돼 있다.
        let ok = unsafe {
            CreateWellKnownSid(
                kind,
                std::ptr::null_mut(),
                buf.0.as_mut_ptr().cast(),
                &mut size,
            )
        };
        (ok != 0).then_some(buf)
    }

    fn as_psid(&self) -> PSID {
        self.0.as_ptr().cast_mut().cast()
    }
}

struct SecDescGuard(PSECURITY_DESCRIPTOR);

impl Drop for SecDescGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: GetNamedSecurityInfoW가 할당한 보안 기술자는 LocalFree로 한 번만 해제한다.
            unsafe { LocalFree(self.0 as HLOCAL) };
        }
    }
}

/// 대상 파일 또는 디렉터리의 DACL이 `Everyone`·`Authenticated Users`·`BUILTIN\Users`에 쓰기·수정 권한을 주지 않는지 확인한다.
/// NULL DACL(전체 허용)이나 API 오류는 모두 fail-closed(`false`)로 차단한다.
pub(super) fn is_path_private(path: &Path) -> bool {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: wide는 NUL 종료 UTF-16이며, 반환된 sd는 SecDescGuard가 LocalFree로 해제한다.
    let rc = unsafe {
        GetNamedSecurityInfoW(
            wide.as_ptr(),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut sd,
        )
    };
    let _guard = SecDescGuard(sd);
    if rc != ERROR_SUCCESS || dacl.is_null() {
        return false;
    }

    let mut info = ACL_SIZE_INFORMATION::default();
    // SAFETY: dacl은 _guard가 살아 있는 동안 유효한 ACL 포인터다.
    let ok = unsafe {
        GetAclInformation(
            dacl,
            std::ptr::addr_of_mut!(info).cast(),
            std::mem::size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    };
    if ok == 0 {
        return false;
    }

    let (Some(world), Some(auth), Some(users)) = (
        SidBuf::well_known(WinWorldSid),
        SidBuf::well_known(WinAuthenticatedUserSid),
        SidBuf::well_known(WinBuiltinUsersSid),
    ) else {
        return false;
    };
    let broad = [world, auth, users];

    for idx in 0..info.AceCount {
        let mut ace_ptr: *mut core::ffi::c_void = std::ptr::null_mut();
        // SAFETY: idx < info.AceCount 범위이며 dacl이 유효하다.
        if unsafe { GetAce(dacl, idx, &mut ace_ptr) } == 0 || ace_ptr.is_null() {
            return false;
        }
        // SAFETY: GetAce가 돌려준 유효한 ACE_HEADER 포인터다.
        let header = unsafe { *(ace_ptr as *const ACE_HEADER) };
        if header.AceType != ACCESS_ALLOWED_ACE_TYPE
            || (header.AceFlags as u32 & INHERIT_ONLY_ACE) != 0
        {
            continue;
        }
        if (header.AceSize as usize) < std::mem::size_of::<ACCESS_ALLOWED_ACE>() {
            return false;
        }
        // SAFETY: AceType이 ACCESS_ALLOWED_ACE_TYPE이고 크기가 구조체 이상임을 확인했다.
        // 원시 포인터에서 Mask와 SidStart 오프셋을 직접 계산해 가변 길이 SID의 provenance 경계를 지킨다.
        let mask = unsafe { ace_ptr.cast::<ACCESS_ALLOWED_ACE>().read().Mask };
        if mask & DANGEROUS_WRITE_MASK == 0 {
            continue;
        }
        let sid_off = std::mem::offset_of!(ACCESS_ALLOWED_ACE, SidStart);
        // SAFETY: AceSize >= size_of::<ACCESS_ALLOWED_ACE>() > sid_off 이므로 ACE 버퍼 안이다.
        let ace_sid: PSID = unsafe { ace_ptr.cast::<u8>().add(sid_off).cast() };
        for sid in &broad {
            // SAFETY: ace_sid와 sid 모두 유효한 SID 포인터다.
            if unsafe { EqualSid(ace_sid, sid.as_psid()) } != 0 {
                return false;
            }
        }
    }
    true
}
