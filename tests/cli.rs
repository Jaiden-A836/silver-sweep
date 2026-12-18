//! End-to-end checks of the silver-sweep binary.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("silver-sweep-cli-{name}-{}", std::process::id()));
    fs::remove_dir_all(&dir).ok();
    fs::create_dir_all(&dir).expect("scratch folder");
    dir
}

fn run(args: &[&str], folder: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_silver-sweep"))
        .args(args)
        .arg(folder)
        .output()
        .expect("the binary starts")
}

fn names(dir: &Path) -> Vec<String> {
    let mut found: Vec<String> = fs::read_dir(dir)
        .expect("readable")
        .map(|entry| {
            entry
                .expect("entry")
                .file_name()
                .to_string_lossy()
                .into_owned()
        })
        .collect();
    found.sort();
    found
}

#[test]
fn smoke_run_succeeds_and_reports_json() {
    let output = Command::new(env!("CARGO_BIN_EXE_silver-sweep"))
        .arg("--smoke")
        .output()
        .expect("the binary starts");
    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("\"project\":\"silver-sweep\""));
}

#[test]
fn a_run_without_apply_leaves_the_folder_alone() {
    let dir = scratch("preview");
    fs::write(dir.join("Some File.TXT"), "ERROR WARN").expect("sample file");
    let before = names(&dir);
    let output = run(&[], &dir);
    assert!(output.status.success());
    assert_eq!(names(&dir), before);
    fs::remove_dir_all(dir).ok();
}

#[test]
fn a_missing_folder_is_reported() {
    let output = run(&[], Path::new("/definitely/not/here"));
    assert_eq!(output.status.code(), Some(1));
}

#[test]
fn unknown_options_exit_with_usage_error() {
    let output = Command::new(env!("CARGO_BIN_EXE_silver-sweep"))
        .arg("--definitely-not-an-option")
        .output()
        .expect("the binary starts");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&output.stderr).contains("USAGE"));
}

#[test]
fn help_and_version_work() {
    let help = Command::new(env!("CARGO_BIN_EXE_silver-sweep"))
        .arg("--help")
        .output()
        .expect("starts");
    assert!(String::from_utf8_lossy(&help.stdout).contains("--apply"));
    let version = Command::new(env!("CARGO_BIN_EXE_silver-sweep"))
        .arg("--version")
        .output()
        .expect("starts");
    assert!(String::from_utf8_lossy(&version.stdout).starts_with("silver-sweep "));
}
