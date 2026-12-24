// SPDX-License-Identifier: GPL-2.0-or-later

//! Fita ARGB do `D_LED1`: cor estática e desligar, sem gravar na flash.
//!
//! Só estes pacotes de escrita existem aqui, iguais no OpenRGB `72262b8`
//! (`Controllers/GigabyteRGBFusion2USBController/`) e no GCC 26.09.10.01
//! (`RgbMotherboard.dll`, classe `MCU_8297`):
//! - `CC 32 00`: `SetStripBuiltinEffectState` / `Enable_DLedStripCtrl`;
//! - `CC 25`: `SetLEDEffect` / `SetLedEffect` e `write_to_mcu`;
//! - `CC 28`: `ApplyEffect` / `Apply`.
//!
//! O controlador não devolve o efeito nem a cor atuais, então não há snapshot
//! nem volta ao estado anterior.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{FeatureReports, PACKET_SIZE, ProbeError, REPORT_ID, find, read_config};
use crate::hid::{Hidraw, OpenError};
use crate::waterforce::UDEV_RULE;
use crate::waterforce::led::Rgb;

/// Índice do `D_LED1` (`HDR_D_LED1` no OpenRGB, divisão 5 no GCC).
const D_LED1: u8 = 5;
/// `zone0` do efeito e `zone_sel0` do `CC 28`.
const ZONE: u8 = 1 << D_LED1;
/// `EFFECT_STATIC` / `Mode_Sel` 1.
const EFFECT_STATIC: u8 = 1;

/// Máscara de efeitos internos desligados. O valor atual não pode ser lido; o
/// GCC também parte de 0.
const CMD_STRIP_MASK: u8 = 0x32;
/// `0x20` + índice da zona.
const CMD_EFFECT: u8 = 0x20 + D_LED1;
const CMD_APPLY: u8 = 0x28;

/// Espera depois do `CC 32` (`SetStripBuiltinEffectState`).
const MASK_SETTLE: Duration = Duration::from_millis(50);

/// O nome do produto no `CC 60` tem de começar assim.
const PRODUCT_PREFIX: &str = "IT5702";

/// Brilho de 1 a 9, os níveis do estático no GCC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Brightness(u8);

impl Brightness {
    pub const MIN: u8 = 1;
    pub const MAX: u8 = 9;
    /// `MCU_8297.LedBrightness`, até o índice 8, o limite do estático.
    const WIRE: [u8; Self::MAX as usize] = [26, 51, 77, 102, 128, 153, 179, 204, 255];

    pub fn new(level: u8) -> Option<Self> {
        (Self::MIN..=Self::MAX)
            .contains(&level)
            .then_some(Self(level))
    }

    pub fn wire(self) -> u8 {
        Self::WIRE[usize::from(self.0) - 1]
    }
}

impl Default for Brightness {
    fn default() -> Self {
        Self(Self::MAX)
    }
}

impl fmt::Display for Brightness {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// O que pôr na fita.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setting {
    Static { color: Rgb, brightness: Brightness },
    Off,
}

impl Setting {
    /// Os três pacotes de escrita, na ordem do envio, sem o preenchimento.
    pub fn packets(self) -> Vec<Vec<u8>> {
        let (Rgb(r, g, b), max) = match self {
            Self::Static { color, brightness } => (color, brightness.wire()),
            // `MCU_8297.TurnOffLed`: estático, cor 0, brilho 255.
            Self::Off => (Rgb(0, 0, 0), Brightness::default().wire()),
        };
        let mut effect = vec![REPORT_ID, CMD_EFFECT];
        // zone0 e zone1 (u32 LE) e um byte reservado.
        effect.extend([ZONE, 0, 0, 0, 0, 0, 0, 0, 0]);
        // Tipo, brilho máximo, brilho mínimo e color0 em `B G R 00`.
        effect.extend([EFFECT_STATIC, max, 0, b, g, r, 0]);
        vec![
            vec![REPORT_ID, CMD_STRIP_MASK, 0],
            effect,
            vec![REPORT_ID, CMD_APPLY, ZONE, 0, 0, 0],
        ]
    }
}

impl fmt::Display for Setting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Static { color, brightness } => write!(f, "static {color}, brilho {brightness}"),
            Self::Off => write!(f, "off"),
        }
    }
}

