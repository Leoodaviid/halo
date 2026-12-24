// SPDX-License-Identifier: GPL-2.0-or-later

//! Troca do modo do LCD do Castor3, sem salvar.
//!
//! Só estes pacotes existem aqui, todos do `ucCooler.dll` do GCC 26.09.10.01
//! (`docs/protocols/castor3.md`, "LCD"):
//! - leitura: `99 DE 00` (modelo), `99 E8` (`LcdApi.GetMode`) e, só com a tela
//!   no modo 4, `99 E9` (`LcdApi.GetGBTLogo`);
//! - `99 E7 <modo+1> <param>`: `LcdApi.SetMode`. O `param` é o logo no modo 4
//!   (`LcdControl.OnChange_GBTLogo`) e 0 na seleção de um modo
//!   (`LcdControl.OnSelectIndexChange_DisplayMode`).
//!
//! O `B6` (`LcdApi.Save`) não existe aqui: no GCC ele só vai no Aplicar. Antes
//! do `E7`, o modo lido é gravado como snapshot em `$XDG_STATE_HOME/halo/`,
//! separado do snapshot da velocidade. Sem snapshot gravado, nada é escrito.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::lcd::{LcdQuery, LcdReading, PROBE_BUDGET, mode_name, wait_for};
use super::led::OutputReports;
use super::probe::{
    InputReports, RESPONSE_TIMEOUT, ReadQuery, Reading, model_name, packet, wait_response,
};
use super::speed::{SnapshotError, Which, write_atomic};
use super::{PRODUCT_ID, UDEV_RULE, VENDOR_ID, find_hidraw};
use crate::hid::{Hidraw, OpenError};

/// Espera entre o `E7` e a leitura do modo (`ThreadSleep.Sleep(200)` do
/// `OnSelectIndexChange_DisplayMode`).
const SETTLE: Duration = Duration::from_millis(200);

/// O modo com logo (`Faith5`).
const LOGO_MODE: u8 = 4;
/// Maior logo que o GCC envia (1 Aorus, 2 TeamUp; 0 na seleção do modo).
const MAX_LOGO: u8 = 2;

/// Modos aceitos no `set`: os que não dependem de arquivos nem de configuração
/// que o halo não escreve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LcdMode {
    Faith1,
    Faith2,
    Faith3,
    Faith4,
    Faith5,
    Function,
}

impl LcdMode {
    pub const ALL: [Self; 6] = [
        Self::Faith1,
        Self::Faith2,
        Self::Faith3,
        Self::Faith4,
        Self::Faith5,
        Self::Function,
    ];
    pub const NAMES: [&'static str; 6] =
        ["faith1", "faith2", "faith3", "faith4", "faith5", "function"];

    pub fn from_name(name: &str) -> Option<Self> {
        let i = Self::NAMES.iter().position(|&n| n == name)?;
        Some(Self::ALL[i])
    }

    /// Número do modo no `DisplayMode` do GCC.
    pub fn index(self) -> u8 {
        self as u8
    }

    /// O `E7` da seleção deste modo no GCC, com `param` 0.
    pub fn payload(self) -> [u8; 4] {
        mode_payload(self.index(), 0)
    }
}

/// `99 E7 <modo+1> <param>`, sem o preenchimento.
fn mode_payload(mode: u8, param: u8) -> [u8; 4] {
    [0x99, 0xE7, mode + 1, param]
}

/// Modo da tela antes de uma troca.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LcdSnapshot {
    pub taken_unix: u64,
    /// `r[2]` do `DE`.
    pub model: u8,
    /// 0 a 11.
    pub mode: u8,
    /// `r[2]` do `E9`, só no modo 4. `None` no modo 4 é o `E9` sem resposta.
    pub logo: Option<u8>,
}

/// Valor de `logo` no arquivo quando o `E9` não respondeu. A chave continua
/// obrigatória no modo 4, para um arquivo sem ela não passar por válido.
const NO_LOGO: &str = "none";

const VERSION: &str = "1";
const KEYS: [&str; 5] = ["version", "taken_unix", "model", "mode", "logo"];

