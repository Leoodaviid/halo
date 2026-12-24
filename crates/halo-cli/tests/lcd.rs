// SPDX-License-Identifier: GPL-2.0-or-later

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

/// Roda `halo lcd waterforce` com o `--sys-root` em `sys` e o estado em `state`.
fn run(args: &[&str], sys: &Path, state: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_halo"))
        .args(["lcd", "waterforce"])
        .args(args)
        .arg("--sys-root")
        .arg(sys)
        .env("XDG_STATE_HOME", state)
        .output()
        .unwrap()
}

fn assert_empty(dir: &Path) {
    assert_eq!(fs::read_dir(dir).unwrap().count(), 0, "{}", dir.display());
}

#[test]
fn simulacao_sem_aparelho() {
    let missing = Path::new("/caminho/que/nao/existe");
    let state = tempfile::tempdir().unwrap();
    for (mode, packet) in [
        ("faith1", "99 E7 01 00\n"),
        ("faith5", "99 E7 05 00\n"),
        ("function", "99 E7 06 00\n"),
    ] {
        let out = run(&["set", mode, "--dry-run"], missing, state.path());
        assert!(out.status.success(), "{out:?}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), packet);
    }
    assert_empty(state.path());
}

#[test]
fn modo_recusado() {
    let sys = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    for args in [
        &["set", "video"][..],
        &["set", "carousel", "--dry-run"],
        &["set", "4"],
    ] {
        let out = run(args, sys.path(), state.path());
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(
            err.contains("faith1, faith2, faith3, faith4, faith5, function"),
            "{err}"
        );
        assert!(!err.contains("não encontrado"), "{err}");
    }
    assert_empty(state.path());
}

#[test]
fn aparelho_ausente() {
    let sys = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let out = run(&["set", "faith5"], sys.path(), state.path());
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("Waterforce não encontrado"));
    assert_empty(state.path());
}

#[test]
fn restaurar_sem_snapshot_ou_corrompido() {
    let sys = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    for args in [&["restore"][..], &["restore", "--original"]] {
        let out = run(args, sys.path(), state.path());
        assert_eq!(out.status.code(), Some(5), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("não há estado para restaurar"), "{err}");
    }
    assert_empty(state.path());

    let dir = state.path().join("halo");
    fs::create_dir(&dir).unwrap();
    let file = dir.join("waterforce-lcd.previous");
    fs::write(&file, "version=1\ntaken_unix=1\nmodel=0\nmode=1").unwrap();
    let out = run(&["restore"], sys.path(), state.path());
    assert_eq!(out.status.code(), Some(5), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains(&file.display().to_string()), "{err}");
    assert!(!err.contains("não encontrado"), "{err}");
}