#[derive(Debug)]
pub enum LedError {
    /// Falha antes da escrita: achar, abrir ou ler o controlador.
    Probe(ProbeError),
    /// O `CC 60` trouxe outro produto.
    UnexpectedProduct(String),
    /// Um pacote de escrita falhou. Os seguintes não foram enviados.
    Write { command: u8, error: io::Error },
}

impl fmt::Display for LedError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Probe(ProbeError::Open(e @ OpenError::PermissionDenied(_))) => write!(
                f,
                "{e}. Instale a regra udev do halo ({UDEV_RULE}, veja docs/permissions.md)"
            ),
            Self::Probe(e) => write!(f, "{e}; a fita não foi alterada"),
            Self::UnexpectedProduct(name) => write!(
                f,
                "o controlador se identifica como `{name}`, não como {PRODUCT_PREFIX}; a fita não foi alterada"
            ),
            Self::Write { command, error } => write!(
                f,
                "erro ao enviar o CC {command:02X}: {error}. A fita pode ter mudado; repetir o comando é seguro"
            ),
        }
    }
}

impl std::error::Error for LedError {}

/// Confere o controlador com o `CC 60` e envia os três pacotes. Para no
/// primeiro erro.
fn apply_to(
    device: &impl FeatureReports,
    setting: Setting,
    settle: Duration,
) -> Result<(), LedError> {
    let config = read_config(device).map_err(LedError::Probe)?;
    if !config.product_name.starts_with(PRODUCT_PREFIX) {
        return Err(LedError::UnexpectedProduct(config.product_name));
    }
    for mut packet in setting.packets() {
        let command = packet[1];
        packet.resize(PACKET_SIZE, 0);
        let result = device.send_feature_report(&packet).and_then(|n| {
            if n == PACKET_SIZE {
                return Ok(());
            }
            Err(io::Error::new(
                io::ErrorKind::WriteZero,
                format!("envio curto, {n} de {PACKET_SIZE} bytes"),
            ))
        });
        result.map_err(|error| LedError::Write { command, error })?;
        if command == CMD_STRIP_MASK {
            std::thread::sleep(settle);
        }
    }
    Ok(())
}