impl LcdSnapshot {
    /// Texto `chave=valor`, versão 1.
    pub fn serialize(&self) -> String {
        let mut out = format!(
            "# halo: snapshot do modo do LCD do Waterforce\n\
             version={VERSION}\n\
             taken_unix={}\n\
             model={}\n\
             mode={}\n",
            self.taken_unix, self.model, self.mode
        );
        match self.logo {
            Some(logo) => out.push_str(&format!("logo={logo}\n")),
            None if self.logo_missing() => out.push_str(&format!("logo={NO_LOGO}\n")),
            None => {}
        }
        out
    }

    /// A tela estava no modo 4 e o `E9` não respondeu.
    pub fn logo_missing(&self) -> bool {
        self.mode == LOGO_MODE && self.logo.is_none()
    }

    /// Parser estrito. A quebra de linha final é exigida: sem ela, um `mode=11`
    /// cortado viraria um `mode=1` válido.
    pub fn parse(text: &str) -> Result<Self, SnapshotError> {
        if !text.ends_with('\n') {
            return Err(SnapshotError::Truncated);
        }
        let mut values: [Option<&str>; 5] = [None; 5];
        for (n, line) in text.lines().enumerate() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (key, value) = line.split_once('=').ok_or(SnapshotError::BadLine(n + 1))?;
            let i = KEYS
                .iter()
                .position(|&k| k == key)
                .ok_or_else(|| SnapshotError::UnknownKey(key.to_owned()))?;
            if values[i].replace(value).is_some() {
                return Err(SnapshotError::DuplicateKey(key.to_owned()));
            }
        }
        let bad = |i: usize, v: &str| SnapshotError::BadValue {
            key: KEYS[i],
            value: v.to_owned(),
        };
        let get = |i: usize| values[i].ok_or(SnapshotError::MissingKey(KEYS[i]));
        let byte = |i: usize| -> Result<u8, SnapshotError> {
            let v = get(i)?;
            v.parse().map_err(|_| bad(i, v))
        };

        let version = get(0)?;
        if version != VERSION {
            return Err(bad(0, version));
        }
        let taken = get(1)?;
        let taken_unix = taken.parse().map_err(|_| bad(1, taken))?;
        let model = byte(2)?;
        if model_name(model).is_none() {
            return Err(SnapshotError::BadModel(model));
        }
        let mode = byte(3)?;
        if mode_name(i16::from(mode)).is_none() {
            return Err(SnapshotError::BadMode {
                key: KEYS[3],
                value: mode,
            });
        }
        let logo = if mode == LOGO_MODE && get(4)? == NO_LOGO {
            None
        } else if mode == LOGO_MODE {
            let logo = byte(4)?;
            // O halo não envia um logo que o GCC não envia.
            if logo > MAX_LOGO {
                return Err(bad(4, &logo.to_string()));
            }
            Some(logo)
        } else {
            if let Some(v) = values[4] {
                return Err(bad(4, v));
            }
            None
        };
        Ok(Self {
            taken_unix,
            model,
            mode,
            logo,
        })
    }

    /// O `E7` que volta a este modo. Sem o logo, o `param` é 0, o da seleção do
    /// modo no GCC.
    pub fn payload(&self) -> [u8; 4] {
        mode_payload(self.mode, self.logo.unwrap_or(0))
    }
}

/// Os dois snapshots do LCD num diretório de estado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LcdSnapshotStore {
    dir: PathBuf,
}

impl LcdSnapshotStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    pub fn path(&self, which: Which) -> PathBuf {
        self.dir.join(match which {
            Which::Previous => "waterforce-lcd.previous",
            Which::Original => "waterforce-lcd.original",
        })
    }

    /// Lê e valida um snapshot.
    pub fn load(&self, which: Which) -> Result<LcdSnapshot, LcdModeError> {
        let path = self.path(which);
        let text = match fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(LcdModeError::NoSnapshot(path));
            }
            Err(e) => return Err(LcdModeError::State(path, e)),
        };
        LcdSnapshot::parse(&text).map_err(|e| LcdModeError::BadSnapshot(path, e))
    }

    /// Grava `snapshot` como anterior e, se ainda não existir, como original.
    /// Devolve `true` se o original foi criado agora.
    fn save(&self, snapshot: &LcdSnapshot) -> Result<bool, LcdModeError> {
        fs::create_dir_all(&self.dir).map_err(|e| LcdModeError::State(self.dir.clone(), e))?;
        let text = snapshot.serialize();
        let previous = self.path(Which::Previous);
        write_atomic(&previous, &text).map_err(|e| LcdModeError::State(previous, e))?;
        let original = self.path(Which::Original);
        if original.exists() {
            return Ok(false);
        }
        write_atomic(&original, &text).map_err(|e| LcdModeError::State(original, e))?;
        Ok(true)
    }
}

