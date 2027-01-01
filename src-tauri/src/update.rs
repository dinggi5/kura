// 인앱 자동 업데이트 — 검사·다운로드·설치.
//
// 보안 정책:
//   1. 자동 실행은 검사까지만 수행하며, 설치는 사용자가 버전과 릴리스 노트를 확인한 뒤 실행한다.
//   2. 웹뷰 capabilities에 `updater:default`를 부여하지 않아 프론트엔드가 이 모듈의 가드를 우회할 수 없다.
//   3. 플러그인이 minisign 서명 검증(tauri.conf.json의 pubkey)을 강제한다.
//   4. 결제 승인 대기 또는 송금 진행 중에는 재시작을 동반하는 설치를 차단한다.
//   5. 설치 전에 자동화 워커를 내린다. macOS는 설치 뒤 재시작하고, Windows는 설치 프로그램을 띄우며
//      바로 프로세스를 끝내므로 종료 정리를 설치 직전 훅에서 마친다.

use crate::finance::{FinanceOp, FinancePermit, FINANCE_GATE};
use crate::i18n::{tf, ts};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_updater::{Update, Updater, UpdaterExt};

/// 진행률 이벤트 이름(payload: `UpdateProgress`).
const PROGRESS_EVENT: &str = "update://progress";

/// `check_update`가 확인한 업데이트 객체를 `install_update`까지 보관한다.
/// 설치 시 재조회하면 사용자가 승인한 버전과 다른 릴리스가 설치될 수 있으므로 보여준 객체만 사용한다.
#[derive(Default)]
pub(crate) struct PendingUpdate(Arc<Mutex<Candidate<Update>>>);

struct Candidate<T> {
    check_id: u64,
    generation: u64,
    update: Option<T>,
}

impl<T> Default for Candidate<T> {
    fn default() -> Self {
        Self {
            check_id: 0,
            generation: 0,
            update: None,
        }
    }
}

impl<T> Candidate<T> {
    fn start_check(&mut self) -> u64 {
        self.check_id = self.check_id.wrapping_add(1);
        self.check_id
    }

    fn publish(&mut self, id: u64, update: Option<T>) -> Result<(), String> {
        if self.check_id != id {
            return Err(ts!(
                "새 업데이트 확인이 진행 중입니다.",
                "A newer check has started."
            )
            .into());
        }
        self.generation = self.generation.wrapping_add(1);
        self.update = update;
        Ok(())
    }
}

static DOWNLOADING: AtomicBool = AtomicBool::new(false);

struct DownloadGuard;

impl DownloadGuard {
    fn start() -> Result<Self, String> {
        DOWNLOADING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| ts!("이미 업데이트 중입니다.", "An update is in progress.").into())
    }
}

impl Drop for DownloadGuard {
    fn drop(&mut self) {
        DOWNLOADING.store(false, Ordering::Release);
    }
}

// 다운로드 취소나 설치 실패 시 그동안 새로 확인한 후보를 덮어쓰지 않는다.
struct Download<T> {
    slot: Arc<Mutex<Candidate<T>>>,
    generation: u64,
    update: Option<T>,
    _guard: DownloadGuard,
}

impl<T> Drop for Download<T> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.slot.lock() {
            if slot.generation == self.generation {
                slot.update = self.update.take();
            }
        }
    }
}

fn broken() -> String {
    ts!("업데이트 상태가 올바르지 않습니다", "The update state is broken").into()
}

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

/// Windows에서 `install`은 돌아오지 않고 프로세스를 끝낸다. 그 직전에 평소 종료와 같은 정리를 한다.
fn updater(app: &AppHandle) -> tauri_plugin_updater::Result<Updater> {
    let handle = app.clone();
    app.updater_builder()
        .on_before_exit(move || {
            crate::release_runtime();
            handle.cleanup_before_exit();
        })
        .build()
}

/// 새 업데이트를 확인하고 찾은 객체를 `PendingUpdate`에 보관한다.
#[tauri::command]
pub(crate) async fn check_update(
    app: AppHandle,
    state: State<'_, PendingUpdate>,
) -> Result<Option<UpdateInfo>, String> {
    let id = state.0.lock().map_err(|_| broken())?.start_check();
    let updater = updater(&app).map_err(|e| {
        tf!(
            "업데이트 확인을 준비하지 못했습니다: {e}",
            "Couldn't get ready to check for updates: {e}"
        )
    })?;

    let found = updater
        .check()
        .await
        .map_err(|e| tf!("업데이트를 확인하지 못했습니다: {e}", "Couldn't check for updates: {e}"))?;

    let info = found.as_ref().map(|update| UpdateInfo {
        version: update.version.clone(),
        current_version: update.current_version.clone(),
        notes: update.body.clone(),
        date: update.date.map(|d| d.to_string()),
    });
    state.0.lock().map_err(|_| broken())?.publish(id, found)?;
    Ok(info)
}

pub(crate) fn is_installing() -> bool {
    FINANCE_GATE.is_installing_or_restarting()
}

fn busy() -> String {
    ts!(
        "처리 중인 작업이 끝난 뒤 업데이트하십시오.",
        "Finish the current task before updating."
    )
    .into()
}

