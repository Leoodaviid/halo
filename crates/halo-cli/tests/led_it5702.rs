// SPDX-License-Identifier: GPL-2.0-or-later

use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::Path;
use std::process::{Command, Output};

fn run(args: &[&str], sys: &Path) -> Output {
    Command::new(env!("CARGO_BIN_EXE_halo"))
        .args(["led", "it5702"])
        .args(args)
        .arg("--sys-root")
        .arg(sys)
        .output()
        .unwrap()
}

const MISSING: &str = "/caminho/que/nao/existe";

#[test]
fn it5702_simulacao_sem_aparelho() {
    for (args, effect) in [
        (
            &["static", "--color", "ff0000", "--dry-run"][..],
            "CC 25 20 00 00 00 00 00 00 00 00 01 FF 00 00 00 FF 00",
        ),
        (
            &[
                "static",
                "--color",
                "112233",
                "--brightness",
                "1",
                "--dry-run",
            ],
            "CC 25 20 00 00 00 00 00 00 00 00 01 1A 00 33 22 11 00",
        ),
        (
            &["off", "--dry-run"],
            "CC 25 20 00 00 00 00 00 00 00 00 01 FF 00 00 00 00 00",
        ),
    ] {
        let out = run(args, Path::new(MISSING));
        assert_eq!(out.status.code(), Some(0), "{out:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            format!("CC 32 00\n{effect}\nCC 28 20 00 00 00\n")
        );
    }
}

#[test]
fn it5702_argumentos_invalidos() {
    for (args, msg) in [
        (&["static"][..], "--color"),
        (&["static", "--color", "laranja"], "cor inválida"),
        (
            &["static", "--color", "ff0000", "--brightness", "0"],
            "de 1 a 9",
        ),
        (
            &["static", "--color", "ff0000", "--brightness", "10"],
            "de 1 a 9",
        ),
        (&["off", "--color", "ff0000"], "--color"),
        (&["off", "--brightness", "5"], "--brightness"),
    ] {
        let out = run(args, Path::new(MISSING));
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains(msg), "{args:?}: {err}");
    }
}

#[test]
fn it5702_ausente() {
    let sys = tempfile::tempdir().unwrap();
    let out = run(&["off"], sys.path());
    assert_eq!(out.status.code(), Some(3));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("controlador IT5702 não encontrado"), "{err}");
}

#[test]
fn it5702_sem_permissao() {
    // Como em tests/led.rs: o /dev/kmsg não abre para escrita sem root.
    if fs::metadata("/proc/self").unwrap().uid() == 0 {
        eprintln!("teste pulado: rodando como root");
        return;
    }
    let sys = tempfile::tempdir().unwrap();
    let dir = sys.path().join("class/hidraw/kmsg/device");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("uevent"),
        "HID_ID=0003:0000048D:00005702\nHID_NAME=ITE Tech. Inc. ITE Device\n",
    )
    .unwrap();
    // Usage page 0xFF89, usage 0x10, coleção vazia.
    fs::write(
        dir.join("report_descriptor"),
        [0x06, 0x89, 0xFF, 0x09, 0x10, 0xA1, 0x01, 0xC0],
    )
    .unwrap();
    let out = run(&["off"], sys.path());
    assert_eq!(out.status.code(), Some(4), "{out:?}");
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("packaging/udev/70-halo.rules"), "{err}");
}