/// Todos os erros são de antes do `E7`, menos o [`Self::Write`].
#[derive(Debug)]
pub enum LcdModeError {
    NotFound,
    Open(OpenError),
    Io(io::Error),
    /// Nenhuma resposta ao pedido no prazo.
    NoResponse(String),
    /// `r[2]` do `DE` fora de 0, 1 e 2.
    UnknownModel(u8),
    /// Modo atual fora de 0 a 11.
    UnknownMode(i16),
    /// Não sobrou prazo para enviar o `E7` e conferir.
    NoTime,
    /// O envio do `E7` falhou: não se sabe se ele chegou.
    Write(io::Error),
    /// Sem `$XDG_STATE_HOME` nem `$HOME`.
    NoStateDir,
    State(PathBuf, io::Error),
    NoSnapshot(PathBuf),
    BadSnapshot(PathBuf, SnapshotError),
}

const NOT_CHANGED: &str = "o modo da tela não foi alterado";

impl fmt::Display for LcdModeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound => write!(
                f,
                "Waterforce não encontrado ({VENDOR_ID:04x}:{PRODUCT_ID:04x})"
            ),
            Self::Open(e @ OpenError::PermissionDenied(_)) => write!(
                f,
                "{e}. Instale a regra udev do halo ({UDEV_RULE}, veja docs/permissions.md)"
            ),
            Self::Open(e) => write!(f, "{e}"),
            Self::Io(e) => write!(f, "erro de comunicação: {e}; {NOT_CHANGED}"),
            Self::NoResponse(q) => write!(
                f,
                "o aparelho não respondeu ao pedido {q} a tempo; {NOT_CHANGED}"
            ),
            Self::UnknownModel(v) => write!(f, "modelo desconhecido no DE ({v}); {NOT_CHANGED}"),
            Self::UnknownMode(m) => write!(
                f,
                "o modo atual do LCD é {m}, que o halo não saberia restaurar; {NOT_CHANGED}"
            ),
            Self::NoTime => write!(
                f,
                "o aparelho demorou demais para responder e o prazo acabou; {NOT_CHANGED}"
            ),
            Self::Write(e) => write!(
                f,
                "erro ao enviar o E7: {e}; não se sabe se a tela mudou (confira com `halo probe waterforce-lcd`)"
            ),
            Self::NoStateDir => write!(
                f,
                "sem XDG_STATE_HOME nem HOME para gravar o snapshot; {NOT_CHANGED}"
            ),
            Self::State(path, e) => write!(
                f,
                "não consegui usar {}: {e}; {NOT_CHANGED}",
                path.display()
            ),
            Self::NoSnapshot(path) => write!(
                f,
                "não há estado para restaurar ({} não existe); {NOT_CHANGED}",
                path.display()
            ),
            Self::BadSnapshot(path, e) => {
                write!(
                    f,
                    "snapshot {} recusado: {e}; {NOT_CHANGED}",
                    path.display()
                )
            }
        }
    }
}

impl std::error::Error for LcdModeError {}

/// Resultado de um `E7` enviado.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Switched {
    /// Modo lido antes, gravado como snapshot anterior.
    pub before: LcdSnapshot,
    /// O `E7` enviado, sem o preenchimento.
    pub payload: [u8; 4],
    /// O snapshot original foi criado nesta execução.
    pub original_created: bool,
    /// Modo lido depois do `E7`; `None` se a leitura falhou.
    pub after: Option<i16>,
}

impl Switched {
    /// Modo pedido no `E7`.
    pub fn requested(&self) -> i16 {
        i16::from(self.payload[2]) - 1
    }

    /// O aparelho diz que está no modo pedido. Não prova que a tela desenha.
    pub fn confirmed(&self) -> bool {
        self.after == Some(self.requested())
    }
}

