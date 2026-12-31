// 격리 워커 자식 프로세스 — 번들 옆 `kura-cli`만 실행하고, 종료 시 손자 프로세스까지 함께 정리한다.
// Unix는 새 프로세스 그룹에 SIGTERM→SIGKILL을, Windows는 Job Object(닫히면 전부 종료)를 쓴다.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;
#[cfg(unix)]
use std::time::Instant;

#[cfg(windows)]
pub(super) const CLI_BIN_NAME: &str = "kura-cli.exe";
#[cfg(not(windows))]
pub(super) const CLI_BIN_NAME: &str = "kura-cli";

#[cfg(unix)]
const POLL: Duration = Duration::from_millis(25);
const DROP_GRACE: Duration = Duration::from_millis(500);

/// 자식 종료 정보. 신호로 끝나면 코드가 없다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ExitInfo {
    pub(super) code: Option<i32>,
}

/// 감독기·1회 실행이 다루는 자식 프로세스. 테스트는 모의 구현을 주입한다.
pub(super) trait ProcessHandle: Send {
    fn pid(&self) -> u32;
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>>;
    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>>;
    fn try_wait(&mut self) -> io::Result<Option<ExitInfo>>;
    /// 유예 안에 스스로 끝나지 않으면 강제로 끝내고 회수한다.
    fn terminate(&mut self, grace: Duration);
}

pub(super) trait ProcessSpawner: Send + Sync {
    fn spawn(&self, args: &[&str]) -> io::Result<Box<dyn ProcessHandle>>;
}

/// 실행 파일과 같은 폴더의 `kura-cli`만 쓴다. `PATH` 검색은 바꿔치기 경로가 되므로 하지 않는다.
pub(super) fn resolve_cli_binary() -> Option<PathBuf> {
    let path = std::env::current_exe().ok()?.parent()?.join(CLI_BIN_NAME);
    std::fs::symlink_metadata(&path)
        .is_ok_and(|m| m.is_file())
        .then_some(path)
}

/// 체인·에이전트 강제 환경변수는 지우고 앱 언어만 넘긴다(앱과 다른 네트워크·키로 도는 일을 막는다).
pub(super) fn build_cli_command(bin: &Path, args: &[&str]) -> Command {
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .env_remove("KURA_CHAIN_ID")
        .env_remove("KURA_AGENT")
        .env("KURA_LANG", crate::i18n::code(crate::i18n::lang()))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

/// 운영 경로의 스포너. 실행할 때마다 바이너리를 다시 확인한다.
pub(super) struct CliSpawner;

impl ProcessSpawner for CliSpawner {
    fn spawn(&self, args: &[&str]) -> io::Result<Box<dyn ProcessHandle>> {
        let bin = resolve_cli_binary()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, CLI_BIN_NAME))?;
        Ok(Box::new(ManagedChild::spawn(build_cli_command(
            &bin, args,
        ))?))
    }
}

/// 수명이 끝나면 프로세스 그룹(또는 Job)째로 정리되는 자식.
pub(super) struct ManagedChild {
    child: Child,
    reaped: bool,
    #[cfg(windows)]
    job: job::JobHandle,
}

impl ManagedChild {
    pub(super) fn spawn(mut cmd: Command) -> io::Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut child = cmd.spawn()?;
        #[cfg(windows)]
        let job = match job::attach(&child) {
            Ok(job) => job,
            Err(e) => {
                // Job에 넣지 못한 자식은 정리 보장이 없으므로 바로 끝낸다.
                let _ = child.kill();
                let _ = child.wait();
                return Err(e);
            }
        };
        Ok(Self {
            child,
            reaped: false,
            #[cfg(windows)]
            job,
        })
    }

    fn kill_tree(&mut self, grace: Duration) {
        #[cfg(unix)]
        {
            let pid = self.child.id();
            signal_group(pid, libc::SIGTERM);
            let deadline = Instant::now() + grace;
            while Instant::now() < deadline {
                match self.child.try_wait() {
                    Ok(Some(_)) => {
                        self.reaped = true;
                        return;
                    }
                    Ok(None) => std::thread::sleep(POLL),
                    Err(_) => break,
                }
            }
            signal_group(pid, libc::SIGKILL);
        }
        #[cfg(windows)]
        {
            let _ = grace;
            self.job.terminate();
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
        self.reaped = true;
    }
}

