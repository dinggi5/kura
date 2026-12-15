// 인앱 자동 업데이트 — 검사·다운로드·설치.
//
// 보안 정책:
//   1. 자동 실행은 검사까지만 수행하며, 설치는 사용자가 버전과 릴리스 노트를 확인한 뒤 실행한다.
//   2. 웹뷰 capabilities에 `updater:default`를 부여하지 않아 프론트엔드가 이 모듈의 가드를 우회할 수 없다.
//   3. 플러그인이 minisign 서명 검증(tauri.conf.json의 pubkey)을 강제한다.
//   4. 결제 승인 대기 또는 송금 진행 중에는 재시작을 동반하는 설치를 차단한다.

use crate::i18n::{tf, ts};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::{Update, UpdaterExt};

/// 진행률 이벤트 이름(payload: `UpdateProgress`).
const PROGRESS_EVENT: &str = "update://progress";

/// `check_update`가 확인한 업데이트 객체를 `install_update`까지 보관한다.
/// 설치 시 재조회하면 사용자가 승인한 버전과 다른 릴리스가 설치될 수 있으므로 보여준 객체만 사용한다.
#[derive(Default)]
pub(crate) struct PendingUpdate(pub(crate) Mutex<Option<Update>>);

/// 프론트엔드에 전달하는 업데이트 정보.
#[derive(Serialize, Clone)]
pub(crate) struct UpdateInfo {
    pub(crate) version: String,
    pub(crate) current_version: String,
    pub(crate) notes: Option<String>,
    pub(crate) date: Option<String>,
}

#[derive(Serialize, Clone)]
struct UpdateProgress {
    downloaded: u64,
    /// Content-Length 미제공 시 None(불확정 진행 표시).
    total: Option<u64>,
}

/// 새 업데이트를 확인하고 찾은 객체를 `PendingUpdate`에 보관한다.
#[tauri::command]
pub(crate) async fn check_update(
    app: AppHandle,
    state: State<'_, PendingUpdate>,
) -> Result<Option<UpdateInfo>, String> {
    let updater = app.updater().map_err(|e| {
        tf!(
            "업데이트 확인을 준비하지 못했어요: {e}",
            "Couldn't get ready to check for updates: {e}"
        )
    })?;

    let found = updater
        .check()
        .await
        .map_err(|e| tf!("업데이트 확인 실패: {e}", "Couldn't check for updates: {e}"))?;

    // std Mutex 가드를 await 너머로 유지하지 않도록 조회 완료 후 잠근다.
    let mut slot = state
        .0
        .lock()
        .map_err(|_| ts!("업데이트 상태가 깨졌어요", "The update state is broken").to_string())?;
    match found {
        Some(update) => {
            let info = UpdateInfo {
                version: update.version.clone(),
                current_version: update.current_version.clone(),
                notes: update.body.clone(),
                date: update.date.map(|d| d.to_string()),
            };
            *slot = Some(update);
            Ok(Some(info))
        }
        None => {
            // 최신 상태이면 이전 후보를 비운다.
            *slot = None;
            Ok(None)
        }
    }
}

/// 최종 확인을 통과해 설치·재시작 구간에 진입했음을 표시한다(수동 송금·승인 진입 차단용).
static INSTALLING: AtomicBool = AtomicBool::new(false);

pub(crate) fn installing() -> bool {
    INSTALLING.load(Ordering::SeqCst)
}

/// 대기·진행 중인 결제나 수동 송금이 있으면 차단 사유를 반환한다.
fn money_busy() -> Option<&'static str> {
    if crate::ipc::has_pending() || crate::ipc::approval_in_flight() {
        return Some(ts!(
            "처리 중인 결제가 있어요. 먼저 끝낸 뒤 업데이트하세요.",
            "A payment is being handled. Let it finish, then update."
        ));
    }
    if crate::transfer::manual_send_in_flight() {
        return Some(ts!(
            "보내는 중인 송금이 있어요. 끝난 뒤 업데이트하세요.",
            "A transfer is going out. Update once it's done."
        ));
    }
    None
}