fn take_candidate(
    state: &PendingUpdate,
    version: Option<&str>,
) -> Result<Download<Update>, String> {
    let guard = DownloadGuard::start()?;
    if crate::transfer::is_sending() {
        return Err(ts!(
            "송금이 끝난 뒤 업데이트하십시오.",
            "Update after the transfer finishes."
        )
        .into());
    }
    if FINANCE_GATE.is_busy() || crate::ipc::has_pending() {
        return Err(busy());
    }
    let mut slot = state.0.lock().map_err(|_| broken())?;
    let update = slot.update.as_ref().ok_or_else(|| {
        ts!(
            "설치할 업데이트가 없습니다. 다시 확인해 주십시오.",
            "There's no update to install. Check again."
        )
        .to_string()
    })?;
    if version.is_some_and(|v| v != update.version) {
        return Err(ts!(
            "업데이트 정보를 다시 확인하십시오.",
            "Check the update details again."
        )
        .into());
    }
    Ok(Download {
        slot: state.0.clone(),
        generation: slot.generation,
        update: slot.update.take(),
        _guard: guard,
    })
}

#[tauri::command]
pub(crate) async fn install_update(
    app: AppHandle,
    state: State<'_, PendingUpdate>,
    version: Option<String>,
) -> Result<(), String> {
    let download = take_candidate(&state, version.as_deref())?;
    let progress_app = app.clone();
    let mut downloaded = 0;
    let bytes = download
        .update
        .as_ref()
        .ok_or_else(broken)?
        .download(
            move |chunk, total| {
                downloaded += chunk as u64;
                let _ = progress_app.emit(PROGRESS_EVENT, UpdateProgress { downloaded, total });
            },
            || {},
        )
        .await
        .map_err(|e| {
            tf!(
                "업데이트를 내려받지 못했습니다: {e}",
                "Couldn't download the update: {e}"
            )
        })?;

    let permit = FINANCE_GATE
        .try_enter(FinanceOp::Install)
        .map_err(|e| e.user_message())?;
    if crate::ipc::has_pending() {
        drop(download);
        return Err(busy());
    }
    // 호출 창이 사라져도 설치가 끝나면 재시작까지 마친다.
    tokio::spawn(install_and_restart(app, download, bytes, permit))
        .await
        .map_err(|e| e.to_string())?
}

async fn install_and_restart(
    app: AppHandle,
    mut download: Download<Update>,
    bytes: Vec<u8>,
    permit: FinancePermit<'static>,
) -> Result<(), String> {
    // 설치 중 워커가 옛 바이너리로 결제를 이어 가지 않도록 먼저 내린다.
    let _ = tokio::task::spawn_blocking(crate::worker::stop_for_update).await;
    let installed = blocking_install(permit, move || {
        let result = download
            .update
            .as_ref()
            .ok_or_else(broken)
            .and_then(|update| {
                update.install(bytes).map_err(|e| {
                    tf!(
                        "업데이트를 설치하지 못했습니다: {e}",
                        "Couldn't install the update: {e}"
                    )
                })
            });
        if result.is_ok() {
            download.update = None;
        }
        drop(download);
        result
    })
    .await;
    let permit = installed.inspect_err(|_| crate::worker::resume_after_failed_update())?;
    FINANCE_GATE
        .commit_restart(permit)
        .map_err(|e| e.user_message())?;
    app.restart()
}

async fn blocking_install(
    permit: FinancePermit<'static>,
    install: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> Result<FinancePermit<'static>, String> {
    let (result, permit) = tokio::task::spawn_blocking(move || (install(), permit))
        .await
        .map_err(|e| e.to_string())?;
    result?;
    Ok(permit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failure_restores_only_the_current_generation() {
        let slot = Arc::new(Mutex::new(Candidate::<u64>::default()));
        assert!(slot.lock().unwrap().update.is_none());
        for newer in [false, true] {
            let mut c = slot.lock().unwrap();
            let id = c.start_check();
            c.publish(id, Some(1)).unwrap();
            let download = Download {
                slot: slot.clone(),
                generation: c.generation,
                update: c.update.take(),
                _guard: DownloadGuard::start().unwrap(),
            };
            assert!(DownloadGuard::start().is_err());
            if newer {
                let next = c.start_check();
                c.publish(next, Some(2)).unwrap();
                assert!(c.publish(id, Some(3)).is_err());
            }
            drop(c);
            drop(download);
            assert_eq!(slot.lock().unwrap().update, Some(if newer { 2 } else { 1 }));
        }
        assert!(DownloadGuard::start().is_ok());
    }

    #[tokio::test]
    async fn cancelling_waiter_cannot_release_a_running_install() {
        let _serial = crate::finance::TEST_GATE.lock().await;
        let permit = FINANCE_GATE.try_enter(FinanceOp::Install).unwrap();
        let (started, ready) = tokio::sync::oneshot::channel();
        let (release, wait) = std::sync::mpsc::channel();
        let waiter = tokio::spawn(blocking_install(permit, move || {
            started.send(()).unwrap();
            wait.recv_timeout(std::time::Duration::from_secs(5))
                .unwrap();
            Err("설치 실패".into())
        }));
        ready.await.unwrap();
        waiter.abort();
        assert!(waiter.await.is_err());
        assert!(is_installing());
        assert!(FINANCE_GATE.try_enter(FinanceOp::ManualSend).is_err());
        assert!(FINANCE_GATE.try_begin_exit().is_err());
        release.send(()).unwrap();
        tokio::time::timeout(std::time::Duration::from_secs(5), async {
            while FINANCE_GATE.is_busy() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .unwrap();
    }
}
