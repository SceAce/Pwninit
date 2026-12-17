use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_pwninit")
}

fn temp_home() -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("pwninit-cli-test-{}-{}", std::process::id(), nanos));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn setup_env(home: &PathBuf) -> Command {
    let mut cmd = Command::new(bin());
    cmd.env("HOME", home)
        .env("XDG_CONFIG_HOME", home.join(".config"))
        .env("XDG_DATA_HOME", home.join(".local/share"))
        .env("XDG_CACHE_HOME", home.join(".cache"))
        .env_remove("GLIBC_AIO_DIR")
        .env_remove("PWNINIT_GLIBC_ROOT");
    cmd
}

#[test]
fn help_and_version_work() {
    let out = Command::new(bin()).arg("--help").output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("init"));
    assert!(text.contains("libc"));
    assert!(text.contains("update"));
    assert!(text.contains("-i, --interactive"));
}

#[test]
fn config_list_search_and_mirror_list() {
    let home = temp_home();
    let aio = home.join("aio");
    fs::create_dir_all(aio.join("libs")).unwrap();
    fs::write(
        aio.join("list"),
        "2.39-0ubuntu8.6_amd64\n2.35-0ubuntu3.8_amd64\n[old]\n2.31-0ubuntu9.9_amd64\n",
    )
    .unwrap();

    let status = setup_env(&home)
        .args(["config", "set", "glibc_root"])
        .arg(&aio)
        .status()
        .unwrap();
    assert!(status.success());

    let out = setup_env(&home).args(["libc", "list"]).output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("2.39-0ubuntu8.6_amd64"));
    assert!(text.contains("2.31-0ubuntu9.9_amd64"));

    let out = setup_env(&home)
        .args(["--json", "libc", "search", "2.39"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json[0], "2.39-0ubuntu8.6_amd64");

    let out = setup_env(&home)
        .args(["--json", "libc", "mirror", "list"])
        .output()
        .unwrap();
    assert!(out.status.success());
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(json.as_array().unwrap().len(), 4);

    let out = setup_env(&home).args(["version"]).output().unwrap();
    assert!(out.status.success());
    assert!(String::from_utf8_lossy(&out.stdout).contains("pwninit 2.0.0"));

    let _ = fs::remove_dir_all(&home);
}

#[test]
fn init_rejects_non_elf() {
    let home = temp_home();
    let file = home.join("not_elf");
    fs::write(&file, b"not an elf").unwrap();
    let out = setup_env(&home).args(["init"]).arg(&file).output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("不是 ELF 文件"));
    let _ = fs::remove_dir_all(&home);
}