/// 보관된 업데이트를 다운로드·설치하고 앱을 재시작한다.
#[tauri::command]
pub(crate) async fn install_update(
    app: AppHandle,
    state: State<'_, PendingUpdate>,
    version: Option<String>,
) -> Result<(), String> {
    // 설치는 앱 재시작으로 끝나므로 결제·송금 진행 중에는 진입을 차단한다.
    if let Some(why) = money_busy() {
        return Err(why.into());
    }

    // await 너머로 락을 잡지 않도록 객체를 꺼내고, 실패 시 재시도할 수 있게 슬롯에 복구한다.
    let update = {
        let mut slot = state.0.lock().map_err(|_| {
            ts!("업데이트 상태가 깨졌어요", "The update state is broken").to_string()
        })?;
        // 사용자가 확인한 버전과 보관된 후보가 일치할 때만 설치를 진행한다.
        if let (Some(want), Some(have)) = (version.as_deref(), slot.as_ref()) {
            if have.version != want {
                return Err(ts!(
                    "그 사이 새 버전을 다시 확인했어요. 업데이트 정보를 다시 확인한 뒤 설치하세요.",
                    "The update was re-checked in the meantime. Check the update details again, then install."
                )
                .into());
            }
        }
        slot.take().ok_or_else(|| {
            ts!(
                "설치할 업데이트가 없어요. 다시 확인해 주세요.",
                "There's no update to install. Check again."
            )
            .to_string()
        })?
    };

    // 다운로드와 설치를 분리해, 다운로드 도중 유입된 결제 요청을 설치 직전에 한 번 더 검사한다.
    let progress_app = app.clone();
    let mut downloaded: u64 = 0;
    let bytes = match update
        .download(
            move |chunk, total| {
                downloaded += chunk as u64;
                // 진행률 이벤트 전송 실패는 무시한다.
                let _ = progress_app.emit(PROGRESS_EVENT, UpdateProgress { downloaded, total });
            },
            || {},
        )
        .await
    {
        Ok(b) => b,
        Err(e) => {
            return Err(restore_slot(
                &state,
                update,
                tf!(
                    "업데이트 내려받기 실패: {e}",
                    "Couldn't download the update: {e}"
                ),
            ))
        }
    };

    // INSTALLING을 먼저 세운 뒤 진행 중인 결제를 재확인한다.
    // 송금 측은 카운터를 올린 뒤 INSTALLING을 읽으므로(transfer::ManualSend) 두 경로가 서로를 놓치지 않는다.
    INSTALLING.store(true, Ordering::SeqCst);
    if let Some(why) = money_busy() {
        INSTALLING.store(false, Ordering::SeqCst);
        return Err(restore_slot(
            &state,
            update,
            tf!(
                "내려받는 사이에 결제가 시작됐어요 — {why}",
                "A payment started while downloading — {why}"
            ),
        ));
    }

    if let Err(e) = update.install(bytes) {
        INSTALLING.store(false, Ordering::SeqCst);
        return Err(restore_slot(
            &state,
            update,
            tf!(
                "업데이트 설치 실패: {e}",
                "Couldn't install the update: {e}"
            ),
        ));
    }

    // 새 번들이 디스크에 설치됐으므로 재시작해 새 버전을 실행한다(restart는 반환하지 않음).
    app.restart()
}

/// 실패한 업데이트 객체를 대기 슬롯에 되돌려 재시도할 수 있게 한다.
fn restore_slot(state: &State<'_, PendingUpdate>, update: Update, msg: String) -> String {
    if let Ok(mut slot) = state.0.lock() {
        *slot = Some(update);
    }
    msg
}

#[cfg(test)]
mod tests {
    use super::*;

    // 대기 슬롯은 초기에 비어 있어야 한다.
    #[test]
    fn pending_update_starts_empty() {
        let p = PendingUpdate::default();
        assert!(p.0.lock().unwrap().is_none());
    }
}
