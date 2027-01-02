// AI 연결 기본 3종(Antigravity · Claude Code · Codex) 설정 편집·판독·후보 탐색·복구 명령과 파일 유틸 단위 테스트.
// 실제 홈 디렉터리와 CLI는 건드리지 않고 임시 디렉터리만 쓴다.

use super::antigravity::{config_with_command, config_with_kura};
use super::claude_code::{
    claude_entry_json, redact_entry_secrets, restore_command as claude_restore, strict_entry_from,
    has_extra_fields, windows_add_command,
};
#[cfg(not(windows))]
use super::claude_code::claude_candidates;
#[cfg(not(windows))]
use super::codex::codex_candidates;
use super::codex::{
    add_args, parse_codex_entry, parse_shell_codex_home, restore_command as codex_restore,
};
#[cfg(not(windows))]
use super::common::is_mcp_bin_name;
use super::common::{dirs_by_version_desc, entry_has_agent, version_key};
#[cfg(unix)]
use super::fsutil::is_trusted_executable;
use super::fsutil::{read_limited, resolve_target_path, write_replace_checked};
#[cfg(unix)]
use super::process::{augmented_path, output_within};
#[cfg(not(windows))]
use super::process::{cli_cmd_head, CHATGPT_BUNDLED_CODEX};
use super::CLIENTS;
use serde_json::{json, Value};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let r: u64 = rand::random();
        let p = std::env::temp_dir().join(format!("kura-connect-{tag}-{r:016x}"));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn mode(p: &Path) -> u32 {
    std::fs::metadata(p).unwrap().permissions().mode() & 0o777
}

#[cfg(unix)]
fn set_mode(p: &Path, m: u32) {
    std::fs::set_permissions(p, std::fs::Permissions::from_mode(m)).unwrap();
}

const MCP: &str = "/Applications/Kura.app/Contents/MacOS/kura-mcp";

// 자동 파일 등록·자가 복구 대상은 기본 3종(Antigravity · Claude Code · Codex)만 포함한다.
#[test]
fn clients_follow_agent_order() {
    let ids: Vec<&str> = CLIENTS.iter().map(|c| c.id()).collect();
    assert_eq!(ids, vec!["antigravity", "claude-code", "codex"]);
    assert_eq!(&kura_shared::agent::AGENT_IDS[..3], ids.as_slice());
}

// 빈 파일은 새 설정으로 만들고, 다른 서버·최상위 키·기존 kura 칸과 env는 보존한다.
#[test]
fn antigravity_config_edit() {
    let fresh: Value =
        serde_json::from_str(&config_with_kura("", Path::new(MCP)).unwrap()).unwrap();
    assert_eq!(fresh["mcpServers"]["kura"]["command"], MCP);
    assert_eq!(fresh["mcpServers"]["kura"]["args"], json!([]));
    assert_eq!(
        fresh["mcpServers"]["kura"]["env"]["KURA_AGENT"],
        "antigravity"
    );

    let old = r#"{"theme":"dark","mcpServers":{"other":{"command":"/x"},
        "kura":{"command":"/old/kura-mcp","args":["--a"],"disabled":false,"env":{"KURA_CHAIN_ID":"84532","KURA_AGENT":"x"}}}}"#;
    let v: Value = serde_json::from_str(&config_with_kura(old, Path::new(MCP)).unwrap()).unwrap();
    assert_eq!(v["theme"], "dark");
    assert_eq!(v["mcpServers"]["other"]["command"], "/x");
    let k = &v["mcpServers"]["kura"];
    assert_eq!(k["command"], MCP);
    assert_eq!(k["args"], json!([]));
    assert_eq!(k["disabled"], false);
    assert_eq!(k["env"]["KURA_CHAIN_ID"], "84532");
    assert_eq!(k["env"]["KURA_AGENT"], "antigravity");
    assert!(entry_has_agent(k, "antigravity"));
}