/// Aplica `setting` na fita do `D_LED1`. `sys_root` é a raiz do sysfs. Devolve o nó usado.
pub fn apply(sys_root: &Path, setting: Setting) -> Result<PathBuf, LedError> {
    let info = find(&sys_root.join("class/hidraw")).map_err(LedError::Probe)?;
    let device = Hidraw::open(&info.devnode).map_err(|e| LedError::Probe(ProbeError::Open(e)))?;
    apply_to(&device, setting, MASK_SETTLE)?;
    Ok(info.devnode)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn color(rgb: &str) -> Setting {
        Setting::Static {
            color: rgb.parse().unwrap(),
            brightness: Brightness::default(),
        }
    }

    enum Failure {
        Io,
        Short,
    }

    struct Fake {
        name: &'static [u8],
        response_len: usize,
        fail: Option<(u8, Failure)>,
        sent: RefCell<Vec<Vec<u8>>>,
    }

    fn fake() -> Fake {
        Fake {
            name: b"IT5702-GIGABYTE V2.0.10.0",
            response_len: 64,
            fail: None,
            sent: RefCell::default(),
        }
    }

    impl Fake {
        fn commands(&self) -> Vec<u8> {
            self.sent.borrow().iter().map(|p| p[1]).collect()
        }
    }

    impl FeatureReports for Fake {
        fn send_feature_report(&self, data: &[u8]) -> io::Result<usize> {
            assert_eq!((data.len(), data[0]), (64, 0xCC));
            assert!(
                [0x60, 0x32, 0x25, 0x28].contains(&data[1]),
                "comando proibido {:02X}",
                data[1]
            );
            self.sent.borrow_mut().push(data.to_vec());
            match &self.fail {
                Some((c, Failure::Io)) if *c == data[1] => Err(io::Error::other("cabo")),
                Some((c, Failure::Short)) if *c == data[1] => Ok(63),
                _ => Ok(64),
            }
        }

        fn get_feature_report(&self, buf: &mut [u8]) -> io::Result<usize> {
            assert_eq!((buf.len(), buf[0]), (64, 0xCC));
            assert_eq!(self.commands(), [0x60], "leitura fora de hora");
            buf[12..12 + self.name.len()].copy_from_slice(self.name);
            Ok(self.response_len)
        }
    }

    fn run(dev: &Fake, setting: Setting) -> Result<(), LedError> {
        apply_to(dev, setting, Duration::ZERO)
    }

    /// `head` completado com zeros até 64 bytes.
    fn full(head: &[u8]) -> Vec<u8> {
        let mut p = head.to_vec();
        p.resize(64, 0);
        p
    }

    #[test]
    fn it5702_led_sequencia_do_vermelho() {
        let dev = fake();
        run(&dev, color("ff0000")).unwrap();
        // Os mesmos bytes do ensaio de 2026-11-01 (docs/hardware.md).
        assert_eq!(
            *dev.sent.borrow(),
            [
                full(&[0xCC, 0x60]),
                full(&[0xCC, 0x32, 0x00]),
                full(&[
                    0xCC, 0x25, 0x20, 0, 0, 0, 0, 0, 0, 0, 0, 0x01, 0xFF, 0, 0, 0, 0xFF, 0
                ]),
                full(&[0xCC, 0x28, 0x20]),
            ]
        );
    }

    #[test]
    fn it5702_led_ordem_dos_canais() {
        let p = color("112233").packets();
        assert_eq!(p[1][14..], [0x33, 0x22, 0x11, 0x00]);
    }

    #[test]
    fn it5702_led_brilho() {
        let wire: Vec<u8> = (1..=9)
            .map(|l| Brightness::new(l).unwrap().wire())
            .collect();
        assert_eq!(wire, [26, 51, 77, 102, 128, 153, 179, 204, 255]);
        for level in [0, 10, 255] {
            assert_eq!(Brightness::new(level), None);
        }
        let dim = Setting::Static {
            color: Rgb(255, 255, 255),
            brightness: Brightness::new(1).unwrap(),
        };
        assert_eq!(dim.packets()[1][11..14], [0x01, 0x1A, 0x00]);
    }

    #[test]
    fn it5702_led_desligar() {
        let p = Setting::Off.packets();
        assert_eq!(p[1][11..], [0x01, 0xFF, 0x00, 0, 0, 0, 0]);
        assert_eq!(p, color("000000").packets());
    }

    #[test]
    fn it5702_led_outro_controlador() {
        let dev = Fake {
            name: b"IT8297-GIGABYTE",
            ..fake()
        };
        let err = run(&dev, Setting::Off).unwrap_err();
        assert!(err.to_string().contains("`IT8297-GIGABYTE`"), "{err}");
        assert_eq!(dev.commands(), [0x60]);
    }

    #[test]
    fn it5702_led_resposta_curta() {
        let dev = Fake {
            response_len: 63,
            ..fake()
        };
        let err = run(&dev, Setting::Off).unwrap_err();
        assert!(matches!(err, LedError::Probe(ProbeError::Decode(_))));
        assert_eq!(dev.commands(), [0x60]);
    }

    #[test]
    fn it5702_led_falha_para_o_envio() {
        for (command, sent) in [
            (0x60, &[0x60][..]),
            (0x32, &[0x60, 0x32]),
            (0x25, &[0x60, 0x32, 0x25]),
            (0x28, &[0x60, 0x32, 0x25, 0x28]),
        ] {
            for failure in [Failure::Io, Failure::Short] {
                // Um `CC 60` curto não é escrita: quem decide é a resposta.
                if command == 0x60 && matches!(failure, Failure::Short) {
                    continue;
                }
                let dev = Fake {
                    fail: Some((command, failure)),
                    ..fake()
                };
                let err = run(&dev, color("00ff00")).unwrap_err();
                assert_eq!(dev.commands(), sent);
                if command == 0x60 {
                    assert!(matches!(err, LedError::Probe(ProbeError::Io(_))));
                    continue;
                }
                let text = err.to_string();
                assert!(text.contains(&format!("CC {command:02X}")), "{text}");
                assert!(text.contains("pode ter mudado"), "{text}");
            }
        }
    }
}
