use super::*;

// 동시 원자적 쓰기에서도 파일 내용이 섞이지 않아야 한다.
#[test]
fn concurrent_atomic_writes_never_mix() {
    let dir = std::env::temp_dir().join(format!("kura-test-race-{}", std::process::id()));
    let path = dir.join("wallet.enc");
    let a = vec![b'a'; 256 * 1024];
    let b = vec![b'b'; 64 * 1024];
    for _ in 0..40 {
        let (p1, p2) = (path.clone(), path.clone());
        let (a1, b1) = (a.clone(), b.clone());
        let t1 = std::thread::spawn(move || {
            for _ in 0..5 {
                let _ = write_atomic(&p1, &a1);
            }
        });
        let t2 = std::thread::spawn(move || {
            for _ in 0..5 {
                let _ = write_atomic(&p2, &b1);
            }
        });
        t1.join().unwrap();
        t2.join().unwrap();
        let got = fs::read(&path).unwrap();
        assert!(got == a || got == b, "섞인 내용: len={}", got.len());
    }
    let _ = fs::remove_dir_all(&dir);
}

// create_durable은 기존 파일을 덮어쓰지 않고 임시 파일도 남기지 않는다.
#[test]
fn create_durable_never_replaces() {
    let dir = std::env::temp_dir().join(format!("kura-create-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let path = dir.join("wallet.enc");
    create_durable(&path, b"first").unwrap();
    assert!(matches!(
        create_durable(&path, b"second"),
        Err(DurableError::NotWritten(_))
    ));
    assert_eq!(fs::read(&path).unwrap(), b"first");
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    let _ = fs::remove_dir_all(&dir);
}

// 원자적 쓰기의 내용 교체, 임시 파일 정리, 0600/0700 권한을 검증한다.
#[test]
fn write_atomic_roundtrip() {
    let dir = std::env::temp_dir().join(format!("kura-test-{}", std::process::id()));
    let path = dir.join("atomic.json");
    write_atomic(&path, b"one").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "one");
    write_atomic(&path, b"two").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), "two");
    let leftovers = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .count();
    assert_eq!(leftovers, 0);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let fmode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let dmode = fs::metadata(&dir).unwrap().permissions().mode() & 0o777;
        assert_eq!(fmode, 0o600, "파일 권한 0600");
        assert_eq!(dmode, 0o700, "디렉터리 권한 0700");
    }
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn data_dir_label_reflects_active_folder_name() {
    let _kura = test_dir::use_temp("label-kura");
    assert_eq!(get_data_dir_label(), "~/.kura");
    let base = std::env::temp_dir().join(format!("kura-label-legacy-{}", std::process::id()));
    let leg = base.join(".jigap");
    let _ = fs::remove_dir_all(&base);
    fs::create_dir_all(&leg).unwrap();
    assert_eq!(policy::data_dir_label(&leg), "~/.jigap");
    let _ = fs::remove_dir_all(&base);
}

#[test]
fn write_atomic_cleans_tmp_on_rename_failure() {
    let dir = std::env::temp_dir().join(format!("kura-tmp-clean-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let blocked_target = dir.join("is-a-dir");
    fs::create_dir_all(&blocked_target).unwrap();
    assert!(write_atomic(&blocked_target, b"hello").is_err());
    let leftovers = fs::read_dir(&dir)
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
        .count();
    assert_eq!(leftovers, 0, "rename 실패 시 임시 파일이 남으면 안 된다");
    let _ = fs::remove_dir_all(&dir);
}