// 루트·mcpServers가 객체가 아니거나 JSON이 깨졌으면 덮어쓰지 않고 거절한다.
#[test]
fn antigravity_config_rejects_odd_shapes() {
    let mcp = Path::new(MCP);
    assert!(config_with_kura("[]", mcp).is_err());
    assert!(config_with_kura(r#"{"mcpServers":[]}"#, mcp).is_err());
    assert!(config_with_kura(r#"{"mcpServers":"x"}"#, mcp).is_err());
    assert!(config_with_kura("{broken", mcp).is_err());
    assert!(config_with_kura("   \n", mcp).is_ok());
    assert!(config_with_command("[]", mcp).is_err());
}

// 자가 복구는 command만 바꾸고 env·args는 그대로 두며, 항목이 없으면 새로 만들지 않는다.
#[test]
fn antigravity_heal_edit_only_command() {
    let old = r#"{"mcpServers":{"kura":{"command":"/gone/Kura.app/Contents/MacOS/kura-mcp","args":["--x"],"env":{"A":"1"}}}}"#;
    let next = config_with_command(old, Path::new(MCP)).unwrap().unwrap();
    let v: Value = serde_json::from_str(&next).unwrap();
    assert_eq!(v["mcpServers"]["kura"]["command"], MCP);
    assert_eq!(v["mcpServers"]["kura"]["args"], json!(["--x"]));
    assert_eq!(v["mcpServers"]["kura"]["env"], json!({"A":"1"}));
    assert_eq!(
        config_with_command(r#"{"mcpServers":{}}"#, Path::new(MCP)).unwrap(),
        None
    );
    assert_eq!(config_with_command("", Path::new(MCP)).unwrap(), None);
}

// 신규 생성·변경 없는 교체는 성공하고 권한을 유지하며, 그 사이 바뀐 파일은 덮지 않는다.
#[test]
fn write_replace_checked_cas() {
    let dir = TempDir::new("cas");
    let f = dir.0.join("mcp_config.json");
    write_replace_checked(&f, None, "one").unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "one");
    // 이미 있는 파일은 신규 생성으로 덮지 않는다.
    assert!(write_replace_checked(&f, None, "x").is_err());
    #[cfg(unix)]
    set_mode(&f, 0o640);
    write_replace_checked(&f, Some(b"one"), "two").unwrap();
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "two");
    #[cfg(unix)]
    assert_eq!(mode(&f), 0o640);
    // 기대한 옛 내용과 다르면 거절한다.
    assert!(write_replace_checked(&f, Some(b"one"), "three").is_err());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), "two");
    let leftovers = std::fs::read_dir(&dir.0).unwrap().count();
    assert_eq!(leftovers, 1, "임시 파일이 남으면 안 된다");
}

#[test]
fn read_limited_caps_size() {
    let dir = TempDir::new("limit");
    let f = dir.0.join("a");
    std::fs::write(&f, b"12345").unwrap();
    assert_eq!(read_limited(&f, 5).unwrap(), b"12345");
    assert!(read_limited(&f, 4).is_err());
    assert_eq!(
        read_limited(&dir.0.join("none"), 4).unwrap_err().kind(),
        std::io::ErrorKind::NotFound
    );
}

// 실행 비트·전역 쓰기·부모 폴더 권한·절대 경로를 모두 본다.
#[cfg(unix)]
#[test]
fn trusted_executable_rules() {
    let dir = TempDir::new("trust");
    let exe = dir.0.join("claude");
    std::fs::write(&exe, b"#!/bin/sh\n").unwrap();
    set_mode(&exe, 0o755);
    assert!(is_trusted_executable(&exe));
    set_mode(&exe, 0o644);
    assert!(!is_trusted_executable(&exe));
    set_mode(&exe, 0o777);
    assert!(!is_trusted_executable(&exe));
    set_mode(&exe, 0o755);
    assert!(!is_trusted_executable(Path::new("claude")));
    assert!(!is_trusted_executable(&dir.0));
    assert!(!is_trusted_executable(&dir.0.join("none")));

    // 링크가 신뢰 폴더에 있어도 실제 파일이 누구나 쓰는 폴더에 있으면 거절한다.
    let open = dir.0.join("open");
    std::fs::create_dir(&open).unwrap();
    let real = open.join("codex");
    std::fs::write(&real, b"#!/bin/sh\n").unwrap();
    set_mode(&real, 0o755);
    let link = dir.0.join("codex");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    assert!(is_trusted_executable(&link));
    set_mode(&open, 0o777);
    assert!(!is_trusted_executable(&link));
    assert!(!is_trusted_executable(&real));
    set_mode(&open, 0o755);
}

#[test]
fn resolve_target_follows_links() {
    let dir = TempDir::new("link");
    let plain = dir.0.join("plain.json");
    assert_eq!(resolve_target_path(&plain), plain);
    #[cfg(unix)]
    {
        let real = dir.0.join("real.json");
        std::fs::write(&real, b"{}").unwrap();
        let link = dir.0.join("mcp_config.json");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!(
            resolve_target_path(&link),
            std::fs::canonicalize(&real).unwrap()
        );
        let broken = dir.0.join("broken.json");
        std::os::unix::fs::symlink("missing.json", &broken).unwrap();
        assert_eq!(resolve_target_path(&broken), dir.0.join("missing.json"));
    }
}

// 버전 폴더는 숫자 기준 내림차순이며 앞의 v를 무시한다.
#[test]
fn version_dirs_sorted_numerically() {
    let dir = TempDir::new("ver");
    for v in ["2.1.9", "2.1.334", "v9.0.0", "x"] {
        std::fs::create_dir(dir.0.join(v)).unwrap();
    }
    std::fs::write(dir.0.join("3.0.0"), b"file").unwrap();
    let names: Vec<String> = dirs_by_version_desc(&dir.0)
        .iter()
        .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    assert_eq!(names, ["v9.0.0", "2.1.334", "2.1.9", "x"]);
    assert_eq!(version_key(Path::new("/a/v22.1.0")), vec![22, 1, 0]);
    assert!(dirs_by_version_desc(&dir.0.join("none")).is_empty());
}

// 따로 설치한 CLI(로컬 · nvm 최신 버전 · Homebrew · PATH)가 먼저, 데스크톱 내장본은 최신 버전부터 맨 끝에 온다.
#[cfg(not(windows))]
#[test]
fn claude_candidate_order() {
    let home = TempDir::new("claude-home");
    let nvm = home.0.join(".nvm/versions/node");
    std::fs::create_dir_all(nvm.join("v18.19.0")).unwrap();
    std::fs::create_dir_all(nvm.join("v22.1.0")).unwrap();
    let base = home
        .0
        .join("Library/Application Support/Claude/claude-code");
    std::fs::create_dir_all(base.join("2.1.9")).unwrap();
    std::fs::create_dir_all(base.join("2.1.334/bhash")).unwrap();
    std::fs::create_dir_all(base.join("2.1.334/ahash")).unwrap();
    let path = std::env::join_paths(["/custom/bin", "rel/bin"]).unwrap();
    let c = claude_candidates(Some(&home.0), Some(path));
    let s: Vec<String> = c.iter().map(|p| p.to_string_lossy().into_owned()).collect();
    assert_eq!(s[0], home.0.join(".local/bin/claude").to_string_lossy());
    assert_eq!(s[1], home.0.join(".claude/local/claude").to_string_lossy());
    assert_eq!(c[2], nvm.join("v22.1.0/bin/claude"));
    assert_eq!(c[3], nvm.join("v18.19.0/bin/claude"));
    assert_eq!(s[4], "/opt/homebrew/bin/claude");
    assert_eq!(s[5], "/usr/local/bin/claude");
    assert_eq!(s[6], "/custom/bin/claude");
    assert!(!s.iter().any(|p| p.starts_with("rel/")));
    assert_eq!(
        c[7],
        base.join("2.1.334/ahash/claude.app/Contents/MacOS/claude")
    );
    assert_eq!(
        c[8],
        base.join("2.1.334/bhash/claude.app/Contents/MacOS/claude")
    );
    assert_eq!(c[9], base.join("2.1.334/claude"));
    assert_eq!(c[10], base.join("2.1.9/claude"));
    assert_eq!(c.len(), 11);
}

// nvm 최신 버전 → Homebrew → PATH → ChatGPT 내장본 순서.
#[cfg(not(windows))]
#[test]
fn codex_candidate_order() {
    let home = TempDir::new("codex-home");
    let nvm = home.0.join(".nvm/versions/node");
    std::fs::create_dir_all(nvm.join("v9.11.2")).unwrap();
    std::fs::create_dir_all(nvm.join("v22.1.0")).unwrap();
    let path = std::env::join_paths(["/p/bin", "./rel"]).unwrap();
    let c = codex_candidates(Some(&home.0), Some(path));
    assert_eq!(c[0], home.0.join(".local/bin/codex"));
    assert_eq!(c[1], nvm.join("v22.1.0/bin/codex"));
    assert_eq!(c[2], nvm.join("v9.11.2/bin/codex"));
    assert_eq!(c[3], PathBuf::from("/opt/homebrew/bin/codex"));
    assert_eq!(c[4], PathBuf::from("/usr/local/bin/codex"));
    assert_eq!(c[5], PathBuf::from("/p/bin/codex"));
    assert_eq!(
        c[6],
        PathBuf::from("/Applications").join(CHATGPT_BUNDLED_CODEX)
    );
    assert_eq!(
        c[7],
        home.0.join("Applications").join(CHATGPT_BUNDLED_CODEX)
    );
    assert_eq!(c.len(), 8);
}

// 표 머리·하위 env 표·인라인 표·점 표기 키를 모두 같은 구조로 읽는다.
#[test]
fn codex_entry_shapes() {
    let table = r#"
# 주석 [mcp_servers.kura]
[mcp_servers.other]
command = "/x"

[mcp_servers.kura]
command = "/Applications/Kura.app/Contents/MacOS/kura-mcp" # 끝 주석

[mcp_servers.kura.env]
KURA_AGENT = "codex"
KURA_CHAIN_ID = "84532"
API_TOKEN = "s3cret"
"#;
    let e = parse_codex_entry(table).unwrap().unwrap();
    assert_eq!(e.command.as_deref(), Some(MCP));
    assert!(e.keyed);
    assert_eq!(
        e.extra_env,
        vec![
            ("KURA_CHAIN_ID".into(), "84532".into()),
            ("API_TOKEN".into(), "s3cret".into())
        ]
    );
    assert!(!e.lossy);

    let inline = "[mcp_servers.\"kura\"]\ncommand = '/a/kura-mcp'\nargs = []\nenv = { KURA_AGENT = \"codex\", NO_PROXY = \"a,b\" }\n";
    let e = parse_codex_entry(inline).unwrap().unwrap();
    assert_eq!(e.command.as_deref(), Some("/a/kura-mcp"));
    assert!(e.keyed);
    assert_eq!(e.extra_env, vec![("NO_PROXY".into(), "a,b".into())]);
    assert!(!e.lossy);

    let dotted =
        "[mcp_servers.kura]\ncommand = \"/a/kura-mcp\"\nenv.KURA_AGENT = \"claude-code\"\n";
    let e = parse_codex_entry(dotted).unwrap().unwrap();
    assert!(!e.keyed);
    assert!(e.extra_env.is_empty());

    let root_inline = "mcp_servers = { kura = { command = \"/a/kura-mcp\" } }\n";
    assert_eq!(
        parse_codex_entry(root_inline)
            .unwrap()
            .unwrap()
            .command
            .as_deref(),
        Some("/a/kura-mcp")
    );
}

// 깨진 TOML은 Err, 항목 없음은 None, 표가 아닌 kura는 command 없는 항목이다.
#[test]
fn codex_entry_edge_cases() {
    assert!(parse_codex_entry("[mcp_servers.kura\ncommand=").is_err());
    assert_eq!(parse_codex_entry("").unwrap(), None);
    assert_eq!(
        parse_codex_entry("[mcp_servers.other]\ncommand=\"/x\"\n").unwrap(),
        None
    );
    let odd = parse_codex_entry("[mcp_servers]\nkura = \"x\"\n")
        .unwrap()
        .unwrap();
    assert_eq!(odd.command, None);
    let no_cmd = parse_codex_entry("[mcp_servers.kura]\nurl = \"https://x\"\n")
        .unwrap()
        .unwrap();
    assert_eq!(no_cmd.command, None);
    assert!(no_cmd.lossy);
}

// CLI 재등록으로 옮길 수 없는 칸이 있으면 lossy로 표시한다.
#[test]
fn codex_entry_lossy_marks() {
    let lossy = |t: &str| parse_codex_entry(t).unwrap().unwrap().lossy;
    assert!(lossy(
        "[mcp_servers.kura]\ncommand=\"/a/kura-mcp\"\nargs=[\"--x\"]\n"
    ));
    assert!(lossy(
        "[mcp_servers.kura]\ncommand=\"/a/kura-mcp\"\nenabled=false\n"
    ));
    assert!(lossy(
        "[mcp_servers.kura]\ncommand=\"/a/kura-mcp\"\nstartup_timeout_sec=30\n"
    ));
    assert!(lossy(
        "[mcp_servers.kura]\ncommand=\"/a/kura-mcp\"\nenv={ N = 1 }\n"
    ));
    assert!(lossy(
        "[mcp_servers.kura]\ncommand=\"/a/kura-mcp\"\nenv={ \"BAD KEY\" = \"1\" }\n"
    ));
    assert!(lossy(
        "[mcp_servers.kura]\ncommand=\"/a/kura-mcp\"\nenv=\"x\"\n"
    ));
    assert!(!lossy(
        "[mcp_servers.kura]\ncommand=\"/a/kura-mcp\"\nargs=[]\n"
    ));
}

// codex mcp add 인자는 KURA_AGENT를 맨 앞에, 기존 env를 이어서, 마지막에 `-- <경로>`를 둔다.
#[test]
fn codex_add_args_shape() {
    let env = vec![("KURA_CHAIN_ID".to_string(), "84532".to_string())];
    let a: Vec<String> = add_args(true, &env, Path::new(MCP))
        .into_iter()
        .map(|s| s.to_string_lossy().into_owned())
        .collect();
    assert_eq!(
        a,
        [
            "mcp",
            "add",
            "kura",
            "--env",
            "KURA_AGENT=codex",
            "--env",
            "KURA_CHAIN_ID=84532",
            "--",
            MCP
        ]
    );
    let b = add_args(false, &[], Path::new("/a b/kura-mcp"));
    assert_eq!(b.len(), 5);
    assert_eq!(b[4], "/a b/kura-mcp");
}

// 복구 명령은 공개 설정만 값을 보이고 나머지는 가리며, 경로를 셸 인용한다.
#[test]
fn codex_restore_command_redacts() {
    let env = vec![
        ("KURA_CHAIN_ID".to_string(), "84532".to_string()),
        ("API_TOKEN".to_string(), "s3cret".to_string()),
    ];
    let cmd = codex_restore("codex", true, &env, "/it's/kura-mcp").unwrap();
    #[cfg(windows)]
    assert_eq!(
        cmd,
        r#"codex mcp add kura --env KURA_AGENT=codex --env "KURA_CHAIN_ID=84532" --env "API_TOKEN=<VALUE>" -- "/it's/kura-mcp""#
    );
    #[cfg(not(windows))]
    assert_eq!(
        cmd,
        r#"codex mcp add kura --env KURA_AGENT=codex --env 'KURA_CHAIN_ID=84532' --env 'API_TOKEN=<VALUE>' -- '/it'\''s/kura-mcp'"#
    );
    assert!(!cmd.contains("s3cret"));
    #[cfg(not(windows))]
    assert_eq!(
        codex_restore("codex", false, &[], "/a").as_deref(),
        Some("codex mcp add kura -- '/a'")
    );
}

#[test]
fn shell_codex_home_parsing() {
    assert_eq!(
        parse_shell_codex_home(
            "rc noise\n__KURA_CODEX_HOME__/Users/a/.codex2__KURA_CODEX_HOME__tail"
        ),
        Some("/Users/a/.codex2".into())
    );
    assert_eq!(
        parse_shell_codex_home("__KURA_CODEX_HOME____KURA_CODEX_HOME__"),
        None
    );
    assert_eq!(parse_shell_codex_home("__KURA_CODEX_HOME__/x"), None);
    assert_eq!(parse_shell_codex_home(""), None);
}

// Claude Code 등록 JSON은 기존 env를 두고 KURA_AGENT만 넣는다.
#[test]
fn claude_entry_json_keeps_env() {
    let old = json!({"type":"stdio","command":"/old/kura-mcp","args":["--x"],"env":{"KURA_CHAIN_ID":"8453","KURA_AGENT":"codex"}});
    let v: Value = serde_json::from_str(&claude_entry_json(Path::new(MCP), Some(&old))).unwrap();
    assert_eq!(
        v,
        json!({"type":"stdio","command":MCP,"args":[],"env":{"KURA_CHAIN_ID":"8453","KURA_AGENT":"claude-code"}})
    );
    let fresh: Value = serde_json::from_str(&claude_entry_json(Path::new(MCP), None)).unwrap();
    assert_eq!(fresh["env"], json!({"KURA_AGENT":"claude-code"}));
    assert!(entry_has_agent(&fresh, "claude-code"));
    assert!(!entry_has_agent(&fresh, "codex"));
}

// 엄격 판독은 깨진 JSON에서 멈추고 null·부재는 None이다.
#[test]
fn claude_strict_entry() {
    assert!(strict_entry_from("{broken").is_err());
    assert_eq!(strict_entry_from("{}").unwrap(), None);
    assert_eq!(
        strict_entry_from(r#"{"mcpServers":{"kura":null}}"#).unwrap(),
        None
    );
    assert_eq!(
        strict_entry_from(r#"{"mcpServers":{"kura":{"command":"/a"}}}"#).unwrap(),
        Some(json!({"command":"/a"}))
    );
}

// 복구 명령은 공개 설정 외 env·headers·토큰 섞인 URL을 가린다.
#[test]
fn claude_restore_redacts_secrets() {
    let entry = json!({"command":"/a/kura-mcp","env":{"KURA_AGENT":"claude-code","KURA_LANG":"ko","TOKEN":"abc"}});
    let (safe, redacted) = redact_entry_secrets(&entry);
    assert!(redacted);
    assert_eq!(safe["env"]["TOKEN"], "<REDACTED>");
    assert_eq!(safe["env"]["KURA_LANG"], "ko");
    assert_eq!(safe["env"]["KURA_AGENT"], "claude-code");
    let http =
        json!({"type":"http","url":"https://u:p@x/?k=1","headers":{"Authorization":"Bearer z"}});
    let (safe, redacted) = redact_entry_secrets(&http);
    assert!(redacted);
    assert_eq!(safe["url"], "<REDACTED_URL>");
    assert_eq!(safe["headers"]["Authorization"], "<REDACTED>");
    let (_, redacted) = redact_entry_secrets(&json!({"command":"/a","env":{"KURA_CHAIN_ID":"1"}}));
    assert!(!redacted);

    let (cmd, redacted) = claude_restore(Path::new("/usr/local/bin/claude"), &entry);
    assert!(redacted);
    let cmd = cmd.unwrap();
    #[cfg(windows)]
    assert!(cmd.starts_with("claude mcp add -e "));
    #[cfg(not(windows))]
    assert!(cmd.starts_with("claude mcp add-json --scope user kura '"));
    assert!(!cmd.contains("abc"));
}

// Windows 복구 명령은 stdio 항목을 `mcp add`로 풀고, 위험 문자나 비정상 env 키는 건너뛴다.
#[test]
fn claude_windows_add_command() {
    let entry = json!({"type":"stdio","command":r"C:\Program Files\Kura\kura-mcp.exe","args":["--x"],"env":{"KURA_AGENT":"claude-code"}});
    assert_eq!(
        windows_add_command("claude", &entry).unwrap(),
        r#"claude mcp add -e "KURA_AGENT=claude-code" --scope user kura -- "C:\Program Files\Kura\kura-mcp.exe" "--x""#
    );
    assert_eq!(
        windows_add_command("claude", &json!({"command":r"C:\a.exe"})).unwrap(),
        r#"claude mcp add --scope user kura -- "C:\a.exe""#
    );
    assert!(windows_add_command("claude", &json!({"type":"http","url":"https://x"})).is_none());
    assert!(windows_add_command("claude", &json!({"env":{}})).is_none());
    assert!(windows_add_command("claude", &json!({"command":r"C:\a.exe","env":{"BAD-KEY":"1"}})).is_none());
    assert!(windows_add_command("claude", &json!({"command":r"C:\a.exe","args":["$(calc)"]})).is_none());
    assert!(windows_add_command("claude", &json!({"command":r"C:\a.exe","args":["%TEMP%"]})).is_none());
    assert!(windows_add_command("claude", &json!({"command":r#"C:\a"b.exe"#})).is_none());
    assert!(!has_extra_fields(&entry));
    assert!(has_extra_fields(&json!({"command":"a","timeout":5})));
}

// 앱 내장 CLI는 터미널 PATH에 없어 절대 경로로 안내한다.
#[cfg(not(windows))]
#[test]
fn bundled_cli_head_uses_path() {
    let bundled =
        PathBuf::from("/Users/a/Library/Application Support/Claude/claude-code/2.1.0/claude");
    assert_eq!(
        cli_cmd_head(&bundled, "claude").as_deref(),
        Some("'/Users/a/Library/Application Support/Claude/claude-code/2.1.0/claude'")
    );
    let chatgpt = PathBuf::from("/Applications").join(CHATGPT_BUNDLED_CODEX);
    assert!(cli_cmd_head(&chatgpt, "codex")
        .unwrap()
        .starts_with("'/Applications/ChatGPT.app"));
    assert_eq!(
        cli_cmd_head(Path::new("/opt/homebrew/bin/codex"), "codex").as_deref(),
        Some("codex")
    );
}

#[cfg(unix)]
#[test]
fn augmented_path_puts_cli_dir_first() {
    let rest = std::env::join_paths(["/usr/bin", "rel"]).unwrap();
    let p = augmented_path(
        Path::new("/Users/a/.nvm/versions/node/v22.1.0/bin/codex"),
        Some(rest),
    );
    assert_eq!(
        p[0],
        PathBuf::from("/Users/a/.nvm/versions/node/v22.1.0/bin")
    );
    assert_eq!(p[1], PathBuf::from("/opt/homebrew/bin"));
    assert_eq!(p.last().unwrap(), &PathBuf::from("/usr/bin"));
    assert!(!p.iter().any(|d| d == Path::new("rel")));
}

#[cfg(not(windows))]
#[test]
fn mcp_bin_name_detection() {
    assert!(is_mcp_bin_name(Path::new("/a/kura-mcp")));
    assert!(!is_mcp_bin_name(Path::new("/a/kura-mcp.sh")));
    assert!(!is_mcp_bin_name(Path::new("")));
}

// 시간 제한을 넘긴 프로세스는 그룹째 끝내고 TimedOut을 돌려준다.
#[cfg(unix)]
#[test]
fn output_within_times_out() {
    let mut echo = std::process::Command::new("/bin/echo");
    echo.arg("hi");
    let ok = output_within(echo, 5).unwrap();
    assert_eq!(String::from_utf8_lossy(&ok.stdout).trim(), "hi");
    let mut slow = std::process::Command::new("/bin/sleep");
    slow.arg("30");
    let started = std::time::Instant::now();
    let err = output_within(slow, 1).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
    // SIGTERM에 즉시 종료되는 자식은 고정 1.5초 유예를 기다리지 않고 빠르게 회수된다.
    assert!(started.elapsed() < std::time::Duration::from_millis(2200));
}

#[cfg(unix)]
#[test]
fn build_cli_command_augments_path_for_wrapper_scripts() {
    let dir = TempDir::new("claude-path");
    let fake_node = dir.0.join("kura-test-node-shim");
    std::fs::write(&fake_node, b"#!/bin/sh\necho node-shim-ok\n").unwrap();
    set_mode(&fake_node, 0o755);
    let cli = dir.0.join("claude");
    std::fs::write(&cli, b"#!/usr/bin/env kura-test-node-shim\n").unwrap();
    set_mode(&cli, 0o755);
    let cmd = super::process::build_cli_command(&cli, true);
    let out = output_within(cmd, 5).unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "node-shim-ok");
}