/// Os tempos da troca, trocados nos testes.
#[derive(Debug, Clone, Copy)]
struct Timing {
    /// Prazo total com o aparelho aberto, como no probe.
    budget: Duration,
    settle: Duration,
    /// Espera máxima de cada resposta.
    response: Duration,
}

const TIMING: Timing = Timing {
    budget: PROBE_BUDGET,
    settle: SETTLE,
    response: RESPONSE_TIMEOUT,
};

fn query_lcd(
    device: &(impl InputReports + OutputReports),
    query: LcdQuery,
    timeout: Duration,
) -> io::Result<Option<LcdReading>> {
    device.write_output_report(&query.packet())?;
    let response = wait_for(device, query, timeout)?;
    Ok(response.and_then(|r| query.decode(&r)))
}

/// Lê modelo, modo e, no modo 4, o logo. Sem o modelo ou o modo, para. Sem o
/// logo, segue: exigi-lo deixaria a tela presa no `Faith5`.
fn read_state(
    device: &(impl InputReports + OutputReports),
    timing: Timing,
    deadline: Instant,
) -> Result<LcdSnapshot, LcdModeError> {
    let timeout = || {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(LcdModeError::NoTime);
        }
        Ok(left.min(timing.response))
    };

    let q = ReadQuery::Model;
    let t = timeout()?;
    device
        .write_output_report(&q.packet())
        .map_err(LcdModeError::Io)?;
    let model = match wait_response(device, q.command(), t)
        .map_err(LcdModeError::Io)?
        .and_then(|r| q.decode(&r))
    {
        Some(Reading::Model(model)) => model,
        _ => return Err(LcdModeError::NoResponse("99 DE 00".to_owned())),
    };
    if model_name(model).is_none() {
        return Err(LcdModeError::UnknownModel(model));
    }

    let ask = |query: LcdQuery| {
        query_lcd(device, query, timeout()?)
            .map_err(LcdModeError::Io)?
            .ok_or_else(|| LcdModeError::NoResponse(query.to_string()))
    };
    let LcdReading::Mode(raw) = ask(LcdQuery::Mode)? else {
        unreachable!()
    };
    let mode = u8::try_from(raw)
        .ok()
        .filter(|_| mode_name(raw).is_some())
        .ok_or(LcdModeError::UnknownMode(raw))?;
    let logo = if mode == LOGO_MODE {
        match ask(LcdQuery::Logo) {
            Ok(LcdReading::Logo(logo)) => Some(logo),
            Ok(_) => unreachable!(),
            Err(LcdModeError::NoResponse(_)) => None,
            Err(e) => return Err(e),
        }
    } else {
        None
    };
    let taken_unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    Ok(LcdSnapshot {
        taken_unix,
        model,
        mode,
        logo,
    })
}

/// Lê o estado, grava o snapshot, envia um `E7` e confere o modo.
fn switch_to(
    device: &(impl InputReports + OutputReports),
    store: &LcdSnapshotStore,
    payload: [u8; 4],
    timing: Timing,
) -> Result<Switched, LcdModeError> {
    let deadline = Instant::now() + timing.budget;
    let before = read_state(device, timing, deadline)?;
    // O `E7` só sai se a espera e a conferência couberem no prazo.
    let check_time = || {
        let left = deadline.saturating_duration_since(Instant::now());
        if left < timing.settle + timing.response {
            return Err(LcdModeError::NoTime);
        }
        Ok(())
    };
    check_time()?;
    let original_created = store.save(&before)?;
    check_time()?;
    device
        .write_output_report(&packet(&payload[1..]))
        .map_err(LcdModeError::Write)?;
    std::thread::sleep(timing.settle);
    // Daqui em diante o `E7` já foi: uma falha é "não confirmado", não um erro
    // que diga que nada mudou.
    let after = match query_lcd(device, LcdQuery::Mode, timing.response) {
        Ok(Some(LcdReading::Mode(mode))) => Some(mode),
        _ => None,
    };
    Ok(Switched {
        before,
        payload,
        original_created,
        after,
    })
}

/// Resultado de [`set`] e [`restore`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub devnode: PathBuf,
    pub switched: Switched,
}