/// 회수 전 리더 PID만 그룹 ID로 쓴다(회수 전에는 같은 번호가 재사용되지 않는다).
#[cfg(unix)]
fn signal_group(pid: u32, sig: libc::c_int) {
    if pid == 0 || pid > i32::MAX as u32 {
        return;
    }
    // SAFETY: 아직 회수하지 않은 자식이 만든 프로세스 그룹에만 신호를 보낸다.
    unsafe {
        libc::kill(-(pid as libc::pid_t), sig);
    }
}

impl ProcessHandle for ManagedChild {
    fn pid(&self) -> u32 {
        self.child.id()
    }
    fn take_stdout(&mut self) -> Option<Box<dyn Read + Send>> {
        self.child
            .stdout
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>)
    }
    fn take_stderr(&mut self) -> Option<Box<dyn Read + Send>> {
        self.child
            .stderr
            .take()
            .map(|s| Box::new(s) as Box<dyn Read + Send>)
    }
    fn try_wait(&mut self) -> io::Result<Option<ExitInfo>> {
        if self.reaped {
            return Ok(Some(ExitInfo { code: None }));
        }
        let status = self.child.try_wait()?;
        if status.is_some() {
            self.reaped = true;
        }
        Ok(status.map(|s| ExitInfo { code: s.code() }))
    }
    fn terminate(&mut self, grace: Duration) {
        if self.reaped {
            return;
        }
        if let Ok(Some(_)) = self.child.try_wait() {
            self.reaped = true;
            return;
        }
        self.kill_tree(grace);
    }
}

impl Drop for ManagedChild {
    fn drop(&mut self) {
        self.terminate(DROP_GRACE);
    }
}

#[cfg(windows)]
mod job {
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::process::Child;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_BASIC_LIMIT_INFORMATION,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };

    /// 닫히면 안의 프로세스를 모두 끝내는 Job 핸들.
    pub(super) struct JobHandle(HANDLE);

    // SAFETY: 커널 핸들 값일 뿐이며 이 구조체만 소유·해제한다.
    unsafe impl Send for JobHandle {}

    impl JobHandle {
        pub(super) fn terminate(&self) {
            // SAFETY: 살아 있는 Job 핸들이다.
            let _ = unsafe { TerminateJobObject(self.0, 1) };
        }
    }

    impl Drop for JobHandle {
        fn drop(&mut self) {
            // SAFETY: 이 구조체가 소유한 핸들을 한 번만 닫는다.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    pub(super) fn attach(child: &Child) -> io::Result<JobHandle> {
        // SAFETY: 이름 없는 Job을 만들고, 실패하면 null을 돌려받는다.
        let raw = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
        if raw.is_null() {
            return Err(io::Error::last_os_error());
        }
        let job = JobHandle(raw);
        let info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION {
            BasicLimitInformation: JOBOBJECT_BASIC_LIMIT_INFORMATION {
                LimitFlags: JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
                ..Default::default()
            },
            ..Default::default()
        };
        // SAFETY: 크기를 맞춘 구조체 포인터를 넘기고, 자식 핸들은 `child`가 살아 있는 동안만 쓴다.
        let ok = unsafe {
            SetInformationJobObject(
                job.0,
                JobObjectExtendedLimitInformation,
                (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            ) != 0
                && AssignProcessToJobObject(job.0, child.as_raw_handle()) != 0
        };
        if !ok {
            return Err(io::Error::last_os_error());
        }
        Ok(job)
    }
}