fn open_and_switch(
    sys_root: &Path,
    store: &LcdSnapshotStore,
    payload: [u8; 4],
) -> Result<Applied, LcdModeError> {
    let info = find_hidraw(sys_root)
        .map_err(LcdModeError::Io)?
        .ok_or(LcdModeError::NotFound)?;
    // O `flock` é solto ao fechar o hidraw, no fim da função.
    let device = Hidraw::open(&info.devnode).map_err(LcdModeError::Open)?;
    let switched = switch_to(&device, store, payload, TIMING)?;
    Ok(Applied {
        devnode: info.devnode,
        switched,
    })
}

/// Troca o modo da tela, sem salvar.
pub fn set(
    sys_root: &Path,
    store: &LcdSnapshotStore,
    mode: LcdMode,
) -> Result<Applied, LcdModeError> {
    open_and_switch(sys_root, store, mode.payload())
}

/// Lê e valida o snapshot antes de abrir o hidraw e volta ao modo dele.
pub fn restore(
    sys_root: &Path,
    store: &LcdSnapshotStore,
    which: Which,
) -> Result<Applied, LcdModeError> {
    let target = store.load(which)?;
    open_and_switch(sys_root, store, target.payload())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;

    const FAST: Timing = Timing {
        budget: Duration::from_secs(10),
        settle: Duration::ZERO,
        response: Duration::from_secs(2),
    };

    /// Aparelho falso com estado: o `E7` muda o modo, se `accepts`.
    struct Fake {
        model: u8,
        /// Byte cru do `E8` (modo + 1).
        wire_mode: Cell<u8>,
        logo: u8,
        accepts: bool,
        /// Comandos sem resposta.
        mute: Vec<u8>,
        /// Emudece o `E8` depois do `E7`.
        mute_after_switch: bool,
        fail_e7: bool,
        /// Quanto cada leitura demora.
        delay: Duration,
        switched: Cell<bool>,
        sent: RefCell<Vec<Vec<u8>>>,
        pending: RefCell<VecDeque<Vec<u8>>>,
    }

    fn fake(mode: u8) -> Fake {
        Fake {
            model: 0,
            wire_mode: Cell::new(mode + 1),
            logo: 2,
            accepts: true,
            mute: Vec::new(),
            mute_after_switch: false,
            fail_e7: false,
            delay: Duration::ZERO,
            switched: Cell::new(false),
            sent: RefCell::default(),
            pending: RefCell::default(),
        }
    }

    impl Fake {
        /// Os 4 primeiros bytes de cada pacote.
        fn heads(&self) -> Vec<[u8; 4]> {
            let sent = self.sent.borrow();
            sent.iter().map(|p| p[..4].try_into().unwrap()).collect()
        }

        fn sent_e7(&self) -> bool {
            self.heads().iter().any(|h| h[1] == 0xE7)
        }
    }

    impl OutputReports for Fake {
        fn write_output_report(&self, data: &[u8]) -> io::Result<()> {
            assert_eq!(data.len(), 6144);
            assert!(data[4..].iter().all(|&b| b == 0), "sem preenchimento");
            // Em qualquer caminho, só os quatro comandos permitidos.
            assert!(
                [0xDE, 0xE8, 0xE9, 0xE7].contains(&data[1]),
                "comando proibido {:02X}",
                data[1]
            );
            self.sent.borrow_mut().push(data.to_vec());
            let value = match data[1] {
                0xE7 => {
                    if self.fail_e7 {
                        return Err(io::Error::other("cabo"));
                    }
                    self.switched.set(true);
                    if self.accepts {
                        self.wire_mode.set(data[2]);
                    }
                    return Ok(());
                }
                0xDE => self.model,
                0xE8 => self.wire_mode.get(),
                _ => self.logo,
            };
            let muted = self.mute.contains(&data[1])
                || (self.mute_after_switch && self.switched.get() && data[1] == 0xE8);
            let mut pending = self.pending.borrow_mut();
            // O status do kernel no meio é descartado.
            pending.push_back(vec![0x99, 0xDA, 1, 2, 3]);
            if !muted {
                pending.push_back(vec![0x99, data[1], value]);
            }
            Ok(())
        }
    }

    impl InputReports for Fake {
        fn read_input_report(&self, buf: &mut [u8], _: Duration) -> io::Result<Option<usize>> {
            std::thread::sleep(self.delay);
            Ok(self.pending.borrow_mut().pop_front().map(|r| {
                buf[..r.len()].copy_from_slice(&r);
                r.len()
            }))
        }
    }

    fn store() -> (tempfile::TempDir, LcdSnapshotStore) {
        let dir = tempfile::tempdir().unwrap();
        let store = LcdSnapshotStore::new(dir.path().join("halo"));
        (dir, store)
    }

    fn snapshot(mode: u8, logo: Option<u8>) -> LcdSnapshot {
        LcdSnapshot {
            taken_unix: 1_800_000_000,
            model: 0,
            mode,
            logo,
        }
    }

    fn set_to(device: &Fake, store: &LcdSnapshotStore, mode: LcdMode) -> Switched {
        switch_to(device, store, mode.payload(), FAST).unwrap()
    }

    const DE: [u8; 4] = [0x99, 0xDE, 0, 0];
    const E8: [u8; 4] = [0x99, 0xE8, 0, 0];
    const E9: [u8; 4] = [0x99, 0xE9, 0, 0];

    #[test]
    fn lcd_mode_pacotes() {
        for (i, name) in LcdMode::NAMES.iter().enumerate() {
            let mode = LcdMode::from_name(name).unwrap();
            assert_eq!(mode.index(), i as u8);
            assert_eq!(mode.payload(), [0x99, 0xE7, i as u8 + 1, 0]);
            let gcc = mode_name(i as i16).unwrap();
            assert_eq!(gcc.to_lowercase(), *name);
        }
        for name in ["text", "image", "gif", "video", "pet", "carousel", "Faith1"] {
            assert_eq!(LcdMode::from_name(name), None, "{name}");
        }
        assert_eq!(snapshot(4, Some(2)).payload(), [0x99, 0xE7, 5, 2]);
        assert_eq!(snapshot(11, None).payload(), [0x99, 0xE7, 12, 0]);
        let p = packet(&LcdMode::Faith5.payload()[1..]);
        assert_eq!(p.len(), 6144);
        assert_eq!(p[..4], [0x99, 0xE7, 5, 0]);
        assert!(p[4..].iter().all(|&b| b == 0));
    }

    #[test]
    fn lcd_mode_snapshot_ida_e_volta() {
        for mode in 0..=11 {
            let s = snapshot(mode, (mode == 4).then_some(1));
            assert_eq!(LcdSnapshot::parse(&s.serialize()).unwrap(), s);
        }
        let s = snapshot(4, None);
        assert!(s.serialize().ends_with("mode=4\nlogo=none\n"));
        assert_eq!(LcdSnapshot::parse(&s.serialize()).unwrap(), s);
        assert_eq!(s.payload(), [0x99, 0xE7, 5, 0]);
    }

    #[test]
    fn lcd_mode_snapshot_recusado() {
        let base = "version=1\ntaken_unix=1\nmodel=0\n";
        for (text, why) in [
            (format!("{base}mode=12\n"), "`mode` = 12"),
            // Um `mode=11` cortado não pode virar `mode=1`.
            (format!("{base}mode=1"), "arquivo cortado"),
            (base.to_owned(), "falta a chave `mode`"),
            (format!("{base}mode=4\n"), "falta a chave `logo`"),
            (format!("{base}mode=4\nlogo=3\n"), "`logo`: `3`"),
            (format!("{base}mode=3\nlogo=1\n"), "`logo`: `1`"),
            (format!("{base}mode=3\nlogo=none\n"), "`logo`: `none`"),
            (format!("{base}mode=3\nmode=3\n"), "chave repetida"),
            (format!("{base}mode=3\nfan=1\n"), "chave desconhecida"),
            (format!("{base}mode\n"), "linha 4"),
            (String::new(), "arquivo cortado"),
            (
                "version=2\ntaken_unix=1\nmodel=0\nmode=3\n".to_owned(),
                "`version`: `2`",
            ),
            (
                "version=1\ntaken_unix=1\nmodel=5\nmode=3\n".to_owned(),
                "modelo 5",
            ),
        ] {
            let err = LcdSnapshot::parse(&text).unwrap_err().to_string();
            assert!(err.contains(why), "{text:?}: {err}");
        }
    }

    #[test]
    fn lcd_mode_do_faith4_para_o_faith5() {
        let (_dir, store) = store();
        let dev = fake(3);
        let s = set_to(&dev, &store, LcdMode::Faith5);
        assert_eq!(dev.heads(), [DE, E8, [0x99, 0xE7, 5, 0], E8]);
        assert!(s.confirmed());
        assert_eq!((s.before.mode, s.after), (3, Some(4)));
        assert!(s.original_created);
        for which in [Which::Previous, Which::Original] {
            assert_eq!(store.load(which).unwrap(), s.before);
        }
    }

    #[test]
    fn lcd_mode_mesmo_modo_tambem_envia() {
        let (_dir, store) = store();
        let dev = fake(3);
        assert!(set_to(&dev, &store, LcdMode::Faith4).confirmed());
        assert_eq!(dev.heads(), [DE, E8, [0x99, 0xE7, 4, 0], E8]);
    }

    #[test]
    fn lcd_mode_trocas_seguintes_e_restauracao() {
        let (_dir, store) = store();
        let dev = fake(3);
        set_to(&dev, &store, LcdMode::Faith5);
        dev.sent.borrow_mut().clear();

        // Do modo 4 para o 5: lê o logo, e o original não muda.
        let s = set_to(&dev, &store, LcdMode::Function);
        assert_eq!(dev.heads(), [DE, E8, E9, [0x99, 0xE7, 6, 0], E8]);
        assert!(!s.original_created);
        let previous = store.load(Which::Previous).unwrap();
        assert_eq!((previous.mode, previous.logo), (4, Some(2)));
        assert_eq!(store.load(Which::Original).unwrap().mode, 3);
        dev.sent.borrow_mut().clear();

        // Volta ao modo 4 com o logo salvo; o anterior vira o 5.
        assert!(
            switch_to(&dev, &store, previous.payload(), FAST)
                .unwrap()
                .confirmed()
        );
        assert_eq!(dev.heads(), [DE, E8, [0x99, 0xE7, 5, 2], E8]);
        assert_eq!(store.load(Which::Previous).unwrap().mode, 5);
        dev.sent.borrow_mut().clear();

        // Original.
        let original = store.load(Which::Original).unwrap();
        switch_to(&dev, &store, original.payload(), FAST).unwrap();
        assert_eq!(dev.heads(), [DE, E8, E9, [0x99, 0xE7, 4, 0], E8]);
        assert_eq!(store.load(Which::Original).unwrap(), original);
    }

    /// Nada escrito e nenhum snapshot gravado.
    fn refused(dev: &Fake, timing: Timing) -> LcdModeError {
        let (dir, store) = store();
        let err = switch_to(dev, &store, LcdMode::Faith5.payload(), timing).unwrap_err();
        assert!(!dev.sent_e7(), "{err}");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0, "{err}");
        err
    }

    #[test]
    fn lcd_mode_estado_nao_conferido() {
        let dev = Fake {
            model: 5,
            ..fake(3)
        };
        assert!(matches!(refused(&dev, FAST), LcdModeError::UnknownModel(5)));
        assert_eq!(dev.heads(), [DE]);

        for (wire, mode) in [(0x0D, 12), (0, -1)] {
            let dev = fake(0);
            dev.wire_mode.set(wire);
            let err = refused(&dev, FAST);
            assert!(matches!(err, LcdModeError::UnknownMode(m) if m == mode));
        }

        for (mode, mute, heads) in [(3, 0xDE, &[DE][..]), (3, 0xE8, &[DE, E8])] {
            let dev = Fake {
                mute: vec![mute],
                ..fake(mode)
            };
            let err = refused(&dev, FAST);
            assert!(matches!(err, LcdModeError::NoResponse(_)), "{err}");
            assert_eq!(dev.heads(), heads);
        }
    }

    #[test]
    fn lcd_mode_sem_resposta_do_logo_sai_do_faith5() {
        let (_dir, store) = store();
        let dev = Fake {
            mute: vec![0xE9],
            ..fake(4)
        };
        let s = set_to(&dev, &store, LcdMode::Faith4);
        assert_eq!(dev.heads(), [DE, E8, E9, [0x99, 0xE7, 4, 0], E8]);
        assert!(s.confirmed());
        assert!(s.before.logo_missing());
        let previous = store.load(Which::Previous).unwrap();
        assert_eq!(previous, s.before);
        dev.sent.borrow_mut().clear();

        // A volta ao modo 4 usa o `param` 0.
        switch_to(&dev, &store, previous.payload(), FAST).unwrap();
        assert_eq!(dev.heads(), [DE, E8, [0x99, 0xE7, 5, 0], E8]);
    }

    #[test]
    fn lcd_mode_logo_desconhecido_so_impede_a_volta() {
        let (_dir, store) = store();
        let dev = Fake { logo: 3, ..fake(4) };
        let s = set_to(&dev, &store, LcdMode::Faith4);
        assert!(s.confirmed() && !s.before.logo_missing());
        let sys = Path::new("/caminho/que/nao/existe");
        let err = restore(sys, &store, Which::Previous).unwrap_err();
        assert!(matches!(err, LcdModeError::BadSnapshot(..)), "{err}");
    }

    #[test]
    fn lcd_mode_sem_prazo_nao_envia_o_e7() {
        // As leituras cabem, mas não sobra tempo para a conferência.
        let dev = Fake {
            delay: Duration::from_millis(5),
            ..fake(3)
        };
        let timing = Timing {
            budget: Duration::from_millis(400),
            settle: Duration::ZERO,
            response: Duration::from_millis(390),
        };
        assert!(matches!(refused(&dev, timing), LcdModeError::NoTime));
        assert_eq!(dev.heads(), [DE, E8]);
        // No pior caso real, a conferência ainda cabe no prazo.
        assert!(TIMING.response * 4 + TIMING.settle < TIMING.budget);
    }

    #[test]
    fn lcd_mode_falha_no_snapshot_nao_envia() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("arquivo");
        fs::write(&file, "").unwrap();
        // O diretório de estado ficaria dentro de um arquivo.
        let store = LcdSnapshotStore::new(file.join("halo"));
        let dev = fake(3);
        let err = switch_to(&dev, &store, LcdMode::Faith5.payload(), FAST).unwrap_err();
        assert!(matches!(err, LcdModeError::State(..)));
        assert!(err.to_string().contains("arquivo/halo"), "{err}");
        assert!(!dev.sent_e7());
    }

    #[test]
    fn lcd_mode_troca_nao_confirmada() {
        for (dev, after) in [
            (
                Fake {
                    accepts: false,
                    ..fake(3)
                },
                Some(3),
            ),
            (
                Fake {
                    mute_after_switch: true,
                    ..fake(3)
                },
                None,
            ),
        ] {
            let (_dir, store) = store();
            let s = set_to(&dev, &store, LcdMode::Faith5);
            assert!(!s.confirmed());
            assert_eq!(s.after, after);
            assert_eq!(dev.heads(), [DE, E8, [0x99, 0xE7, 5, 0], E8]);
            // O snapshot fica, para o restore.
            assert_eq!(store.load(Which::Previous).unwrap().mode, 3);
        }
    }

    #[test]
    fn lcd_mode_falha_ao_enviar_o_e7() {
        let (_dir, store) = store();
        let dev = Fake {
            fail_e7: true,
            ..fake(3)
        };
        let err = switch_to(&dev, &store, LcdMode::Faith5.payload(), FAST).unwrap_err();
        assert!(err.to_string().contains("não se sabe se a tela mudou"));
        assert_eq!(dev.heads(), [DE, E8, [0x99, 0xE7, 5, 0]]);
    }

    #[test]
    fn lcd_mode_restaurar_sem_snapshot_valido() {
        let (dir, store) = store();
        // O sysfs não existe: um erro de aparelho provaria que ele foi procurado.
        let sys = Path::new("/caminho/que/nao/existe");
        for which in [Which::Previous, Which::Original] {
            let err = restore(sys, &store, which).unwrap_err();
            assert!(matches!(err, LcdModeError::NoSnapshot(_)), "{err}");
        }
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

        store.save(&snapshot(3, None)).unwrap();
        let path = store.path(Which::Previous);
        fs::write(&path, "version=1\ntaken_unix=1\nmod").unwrap();
        let err = restore(sys, &store, Which::Previous).unwrap_err();
        assert!(matches!(err, LcdModeError::BadSnapshot(..)), "{err}");
        assert!(err.to_string().contains(&path.display().to_string()));
    }
}
