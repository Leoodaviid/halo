// SPDX-License-Identifier: GPL-2.0-or-later

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use clap::builder::{PossibleValuesParser, TypedValueParser as _};
use clap::{ArgGroup, Parser, Subcommand};
use halo_core::hid::{Hidraw, OpenError};
use halo_core::it5702::{self, It5702Report, ProbeError, led as board_led};
use halo_core::ram::{self, controller};
use halo_core::waterforce::curve::Curve;
use halo_core::waterforce::lcd::{self, LcdQuery, LcdReading};
use halo_core::waterforce::lcd_mode::{self, LcdMode, LcdModeError, LcdSnapshotStore};
use halo_core::waterforce::led::{self, ApplyError, Effect, LedSetting, Rgb};
use halo_core::waterforce::probe::{
    self as wf_probe, CurvePoint, ProbeReport, ReadQuery, Reading, SpeedMode, model_name,
};
use halo_core::waterforce::speed::{
    self, CurveRequest, FanPreset, PumpPreset, SetRequest, Side, SnapshotStore, SpeedError,
    SpeedStatus, Which,
};
use halo_core::waterforce::telemetry::{
    self, Coolant, MIN_INTERVAL_SECS, Telemetry, TelemetryError,
};

/// Controle de RGB do halo.
#[derive(Parser)]
#[command(name = "halo", version)]
struct Cli {
    /// Raiz do sysfs. Só para testes.
    #[arg(long, global = true, hide = true, default_value = "/sys")]
    sys_root: PathBuf,
    /// Raiz do /dev. Só para testes.
    #[arg(long, global = true, hide = true, default_value = "/dev")]
    dev_root: PathBuf,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Lê um controlador sem alterar o estado dele.
    Probe {
        #[command(subcommand)]
        device: ProbeDevice,
    },
    /// Mostra sensores de um dispositivo.
    Telemetry {
        #[command(subcommand)]
        device: TelemetryDevice,
    },
    /// Aplica cor e efeito ao RGB de um dispositivo.
    Led {
        #[command(subcommand)]
        device: LedDevice,
    },
    /// Lê e escolhe o modo de velocidade da fan e da bomba.
    Speed {
        #[command(subcommand)]
        device: SpeedDevice,
    },
    /// Troca o modo da tela de um dispositivo.
    Lcd {
        #[command(subcommand)]
        device: LcdDevice,
    },
}

#[derive(Subcommand)]
enum LcdDevice {
    /// LCD do AORUS Waterforce (1044:7a4d). Para só ler, use
    /// `halo probe waterforce-lcd`.
    Waterforce {
        #[command(subcommand)]
        action: WaterforceLcd,
    },
}

#[derive(Subcommand)]
enum WaterforceLcd {
    /// Troca o modo com um único E7, sem salvar (nenhum B6). Antes, grava o
    /// modo atual como snapshot em $XDG_STATE_HOME/halo/.
    Set {
        /// Tema do GIGABYTE Control Center.
        #[arg(value_parser = PossibleValuesParser::new(LcdMode::NAMES)
            .map(|s: String| LcdMode::from_name(&s).unwrap()))]
        mode: LcdMode,
        /// Mostra o pacote sem abrir o aparelho nem gravar snapshot.
        #[arg(long)]
        dry_run: bool,
    },
    /// Volta ao modo de antes da última troca do halo, também sem salvar.
    Restore {
        /// Volta ao modo de antes da primeira troca do halo.
        #[arg(long)]
        original: bool,
    },
}

#[derive(Subcommand)]
enum SpeedDevice {
    /// AORUS Waterforce (1044:7a4d): presets do firmware e curva Customized.
    Waterforce {
        #[command(subcommand)]
        action: WaterforceSpeed,
    },
}

#[derive(Subcommand)]
enum WaterforceSpeed {
    /// Mostra os modos e o slot Customized. Envia só DE 00, DD, D9 01 e D9 02.
    Status,
    /// Aplica presets com E5 e um B6 no fim. Antes, grava o estado atual como
    /// snapshot em $XDG_STATE_HOME/halo/. O lado não informado mantém o modo atual.
    #[command(group(ArgGroup::new("side").required(true).multiple(true).args(["fan", "pump"])))]
    Set {
        /// Preset da fan.
        #[arg(long, value_parser = PossibleValuesParser::new(FanPreset::NAMES)
            .map(|s: String| FanPreset::from_name(&s).unwrap()))]
        fan: Option<FanPreset>,
        /// Preset da bomba.
        #[arg(long, value_parser = PossibleValuesParser::new(PumpPreset::NAMES)
            .map(|s: String| PumpPreset::from_name(&s).unwrap()))]
        pump: Option<PumpPreset>,
        /// Experimental: envia os E5 sem o B6. O efeito e a persistência dessa
        /// forma não estão confirmados.
        #[arg(long)]
        no_save: bool,
        /// Mostra os pacotes sem abrir o aparelho nem gravar snapshot. Exige
        /// --fan e --pump.
        #[arg(long)]
        dry_run: bool,
    },
    /// Grava a curva Customized plana (o mesmo RPM em 0, 30, 50 e 80 °C) da fan
    /// ou da bomba com E5, E6 e um B6 no fim. A curva é plana porque o firmware
    /// segue a temperatura da CPU, que no Linux ninguém envia. Antes, grava o
    /// estado atual como snapshot em $XDG_STATE_HOME/halo/. O outro lado mantém
    /// o modo atual.
    Curve {
        /// Lado da curva.
        #[arg(value_parser = PossibleValuesParser::new(["fan", "pump"])
            .map(|s: String| if s == "fan" { Side::Fan } else { Side::Pump }))]
        side: Side,
        /// RPM dos 4 pontos. Fan de 900 a 2500, bomba de 2600 a 2800.
        rpm: u16,
        /// Experimental: envia os E5 e o E6 sem o B6. A curva vale na hora, mas
        /// não se sabe se continua depois de desligar.
        #[arg(long)]
        no_save: bool,
        /// Valida a curva e mostra os pacotes sem abrir o aparelho nem gravar
        /// snapshot.
        #[arg(long)]
        dry_run: bool,
    },
    /// Volta ao estado de antes da última escrita do halo.
    Restore {
        /// Volta ao estado de antes da primeira escrita do halo.
        #[arg(long)]
        original: bool,
    },
}

#[derive(Subcommand)]
enum LedDevice {
    /// Anel e fans do AORUS Waterforce (1044:7a4d). Confere o modelo com DE 00 e
    /// envia só C9, CD, B0-B3 e um B6 no fim.
    Waterforce {
        /// Efeito.
        #[arg(value_parser = PossibleValuesParser::new(Effect::NAMES)
            .map(|s: String| Effect::from_name(&s).unwrap()))]
        effect: Effect,
        /// Cor RRGGBB. Repita para montar a paleta (até 8 cores).
        #[arg(long = "color", value_name = "RRGGBB", value_parser = parse_color)]
        colors: Vec<Rgb>,
        /// Brilho de 1 a 10 (padrão 10).
        #[arg(long)]
        brightness: Option<u8>,
        /// Velocidade de 1 a 5 (padrão 5).
        #[arg(long)]
        speed: Option<u8>,
        /// Mostra os pacotes sem abrir o aparelho.
        #[arg(long)]
        dry_run: bool,
    },
    /// Fita ARGB do D_LED1 da placa-mãe, ITE IT5702 (048d:5702). Confere o
    /// controlador com CC 60 e envia só CC 32, CC 25 e CC 28. Não grava na
    /// flash, e a cor anterior não pode ser lida nem restaurada.
    It5702 {
        #[command(subcommand)]
        action: BoardLed,
    },
    /// Pentes Kingston Fury DDR4 da API v2 (0x58 + slot do SPD), pela moldura do
    /// FURY CTRL. off apaga (brilho 0), on reacende com o brilho padrão (80) sem
    /// mudar o efeito, default volta ao efeito padrão (rainbow), static põe uma
    /// cor fixa (--color, em duas molduras, como o applyDRAMLEDmode). Cada um
    /// grava o estado em /var/lib/halo/ram-led. restore reaplica o estado salvo
    /// (no boot e ao acordar) e suspend apaga os pentes sem gravar (ao
    /// suspender), como o FURY CTRL. Não lê os pentes, só escreve. Abre
    /// /dev/i2c-N e precisa de sudo.
    Ram {
        /// off, on, default, static, restore ou suspend.
        #[arg(value_parser = PossibleValuesParser::new(RAM_ACTIONS))]
        command: String,
        /// Cor RRGGBB do static (obrigatória nele, recusada nos outros).
        #[arg(long, value_name = "RRGGBB", value_parser = parse_color)]
        color: Option<Rgb>,
        /// Brilho do static, de 0 a 100 (padrão 80).
        #[arg(long, value_parser = clap::value_parser!(u8).range(0..=100))]
        brightness: Option<u8>,
        /// Mostra as transações sem ler o sysfs nem abrir o nó.
        #[arg(long)]
        dry_run: bool,
        /// Diretório do estado. Só para testes.
        #[arg(long, hide = true, default_value = ram::state::DEFAULT_DIR)]
        state_dir: PathBuf,
        /// Prazo do restore para os pentes salvos aparecerem. Só para testes.
        #[arg(long, hide = true, default_value_t = 30_000)]
        wait_ms: u64,
    },
}

#[derive(Subcommand)]
enum BoardLed {
    /// Cor fixa.
    Static {
        /// Cor RRGGBB.
        #[arg(long, value_name = "RRGGBB", value_parser = parse_color)]
        color: Rgb,
        /// Brilho de 1 a 9, os níveis do GIGABYTE Control Center.
        #[arg(long, default_value_t, value_parser = parse_board_brightness)]
        brightness: board_led::Brightness,
        /// Mostra os pacotes sem abrir o aparelho.
        #[arg(long)]
        dry_run: bool,
    },
    /// Apaga a fita.
    Off {
        /// Mostra os pacotes sem abrir o aparelho.
        #[arg(long)]
        dry_run: bool,
    },
}

/// Os comandos do `led ram`: os que escrevem e gravam o estado, e os dois que
/// leem o estado.
const RAM_ACTIONS: [&str; 6] = ["off", "on", "default", "static", "restore", "suspend"];

#[derive(Subcommand)]
enum ProbeDevice {
    /// Placa-mãe ITE IT5702 (048d:5702). Envia só o pedido de leitura CC 60.
    It5702 {
        /// Mostra também os 64 bytes brutos da resposta.
        #[arg(long)]
        raw: bool,
    },
    /// AORUS Waterforce (1044:7a4d). Envia só os pedidos de leitura D6, DE 00, DD,
    /// D9 01, D9 02, C7 e E8.
    Waterforce {
        /// Mostra também os primeiros 64 bytes de cada resposta.
        #[arg(long)]
        raw: bool,
    },
    /// Pentes DDR4 no SMBus da placa. Só lê o arquivo eeprom que o driver ee1004
    /// do kernel publica no sysfs; não abre /dev/i2c. Exige o
    /// acpi_enforce_resources=lax.
    Ram {
        /// Mostra também os 512 bytes do SPD de cada pente.
        #[arg(long)]
        raw: bool,
    },
    /// Controlador RGB de cada pente Kingston Fury DDR4 da API v2 (0x58 + slot do
    /// SPD). Só lê os registradores 0x0B (índice), 0x09 e 0x0E. Abre /dev/i2c-N e
    /// precisa de sudo. Não rode em sequência: séries de leituras com o efeito
    /// animando travaram o rainbow (docs/hardware.md).
    RamController,
    /// LCD do AORUS Waterforce (1044:7a4d). Só lê: envia o 99 E8 (modo) e
    /// depois só as leituras que o GIGABYTE Control Center faz para aquele modo
    /// (DF e EA nos modos 0 a 3 e 5; E9 e EA no 4; EA no 6; F3/F4/F5, FD e FA
    /// na mídia, 7 a 9; FC no carrossel, 11). Nunca envia comandos de escrita
    /// do LCD nem B6.
    WaterforceLcd {
        /// Mostra também os primeiros 64 bytes de cada resposta.
        #[arg(long)]
        raw: bool,
    },
}

#[derive(Subcommand)]
enum TelemetryDevice {
    /// AORUS Waterforce, pelo hwmon do kernel. Não envia nada ao aparelho.
    Waterforce {
        /// Repete a leitura a cada N segundos (mínimo 2) até Ctrl+C.
        #[arg(long, value_name = "SEGUNDOS", value_parser = parse_interval)]
        watch: Option<u64>,
    },
}

/// Argumento inválido, o mesmo código do clap.
const EXIT_USAGE: u8 = 2;
const EXIT_NOT_FOUND: u8 = 3;
const EXIT_PERMISSION: u8 = 4;
const EXIT_FAILURE: u8 = 5;

fn main() -> ExitCode {
    let cli = Cli::parse();
    let sys = cli.sys_root.as_path();
    match cli.command {
        Command::Probe {
            device: ProbeDevice::It5702 { raw },
        } => match probe_it5702(sys) {
            Ok((devnode, report)) => {
                print!("{}", format_report(&devnode, &report, raw));
                ExitCode::SUCCESS
            }
            Err(e) => fail(&e, exit_code(&e)),
        },
        Command::Probe {
            device: ProbeDevice::Waterforce { raw },
        } => match wf_probe::probe(sys) {
            Ok(report) => {
                print!("{}", format_waterforce_probe(&report, raw));
                if report.complete() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(EXIT_FAILURE)
                }
            }
            Err(e) => fail(&e, waterforce_probe_exit_code(&e)),
        },
        Command::Probe {
            device: ProbeDevice::WaterforceLcd { raw },
        } => match lcd::probe_lcd(sys) {
            Ok(report) => {
                print!("{}", format_lcd_probe(&report, raw));
                if report.complete() {
                    ExitCode::SUCCESS
                } else {
                    ExitCode::from(EXIT_FAILURE)
                }
            }
            Err(e) => fail(&e, waterforce_probe_exit_code(&e)),
        },
        Command::Probe {
            device: ProbeDevice::Ram { raw },
        } => probe_ram(sys, raw),
        Command::Probe {
            device: ProbeDevice::RamController,
        } => probe_ram_controller(sys, &cli.dev_root),
        Command::Lcd {
            device: LcdDevice::Waterforce { action },
        } => lcd_waterforce(sys, action),
        Command::Telemetry {
            device: TelemetryDevice::Waterforce { watch },
        } => {
            let mut note_shown = false;
            loop {
                match telemetry::read(sys) {
                    Ok(t) => {
                        print!("{}", format_telemetry(&t));
                        if let Some(note) = coolant_note(&t, &mut note_shown) {
                            eprintln!("{note}");
                        }
                    }
                    Err(e) => return fail(&e, telemetry_exit_code(&e)),
                }
                let Some(secs) = watch else {
                    return ExitCode::SUCCESS;
                };
                std::thread::sleep(Duration::from_secs(secs));
                println!();
            }
        }
        Command::Led {
            device:
                LedDevice::Waterforce {
                    effect,
                    colors,
                    brightness,
                    speed,
                    dry_run,
                },
        } => {
            let setting = match LedSetting::new(effect, &colors, brightness, speed) {
                Ok(s) => s,
                Err(e) => return fail(&e, EXIT_USAGE),
            };
            if dry_run {
                print!("{}", format_packets(&setting.packets()));
                return ExitCode::SUCCESS;
            }
            match led::apply(sys, &setting) {
                Ok(applied) => {
                    println!(
                        "{effect} aplicado em {} ({})",
                        applied.devnode.display(),
                        model_name(applied.model).unwrap_or("modelo desconhecido")
                    );
                    ExitCode::SUCCESS
                }
                Err(e) => fail(&e, led_exit_code(&e)),
            }
        }
        Command::Led {
            device: LedDevice::It5702 { action },
        } => led_it5702(sys, action),
        Command::Speed {
            device: SpeedDevice::Waterforce { action },
        } => speed_waterforce(sys, action),
        Command::Led {
            device:
                LedDevice::Ram {
                    command,
                    color,
                    brightness,
                    dry_run,
                    state_dir,
                    wait_ms,
                },
        } => {
            let paths = RamPaths {
                sys,
                dev: &cli.dev_root,
                state: &state_dir,
            };
            match command.as_str() {
                "restore" | "suspend" if color.is_some() || brightness.is_some() => fail(
                    &format!("--color e --brightness só valem com static, não com {command}"),
                    EXIT_USAGE,
                ),
                "restore" => ram_from_state(&paths, StateAction::Restore, wait_ms, dry_run),
                "suspend" => ram_from_state(&paths, StateAction::Suspend, wait_ms, dry_run),
                _ => match ram_command(&command, color, brightness) {
                    Ok(command) => led_ram(&paths, command, dry_run),
                    Err(e) => fail(&e, EXIT_USAGE),
                },
            }
        }
    }
}

fn led_it5702(sys: &Path, action: BoardLed) -> ExitCode {
    let (setting, dry_run) = match action {
        BoardLed::Static {
            color,
            brightness,
            dry_run,
        } => (board_led::Setting::Static { color, brightness }, dry_run),
        BoardLed::Off { dry_run } => (board_led::Setting::Off, dry_run),
    };
    if dry_run {
        print!("{}", format_packets(&setting.packets()));
        return ExitCode::SUCCESS;
    }
    match board_led::apply(sys, setting) {
        Ok(devnode) => {
            println!(
                "{setting} aplicado na fita do D_LED1 em {}\nNada foi gravado na flash do controlador.",
                devnode.display()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            let code = match &e {
                board_led::LedError::Probe(e) => exit_code(e),
                _ => EXIT_FAILURE,
            };
            fail(&e, code)
        }
    }
}

fn speed_waterforce(sys: &Path, action: WaterforceSpeed) -> ExitCode {
    let store = || {
        speed::state_dir()
            .map(SnapshotStore::new)
            .ok_or(SpeedError::NoStateDir)
    };
    let result = match action {
        WaterforceSpeed::Status => match speed::status(sys) {
            Ok(s) => {
                print!("{}", format_speed_status(&s));
                return ExitCode::SUCCESS;
            }
            Err(e) => Err(e),
        },
        WaterforceSpeed::Set {
            fan,
            pump,
            no_save,
            dry_run,
        } => {
            let save = !no_save;
            if dry_run {
                let (Some(fan), Some(pump)) = (fan, pump) else {
                    return fail(&"a simulação precisa de --fan e --pump", EXIT_USAGE);
                };
                let target = speed::Target {
                    fan: fan.wire(),
                    pump: pump.wire(),
                    fan_curve: None,
                    pump_curve: None,
                };
                print!("{}", format_packets(&target.packets(save)));
                return ExitCode::SUCCESS;
            }
            if no_save {
                eprintln!(
                    "halo: aviso: --no-save é experimental; não se sabe se o modo vale sem o B6 nem se continua depois de desligar"
                );
            }
            let request = SetRequest { fan, pump, save };
            store().and_then(|store| speed::set(sys, &store, &request).map(|a| (store, a)))
        }
        WaterforceSpeed::Curve {
            side,
            rpm,
            no_save,
            dry_run,
        } => {
            let curve = match Curve::flat(side, rpm) {
                Ok(c) => c,
                Err(e) => return fail(&e, EXIT_USAGE),
            };
            let save = !no_save;
            if dry_run {
                print!("{}", format_curve_simulation(&curve, save));
                return ExitCode::SUCCESS;
            }
            if no_save {
                eprintln!(
                    "halo: aviso: --no-save é experimental; a curva vale na hora, mas não se sabe se continua depois de desligar"
                );
            }
            let request = CurveRequest { curve, save };
            store().and_then(|store| speed::curve(sys, &store, &request).map(|a| (store, a)))
        }
        WaterforceSpeed::Restore { original } => {
            let which = if original {
                Which::Original
            } else {
                Which::Previous
            };
            store().and_then(|store| speed::restore(sys, &store, which).map(|a| (store, a)))
        }
    };
    match result {
        Ok((store, applied)) => {
            print!("{}", format_speed_applied(&store, &applied));
            ExitCode::SUCCESS
        }
        Err(e) => fail(&e, speed_exit_code(&e)),
    }
}

fn lcd_waterforce(sys: &Path, action: WaterforceLcd) -> ExitCode {
    let store = || {
        speed::state_dir()
            .map(LcdSnapshotStore::new)
            .ok_or(LcdModeError::NoStateDir)
    };
    let result = match action {
        WaterforceLcd::Set {
            mode,
            dry_run: true,
        } => {
            print!("{}", format_packets(&[mode.payload().to_vec()]));
            return ExitCode::SUCCESS;
        }
        WaterforceLcd::Set { mode, .. } => {
            store().and_then(|store| lcd_mode::set(sys, &store, mode).map(|a| (store, a)))
        }
        WaterforceLcd::Restore { original } => {
            let which = if original {
                Which::Original
            } else {
                Which::Previous
            };
            store().and_then(|store| lcd_mode::restore(sys, &store, which).map(|a| (store, a)))
        }
    };
    match result {
        Ok((store, applied)) => {
            print!("{}", format_lcd_applied(&store, &applied));
            let s = &applied.switched;
            if s.confirmed() {
                return ExitCode::SUCCESS;
            }
            let read = match s.after {
                Some(m) => format!("o aparelho diz que está no {}", format_lcd_mode(m)),
                None => "o aparelho não respondeu à leitura do modo".to_owned(),
            };
            fail(
                &format!(
                    "o E7 foi enviado, mas a troca não foi confirmada: {read}. Para voltar: halo lcd waterforce restore"
                ),
                EXIT_FAILURE,
            )
        }
        Err(e) => fail(&e, lcd_exit_code(&e)),
    }
}

fn lcd_exit_code(err: &LcdModeError) -> u8 {
    match err {
        LcdModeError::NotFound | LcdModeError::Open(OpenError::NotFound(_)) => EXIT_NOT_FOUND,
        LcdModeError::Open(OpenError::PermissionDenied(_)) => EXIT_PERMISSION,
        _ => EXIT_FAILURE,
    }
}

fn format_lcd_mode(mode: i16) -> String {
    format!(
        "modo {mode} ({})",
        lcd::mode_name(mode).unwrap_or("desconhecido")
    )
}

fn format_lcd_applied(store: &LcdSnapshotStore, a: &lcd_mode::Applied) -> String {
    let s = &a.switched;
    let mut out = String::new();
    let _ = writeln!(out, "Antes:  {}", format_lcd_mode(i16::from(s.before.mode)));
    let after = s.after.map_or("sem resposta".to_owned(), format_lcd_mode);
    let _ = writeln!(out, "Agora:  {after}");
    if s.before.logo_missing() {
        let _ = writeln!(
            out,
            "Aviso: o aparelho não respondeu à leitura do logo (E9). O snapshot ficou sem ele, e uma volta a este Faith5 usa o param 0."
        );
    }
    let _ = writeln!(
        out,
        "Snapshot anterior: {}",
        store.path(Which::Previous).display()
    );
    let created = if s.original_created {
        " (criado agora)"
    } else {
        ""
    };
    let _ = writeln!(
        out,
        "Snapshot original: {}{created}",
        store.path(Which::Original).display()
    );
    let _ = writeln!(
        out,
        "Enviado a {} ({}):",
        a.devnode.display(),
        model_name(s.before.model).unwrap_or("modelo desconhecido")
    );
    out.push_str(&format_packets(&[s.payload.to_vec()]));
    let _ = writeln!(
        out,
        "O halo não salvou o modo no aparelho. Uma aplicação de LED ou de velocidade termina com B6 e pode salvá-lo."
    );
    let _ = writeln!(out, "Para voltar: halo lcd waterforce restore");
    out
}

fn speed_exit_code(err: &SpeedError) -> u8 {
    match err {
        SpeedError::NotFound | SpeedError::Open(OpenError::NotFound(_)) => EXIT_NOT_FOUND,
        SpeedError::Open(OpenError::PermissionDenied(_)) => EXIT_PERMISSION,
        SpeedError::NoSide
        | SpeedError::CurrentModeUnknown { .. }
        | SpeedError::OtherSideUnknown { .. } => EXIT_USAGE,
        _ => EXIT_FAILURE,
    }
}

/// Pacotes da curva, com o `E5` do outro lado marcado: o modo dele só é
/// conhecido lendo o `DD` na gravação.
fn format_curve_simulation(curve: &Curve, save: bool) -> String {
    let any = SpeedMode(speed::mode::BALANCED);
    let target = curve
        .target(any, any)
        .expect("Balanced é um modo que o halo repete");
    let other = match curve.side() {
        Side::Fan => Side::Pump,
        Side::Pump => Side::Fan,
    };
    let mut out = String::new();
    for p in target.packets(save) {
        if p[1] == 0xE5 && p[2] == other.wire() {
            let _ = writeln!(
                out,
                "99 E5 {:02X} ?? 00   (?? = modo atual da {}, lido no DD na gravação)",
                other.wire(),
                other.name()
            );
        } else {
            out.push_str(&format_packets(&[p]));
        }
    }
    out
}

fn format_curve(points: &[CurvePoint]) -> String {
    let points: Vec<String> = points
        .iter()
        .map(|p| format!("{} °C {} RPM", p.celsius, p.rpm))
        .collect();
    points.join(", ")
}

fn format_speed_status(s: &SpeedStatus) -> String {
    let st = &s.state;
    let mut out = String::new();
    let model = match model_name(st.model) {
        Some(name) => format!("{name} [{}]", st.model),
        None => format!("desconhecido [{}]", st.model),
    };
    let _ = writeln!(out, "Dispositivo:  {}", s.devnode.display());
    let _ = writeln!(out, "Modelo:       {model}");
    let _ = writeln!(
        out,
        "Fan:          {}",
        format_speed_mode(SpeedMode(st.fan_mode))
    );
    let _ = writeln!(
        out,
        "Bomba:        {}",
        format_speed_mode(SpeedMode(st.pump_mode))
    );
    for (side, mode, curve, query) in [
        (Side::Fan, st.fan_mode, &st.fan_curve, "D9 01"),
        (Side::Pump, st.pump_mode, &st.pump_curve, "D9 02"),
    ] {
        let mode = SpeedMode(mode);
        let active = if mode.0 == speed::mode::CUSTOMIZED {
            "ativo".to_owned()
        } else {
            format!(
                "não ativo: a {} está em {}",
                side.name(),
                mode.name().unwrap_or("modo desconhecido")
            )
        };
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "Slot Customized da {} ({query}), {active}:",
            side.name()
        );
        let _ = writeln!(out, "  {}", format_curve(curve));
        if let Some(reference) = speed::reference_curve(st.model, side, mode) {
            let _ = writeln!(
                out,
                "Curva do preset {}, referência da interface do GCC (não lida do aparelho):",
                mode.name().unwrap_or("?")
            );
            let _ = writeln!(out, "  {}", format_curve(&reference));
        }
    }
    out
}

fn format_speed_applied(store: &SnapshotStore, a: &speed::Applied) -> String {
    let w = &a.written;
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Antes:  fan {}, bomba {}",
        format_speed_mode(SpeedMode(w.before.fan_mode)),
        format_speed_mode(SpeedMode(w.before.pump_mode))
    );
    let _ = writeln!(
        out,
        "Snapshot anterior: {}",
        store.path(Which::Previous).display()
    );
    let created = if w.original_created {
        " (criado agora)"
    } else {
        ""
    };
    let _ = writeln!(
        out,
        "Snapshot original: {}{created}",
        store.path(Which::Original).display()
    );
    let _ = writeln!(
        out,
        "Enviado a {} ({}):",
        a.devnode.display(),
        model_name(w.before.model).unwrap_or("modelo desconhecido")
    );
    out.push_str(&format_packets(&w.packets));
    out
}

fn parse_color(s: &str) -> Result<Rgb, String> {
    s.parse().map_err(|e: led::LedError| e.to_string())
}

fn parse_board_brightness(s: &str) -> Result<board_led::Brightness, String> {
    s.parse()
        .ok()
        .and_then(board_led::Brightness::new)
        .ok_or_else(|| format!("brilho inválido `{s}`: use de 1 a 9"))
}

/// Um pacote por linha, em hexadecimal, sem o preenchimento de zeros.
fn format_packets(packets: &[Vec<u8>]) -> String {
    let mut out = String::new();
    for p in packets {
        let hex: Vec<String> = p.iter().map(|b| format!("{b:02X}")).collect();
        let _ = writeln!(out, "{}", hex.join(" "));
    }
    out
}

fn led_exit_code(err: &ApplyError) -> u8 {
    match err {
        ApplyError::NotFound | ApplyError::Open(OpenError::NotFound(_)) => EXIT_NOT_FOUND,
        ApplyError::Open(OpenError::PermissionDenied(_)) => EXIT_PERMISSION,
        _ => EXIT_FAILURE,
    }
}

fn fail(err: &dyn std::fmt::Display, code: u8) -> ExitCode {
    eprintln!("halo: {err}");
    ExitCode::from(code)
}

fn parse_interval(s: &str) -> Result<u64, String> {
    let secs: u64 = s
        .parse()
        .map_err(|_| format!("`{s}` não é um número de segundos"))?;
    if secs < MIN_INTERVAL_SECS {
        return Err(format!(
            "o intervalo mínimo é {MIN_INTERVAL_SECS} segundos (o driver só atualiza o status a cada 2 s)"
        ));
    }
    Ok(secs)
}

fn probe_it5702(sys_root: &Path) -> Result<(PathBuf, It5702Report), ProbeError> {
    let info = it5702::find(&sys_root.join("class/hidraw"))?;
    let device = Hidraw::open(&info.devnode).map_err(ProbeError::Open)?;
    let report = it5702::read_config(&device)?;
    Ok((info.devnode, report))
}

fn exit_code(err: &ProbeError) -> u8 {
    match err {
        ProbeError::NotFound | ProbeError::Open(OpenError::NotFound(_)) => EXIT_NOT_FOUND,
        ProbeError::Open(OpenError::PermissionDenied(_)) => EXIT_PERMISSION,
        _ => EXIT_FAILURE,
    }
}

fn waterforce_probe_exit_code(err: &wf_probe::ProbeError) -> u8 {
    match err {
        wf_probe::ProbeError::NotFound | wf_probe::ProbeError::Open(OpenError::NotFound(_)) => {
            EXIT_NOT_FOUND
        }
        wf_probe::ProbeError::Open(OpenError::PermissionDenied(_)) => EXIT_PERMISSION,
        _ => EXIT_FAILURE,
    }
}

/// O que aconteceu com uma instância do `ee1004`, para o código de saída.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RamOutcome {
    Decoded,
    /// SPD sem 512 bytes.
    Short,
    PermissionDenied,
    NoResponse,
    Failed,
}

/// `0` com algum SPD decodificado; senão `4` com algum `EACCES`, ou `5`. A
/// falta de adaptador ou de `ee1004` (código 3) é tratada antes.
fn ram_exit_code(outcomes: &[RamOutcome]) -> u8 {
    if outcomes.contains(&RamOutcome::Decoded) {
        0
    } else if outcomes.contains(&RamOutcome::PermissionDenied) {
        EXIT_PERMISSION
    } else {
        EXIT_FAILURE
    }
}

const RAM_DOC: &str = "Veja \"RAM Kingston DDR4\" em docs/hardware.md.";

fn ram_find_message(err: &ram::FindError) -> String {
    match err {
        ram::FindError::NoAdapter => format!(
            "o SMBus da placa não está registrado: nenhum adaptador \"{}\" no sysfs. \
             O kernel só o cria com o parâmetro de boot acpi_enforce_resources=lax. {RAM_DOC}",
            ram::ADAPTER_PREFIX
        ),
        ram::FindError::NoEe1004 { adapters } => format!(
            "o SMBus está registrado ({}), mas o driver ee1004 não tem nenhuma instância nele: \
             o módulo não está carregado ou o kernel não achou pentes. Não é falta do \
             acpi_enforce_resources=lax, que já criou o adaptador. {RAM_DOC}",
            adapters.join(", ")
        ),
        ram::FindError::Io(_) => err.to_string(),
    }
}

/// Falha antes de qualquer transação nos controladores da RAM.
#[derive(Debug)]
enum ControllerError {
    Locate(controller::LocateError),
    Open(controller::OpenError),
}

fn controller_exit_code(err: &ControllerError) -> u8 {
    use controller::{LocateError, OpenError};
    match err {
        ControllerError::Locate(LocateError::Find(ram::FindError::Io(_))) => EXIT_FAILURE,
        ControllerError::Locate(LocateError::SpdUnreadable {
            permission_denied, ..
        }) => {
            if *permission_denied {
                EXIT_PERMISSION
            } else {
                EXIT_FAILURE
            }
        }
        ControllerError::Locate(_) => EXIT_NOT_FOUND,
        ControllerError::Open(OpenError::PermissionDenied(_)) => EXIT_PERMISSION,
        ControllerError::Open(_) => EXIT_FAILURE,
    }
}

fn controller_message(err: &ControllerError) -> String {
    use controller::{LocateError, OpenError};
    match err {
        ControllerError::Locate(LocateError::Find(e @ ram::FindError::Io(_))) => e.to_string(),
        ControllerError::Locate(LocateError::Find(e)) => ram_find_message(e),
        ControllerError::Locate(e) => e.to_string(),
        ControllerError::Open(e @ OpenError::PermissionDenied(_)) => format!(
            "{e}: o comando precisa de root; rode com sudo. O nó do SMBus fica restrito ao \
             root de propósito, porque o VRM e os DACs de tensão estão no mesmo barramento \
             (ver docs/permissions.md). Nada foi enviado."
        ),
        ControllerError::Open(e) => e.to_string(),
    }
}

/// Acha os pentes da API v2 e abre o nó do adaptador deles.
fn open_controllers(
    sys: &Path,
    dev: &Path,
) -> Result<(controller::Target, controller::I2cDev), ControllerError> {
    let target = controller::locate(sys, dev).map_err(ControllerError::Locate)?;
    let addrs: Vec<controller::Controller> = target.modules.iter().map(|m| m.controller).collect();
    let bus = controller::I2cDev::open(&target.node, &addrs).map_err(ControllerError::Open)?;
    Ok((target, bus))
}

/// `0` se todos responderam; senão `3` se todas as falhas foram `ENXIO`, ou `5`.
fn read_exit_code(results: &[Result<controller::Registers, controller::ReadError>]) -> u8 {
    match controller::read_outcome(results) {
        controller::ReadOutcome::AllOk => 0,
        controller::ReadOutcome::NoResponse => EXIT_NOT_FOUND,
        controller::ReadOutcome::Failed => EXIT_FAILURE,
    }
}

fn format_controllers(
    target: &controller::Target,
    results: &[Result<controller::Registers, controller::ReadError>],
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Adaptador:  {}", target.adapter);
    let _ = writeln!(out, "Nó:         {}", target.node.display());
    for (m, r) in target.modules.iter().zip(results) {
        let _ = writeln!(out);
        let _ = writeln!(
            out,
            "{} -> controlador 0x{:02x}",
            m.instance,
            m.controller.address()
        );
        match r {
            Ok(regs) => {
                let style = match controller::style_name(regs.style) {
                    Some(name) => format!("0x{:02X} ({name})", regs.style),
                    None => format!("0x{:02X}", regs.style),
                };
                let _ = writeln!(out, "  Índice:      0x{:02X} (0x0B)", regs.index);
                let _ = writeln!(out, "  Estilo:      {style}");
                let _ = writeln!(out, "  Velocidade:  0x{:02X}", regs.speed);
            }
            Err(e) => {
                let _ = writeln!(out, "  Leitura:     {e}");
            }
        }
    }
    let _ = writeln!(out);
    let _ = writeln!(out, "{RAM_READ_WARNING}");
    out
}

const RAM_READ_WARNING: &str = "Aviso: não rode este comando em sequência. Séries de leituras \
com o efeito animando já travaram o rainbow e mudaram o índice dos pentes \
(ver \"Teste de controle\" em docs/hardware.md).";

fn apply_exit_code(err: &controller::ApplyError) -> u8 {
    match err {
        controller::ApplyError::NoResponse { .. } => EXIT_NOT_FOUND,
        _ => EXIT_FAILURE,
    }
}

/// Monta o comando antes de qualquer acesso: `static` exige `--color`, e os
/// outros recusam `--color` e `--brightness`. O clap já recusou cor fora de
/// `RRGGBB` e brilho fora de 0 a 100.
fn ram_command(
    name: &str,
    color: Option<Rgb>,
    brightness: Option<u8>,
) -> Result<controller::RamCommand, controller::CommandError> {
    controller::RamCommand::build(name, color, brightness)
}

/// Caminhos do `led ram`: sysfs, `/dev` e o diretório do estado.
struct RamPaths<'a> {
    sys: &'a Path,
    dev: &'a Path,
    state: &'a Path,
}

fn print_dry_run(title: &str, commands: &[controller::RamCommand]) {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "Simulação de \"{title}\" nos pentes 0x5a e 0x5b (nada é aberto):"
    );
    for &command in commands {
        for step in controller::dry_run_lines(command) {
            let _ = writeln!(out, "  {step}");
        }
    }
    print!("{out}");
}

fn module_list(target: &controller::Target) -> String {
    target
        .modules
        .iter()
        .map(|m| format!("{} (0x{:02x})", m.instance, m.controller.address()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Aplica `commands`, um plano depois do outro, nos pentes de `target`.
/// Devolve o nó aberto, com o `flock`: quem grava o estado o segura até
/// terminar, para dois `halo led ram` não gravarem fora de ordem.
fn apply_commands(
    target: &controller::Target,
    commands: &[controller::RamCommand],
) -> Result<controller::I2cDev, ExitCode> {
    let addrs: Vec<controller::Controller> = target.modules.iter().map(|m| m.controller).collect();
    let mut bus = controller::I2cDev::open(&target.node, &addrs).map_err(|e| {
        let e = ControllerError::Open(e);
        fail(&controller_message(&e), controller_exit_code(&e))
    })?;
    for &command in commands {
        controller::apply(&mut bus, &controller::plan(command, &addrs))
            .map_err(|e| fail(&e, apply_exit_code(&e)))?;
    }
    Ok(bus)
}

fn led_ram(paths: &RamPaths, command: controller::RamCommand, dry_run: bool) -> ExitCode {
    if dry_run {
        print_dry_run(&command.label(), &[command]);
        return ExitCode::SUCCESS;
    }
    let target = match controller::locate(paths.sys, paths.dev) {
        Ok(t) => t,
        Err(e) => {
            let e = ControllerError::Locate(e);
            return fail(&controller_message(&e), controller_exit_code(&e));
        }
    };
    // O lock do nó fica até o estado ser gravado.
    let _bus = match apply_commands(&target, &[command]) {
        Ok(bus) => bus,
        Err(code) => return code,
    };
    println!("{} aplicado em {}", command.label(), module_list(&target));
    save_ram_state(paths.state, &target, command)
}

/// Grava o estado depois de um comando aplicado. O estado anterior só serve
/// para manter o efeito no `off` e no `on`; inválido, conta como ausente.
fn save_ram_state(
    dir: &Path,
    target: &controller::Target,
    command: controller::RamCommand,
) -> ExitCode {
    let previous = match ram::state::load(dir) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("halo: aviso: estado anterior ignorado: {e}");
            None
        }
    };
    let spd = target.modules.iter().map(|m| m.instance.clone()).collect();
    let state = ram::state::SavedState::after(previous.as_ref(), command, spd);
    match ram::state::save(dir, &state) {
        Ok(()) => {
            println!(
                "estado salvo em {} ({})",
                dir.join(ram::state::FILE_NAME).display(),
                state.label()
            );
            ExitCode::SUCCESS
        }
        Err(ram::state::SaveError::NotSaved(e)) => fail(
            &format!(
                "os pentes foram alterados, mas o estado não foi salvo em {}: {e}. \
                 O restore no boot e ao acordar vai usar o estado anterior",
                dir.display()
            ),
            EXIT_FAILURE,
        ),
        Err(e @ ram::state::SaveError::NotDurable(_)) => fail(
            &format!(
                "o estado novo foi gravado em {} ({}), mas pode não sobreviver a um \
                 corte de energia: {e}",
                dir.join(ram::state::FILE_NAME).display(),
                state.label()
            ),
            EXIT_FAILURE,
        ),
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StateAction {
    /// Reaplica o estado salvo (boot e ao acordar).
    Restore,
    /// Apaga ao suspender (`setDRAMDDR5_AllOff`), sem gravar.
    Suspend,
}

/// `restore` e `suspend`: leem o estado e nunca o gravam.
fn ram_from_state(paths: &RamPaths, action: StateAction, wait_ms: u64, dry_run: bool) -> ExitCode {
    let file = paths.state.join(ram::state::FILE_NAME);
    let state = match ram::state::load(paths.state) {
        Ok(Some(s)) => s,
        Ok(None) => {
            println!("nenhum estado salvo em {}; nada a fazer", file.display());
            return ExitCode::SUCCESS;
        }
        Err(e) => return fail(&e, EXIT_FAILURE),
    };
    let (name, commands) = match action {
        StateAction::Restore => ("restore", state.restore_commands()),
        StateAction::Suspend => ("suspend", vec![controller::RamCommand::Off]),
    };
    let title = format!("{name} ({})", state.label());
    if dry_run {
        print_dry_run(&title, &commands);
        return ExitCode::SUCCESS;
    }
    let target = match action {
        StateAction::Restore => match wait_for_modules(paths, &state.spd, wait_ms) {
            Ok(t) => t,
            Err(code) => return code,
        },
        StateAction::Suspend => match controller::locate(paths.sys, paths.dev) {
            Ok(t) => t,
            Err(e) => {
                let e = ControllerError::Locate(e);
                return fail(&controller_message(&e), controller_exit_code(&e));
            }
        },
    };
    if let Err(code) = apply_commands(&target, &commands) {
        return code;
    }
    println!("{title} aplicado em {}", module_list(&target));
    ExitCode::SUCCESS
}

/// Espera até `wait_ms` que os pentes controláveis sejam exatamente `saved`,
/// consultando o sysfs a cada 500 ms, sem abrir o nó.
fn wait_for_modules(
    paths: &RamPaths,
    saved: &[String],
    wait_ms: u64,
) -> Result<controller::Target, ExitCode> {
    let deadline = std::time::Instant::now() + Duration::from_millis(wait_ms);
    let mut want: Vec<String> = saved.to_vec();
    want.sort_unstable();
    let sorted = |t: &controller::Target| {
        let mut v: Vec<String> = t.modules.iter().map(|m| m.instance.clone()).collect();
        v.sort_unstable();
        v
    };
    loop {
        let found = match controller::locate(paths.sys, paths.dev) {
            Ok(t) if sorted(&t) == want => return Ok(t),
            other => other,
        };
        let now = std::time::Instant::now();
        if now >= deadline {
            return Err(match found {
                Ok(t) => {
                    let have = sorted(&t);
                    let missing: Vec<&str> = want
                        .iter()
                        .filter(|w| !have.contains(w))
                        .map(String::as_str)
                        .collect();
                    let extra: Vec<&str> = have
                        .iter()
                        .filter(|h| !want.contains(h))
                        .map(String::as_str)
                        .collect();
                    let mut msg = format!(
                        "os pentes não batem com o estado salvo depois de {} ms; nada foi escrito.",
                        wait_ms
                    );
                    if !missing.is_empty() {
                        msg.push_str(&format!(" Faltam: {}.", missing.join(", ")));
                    }
                    if !extra.is_empty() {
                        msg.push_str(&format!(" Sobram: {}.", extra.join(", ")));
                    }
                    msg.push_str(" Um novo halo led ram grava o conjunto atual.");
                    fail(&msg, EXIT_NOT_FOUND)
                }
                Err(e) => {
                    let e = ControllerError::Locate(e);
                    fail(
                        &format!(
                            "os pentes salvos ({}) não apareceram em {} ms; nada foi escrito: {}",
                            saved.join(", "),
                            wait_ms,
                            controller_message(&e)
                        ),
                        controller_exit_code(&e),
                    )
                }
            });
        }
        std::thread::sleep((deadline - now).min(Duration::from_millis(500)));
    }
}

fn probe_ram_controller(sys: &Path, dev: &Path) -> ExitCode {
    let (target, mut bus) = match open_controllers(sys, dev) {
        Ok(v) => v,
        Err(e) => return fail(&controller_message(&e), controller_exit_code(&e)),
    };
    let results = controller::read_controllers(&mut bus, &target.modules);
    print!("{}", format_controllers(&target, &results));
    ExitCode::from(read_exit_code(&results))
}

fn probe_ram(sys: &Path, raw: bool) -> ExitCode {
    let slots = match ram::find(sys) {
        Ok(s) => s,
        Err(e @ ram::FindError::Io(_)) => return fail(&e, EXIT_FAILURE),
        Err(e) => return fail(&ram_find_message(&e), EXIT_NOT_FOUND),
    };
    let (text, outcomes) = format_ram(&slots, raw);
    print!("{text}");
    ExitCode::from(ram_exit_code(&outcomes))
}

fn format_ram(slots: &[ram::SpdSlot], raw: bool) -> (String, Vec<RamOutcome>) {
    let mut out = String::new();
    let mut outcomes = Vec::new();
    for (i, s) in slots.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let _ = writeln!(out, "{} em {}", s.instance, s.adapter);
        let _ = writeln!(
            out,
            "  SPD:          0x{:02x} (slot {})",
            s.address,
            s.slot()
        );
        let bytes = match &s.read {
            ram::SpdRead::Bytes(b) => b,
            ram::SpdRead::NoResponse => {
                let _ = writeln!(out, "  Leitura:      sem resposta (ENXIO)");
                outcomes.push(RamOutcome::NoResponse);
                continue;
            }
            ram::SpdRead::PermissionDenied => {
                let _ = writeln!(out, "  Leitura:      sem permissão (EACCES)");
                outcomes.push(RamOutcome::PermissionDenied);
                continue;
            }
            ram::SpdRead::Failed(e) => {
                let _ = writeln!(out, "  Leitura:      erro: {e}");
                outcomes.push(RamOutcome::Failed);
                continue;
            }
        };
        let info = match ram::decode(bytes) {
            Ok(info) => info,
            Err(e) => {
                let _ = writeln!(out, "  Leitura:      erro: {e}");
                outcomes.push(RamOutcome::Short);
                continue;
            }
        };
        outcomes.push(RamOutcome::Decoded);
        out.push_str(&format_spd(&info));
        if raw {
            let _ = writeln!(out, "  Bytes brutos:");
            for (row, chunk) in bytes.chunks(16).enumerate() {
                let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
                let _ = writeln!(out, "    {:03x}: {}", row * 16, hex.join(" "));
            }
        }
    }
    (out, outcomes)
}

fn format_spd(info: &ram::SpdInfo) -> String {
    let mut out = String::new();
    let kind = if info.is_ddr4() {
        format!("DDR4 [0x{:02X}]", info.memory_type)
    } else {
        format!("0x{:02X} (não é DDR4)", info.memory_type)
    };
    let [m0, m1] = info.manufacturer;
    let maker = if info.is_kingston() {
        format!("Kingston [{m0:02x} {m1:02x}]")
    } else {
        format!("{m0:02x} {m1:02x}")
    };
    let _ = writeln!(out, "  Tipo:         {kind}");
    let _ = writeln!(out, "  Fabricante:   {maker}");
    let _ = writeln!(out, "  Part number:  {}", info.part_number);
    let verdict = match info.verdict {
        ram::Verdict::NotDdr4 => "sem veredito (não é DDR4)".to_owned(),
        ram::Verdict::NotKingston => "não é Kingston, sem veredito".to_owned(),
        ram::Verdict::Supported { brand, model, name } => {
            let detail = format!(
                "marca {}, modelo {model}, byte 360 = 0x{:02X}",
                brand.letter(),
                info.rgb_type
            );
            match name {
                Some(name) => format!("suportado pelo FURY CTRL: {name} ({detail})"),
                None => format!(
                    "suportado pelo FURY CTRL: modelo desconhecido 0x{model:02X} ({detail})"
                ),
            }
        }
        ram::Verdict::NotSupported { reason } => format!("não suportado: {reason}"),
    };
    let _ = writeln!(out, "  RGB:          {verdict}");
    out
}

fn telemetry_exit_code(err: &TelemetryError) -> u8 {
    match err {
        TelemetryError::NotFound | TelemetryError::DriverNotLoaded => EXIT_NOT_FOUND,
        _ => EXIT_FAILURE,
    }
}

const COOLANT_NOTE: &str = "Nota: a temperatura do líquido informada pelo aparelho é impossível \
(acima de 100 °C). O Castor3 já informou valores assim, que só voltaram ao normal depois de \
desligar o PC com corte de energia. Veja \"Bomba plana e temperatura errada no DA\" em docs/hardware.md.";

/// Nota para o stderr na primeira leitura inválida da execução.
fn coolant_note(t: &Telemetry, shown: &mut bool) -> Option<&'static str> {
    if *shown || !matches!(t.coolant(), Coolant::Implausible(_)) {
        return None;
    }
    *shown = true;
    Some(COOLANT_NOTE)
}

fn format_telemetry(t: &Telemetry) -> String {
    let mut out = String::new();
    match t.coolant() {
        Coolant::Valid(_) => {
            let temp = format!("{:.1}", t.coolant_celsius()).replace('.', ",");
            let _ = writeln!(out, "Líquido:  {temp} °C");
        }
        Coolant::Implausible(m) => {
            let _ = writeln!(
                out,
                "Líquido:  inválido (o aparelho informou {} °C)",
                m / 1000
            );
        }
    }
    let _ = writeln!(
        out,
        "Fan:      {} RPM, duty {} ({}%)",
        t.fan_rpm,
        t.fan_duty,
        Telemetry::duty_percent(t.fan_duty)
    );
    let _ = writeln!(
        out,
        "Bomba:    {} RPM, duty {} ({}%)",
        t.pump_rpm,
        t.pump_duty,
        Telemetry::duty_percent(t.pump_duty)
    );
    out
}

fn format_lcd_reading(query: LcdQuery, reading: &LcdReading) -> String {
    match reading {
        LcdReading::Mode(m) => {
            format!("modo {m}, {}", lcd::mode_name(*m).unwrap_or("desconhecido"))
        }
        LcdReading::Display { items, byte11 } => {
            let on: Vec<&str> = lcd::DISPLAY_ITEMS
                .iter()
                .zip(items)
                .filter(|(_, on)| **on)
                .map(|(name, _)| *name)
                .collect();
            let list = if on.is_empty() {
                "nenhum item ligado".to_owned()
            } else {
                on.join(", ")
            };
            format!("{list} (r[11] = 0x{byte11:02x})")
        }
        LcdReading::ZoneColor(a, b) => format!("zona 1 {a}, zona 2 {b}"),
        LcdReading::Logo(v) => format!("{v}"),
        LcdReading::MediaCount(n) => format!("{n} arquivo(s)"),
        LcdReading::MediaItem { looped, name } => {
            let index = match query {
                LcdQuery::MediaItem { index, .. } => index,
                _ => 0,
            };
            format!("{index}: {name}{}", if *looped { " (no loop)" } else { "" })
        }
        LcdReading::MediaLoop { interval, indices } => {
            format!("intervalo {interval}, itens {indices:?}")
        }
        LcdReading::DiskFree(kib) => format!("{kib} KiB"),
        LcdReading::Carousel { interval, modes } => {
            format!("intervalo {interval}, modos {modes:?}")
        }
    }
}

fn format_lcd_probe(r: &lcd::LcdReport, raw: bool) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Dispositivo:        {}", r.devnode.display());
    let _ = writeln!(
        out,
        "Nome HID:           {}",
        r.hid_name.as_deref().unwrap_or("(sem nome)")
    );
    for result in &r.results {
        let label = match result.query {
            LcdQuery::Mode => "Modo (E8):          ",
            LcdQuery::Display => "Itens (DF):         ",
            LcdQuery::ZoneColor { .. } => "Cores (EA):         ",
            LcdQuery::Logo => "Logo (E9):          ",
            LcdQuery::MediaPrepare { .. } => "Lista (F3):         ",
            LcdQuery::MediaCount { .. } => "Mídia (F4):         ",
            LcdQuery::MediaItem { .. } => "Arquivo (F5):       ",
            LcdQuery::MediaLoop { .. } => "Loop (FD):          ",
            LcdQuery::DiskFree { .. } => "Espaço livre (FA):  ",
            LcdQuery::Carousel => "Carrossel (FC):     ",
        };
        let value = match (&result.response, result.reading()) {
            (None, _) if !result.query.expects_response() => "enviado (sem resposta)".to_owned(),
            (None, _) => "sem resposta em 2 s".to_owned(),
            (Some(_), Some(reading)) => format_lcd_reading(result.query, &reading),
            (Some(_), None) => "resposta curta".to_owned(),
        };
        let _ = writeln!(out, "{label} {value}");
    }
    if r.timed_out {
        let _ = writeln!(
            out,
            "O prazo de {} s com o aparelho acabou; as leituras seguintes não foram enviadas.",
            lcd::PROBE_BUDGET.as_secs()
        );
    }
    match r.mode() {
        None => {
            let _ = writeln!(
                out,
                "O modo não respondeu; nenhuma outra leitura foi enviada."
            );
        }
        Some(m) if r.results.len() == 1 => {
            let _ = writeln!(out, "O GCC não lê mais nada do LCD no modo {m}.");
        }
        Some(_) => {}
    }
    if raw {
        for result in &r.results {
            let Some(response) = &result.response else {
                continue;
            };
            let _ = writeln!(out, "Resposta {}:", result.query);
            write_hex(&mut out, &response[..response.len().min(64)]);
        }
    }
    out
}

fn format_waterforce_probe(r: &ProbeReport, raw: bool) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Dispositivo:        {}", r.devnode.display());
    let _ = writeln!(
        out,
        "Nome HID:           {}",
        r.hid_name.as_deref().unwrap_or("(sem nome)")
    );
    for result in &r.results {
        let label = match result.query {
            ReadQuery::Firmware => "Firmware (D6):      ",
            ReadQuery::Model => "Modelo (DE):        ",
            ReadQuery::SpeedModes => "Modos (DD):         ",
            ReadQuery::FanCurve => "Curva da fan (D9):  ",
            ReadQuery::PumpCurve => "Curva da bomba (D9):",
            ReadQuery::FanQty => "Fans RGB (C7):      ",
            ReadQuery::LcdMode => "LCD (E8):           ",
        };
        let value = match (&result.response, result.reading()) {
            (None, _) => "sem resposta em 2 s".to_owned(),
            (Some(_), Some(reading)) => format_reading(reading),
            (Some(_), None) => "resposta curta".to_owned(),
        };
        let _ = writeln!(out, "{label} {value}");
    }
    if raw {
        for result in &r.results {
            let Some(response) = &result.response else {
                continue;
            };
            let payload: Vec<String> = result
                .query
                .payload()
                .iter()
                .map(|b| format!("{b:02X}"))
                .collect();
            let _ = writeln!(out, "Resposta {}:", payload.join(" "));
            write_hex(&mut out, &response[..response.len().min(64)]);
        }
    }
    out
}

fn format_reading(reading: Reading) -> String {
    match reading {
        Reading::Firmware { major, minor } => format!("{major}.{minor}"),
        Reading::Model(index) => match model_name(index) {
            Some(name) => format!("{name} [{index}]"),
            None => format!("desconhecido [{index}]"),
        },
        Reading::SpeedModes { fan, pump } => format!(
            "fan {}, bomba {}",
            format_speed_mode(fan),
            format_speed_mode(pump)
        ),
        Reading::Curve(points) => format_curve(&points),
        Reading::FanQty(n) => n.to_string(),
        Reading::LcdMode(mode) => format!("modo {mode}"),
    }
}

fn format_speed_mode(mode: SpeedMode) -> String {
    format!("{} [{}]", mode.name().unwrap_or("desconhecido"), mode.0)
}

fn write_hex(out: &mut String, bytes: &[u8]) {
    for (i, chunk) in bytes.chunks(16).enumerate() {
        let hex: Vec<String> = chunk.iter().map(|b| format!("{b:02x}")).collect();
        let _ = writeln!(out, "  {:02x}: {}", i * 16, hex.join(" "));
    }
}

fn format_report(devnode: &std::path::Path, r: &It5702Report, raw: bool) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "Dispositivo:        {}", devnode.display());
    let _ = writeln!(out, "Produto:            {}", r.product_name);
    let _ = writeln!(out, "Código do produto:  0x{:02X}", r.product);
    let _ = writeln!(out, "Firmware:           {}", r.firmware_version());
    let _ = writeln!(out, "Número do disp.:    {}", r.device_num);
    let _ = writeln!(out, "Detecção de fitas:  0x{:02X}", r.strip_detect);
    let _ = writeln!(out, "Comandos suportados: 0x{:02X}", r.support_cmd_flag);
    let _ = writeln!(out, "Chip id:            0x{:08X}", r.chip_id);
    let _ = writeln!(out, "Fitas ARGB:");
    for (i, c) in r.led_counts().iter().enumerate() {
        let note = if c.known { "" } else { " (valor desconhecido)" };
        let _ = writeln!(
            out,
            "  fita {i}: até {} LEDs [0x{:X}]{note}",
            c.limit, c.raw
        );
    }
    let _ = writeln!(out, "Calibração:");
    let _ = writeln!(out, "  cal_strip0: 0x{:08X}", r.cal_strip0);
    let _ = writeln!(out, "  cal_strip1: 0x{:08X}", r.cal_strip1);
    let _ = writeln!(out, "  rgb_cali:   0x{:08X}", r.rgb_cali);
    let _ = writeln!(out, "  cal_spare0: 0x{:08X}", r.cal_spare0);
    let _ = writeln!(out, "  cal_spare1: 0x{:08X}", r.cal_spare1);
    if raw {
        let _ = writeln!(out, "Bytes brutos:");
        write_hex(&mut out, &r.raw);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn report() -> It5702Report {
        let mut r = [0u8; 64];
        r[0] = 0xCC;
        r[4..8].copy_from_slice(&[1, 2, 3, 4]);
        r[8] = 0x10;
        r[12..18].copy_from_slice(b"IT5702");
        it5702::decode(&r).unwrap()
    }

    #[test]
    fn saida_rotulada() {
        let out = format_report(Path::new("/dev/hidraw5"), &report(), false);
        assert!(out.contains("Dispositivo:        /dev/hidraw5"));
        assert!(out.contains("Produto:            IT5702"));
        assert!(out.contains("Firmware:           1.2.3.4"));
        assert!(out.contains("fita 0: até 32 LEDs"));
        assert!(out.contains("fita 1: até 64 LEDs"));
        assert!(!out.contains("Bytes brutos"));
    }

    #[test]
    fn saida_bruta() {
        let out = format_report(Path::new("/dev/hidraw5"), &report(), true);
        assert!(out.contains("Bytes brutos:"));
        assert!(out.contains("  00: cc 00 00 00 01 02 03 04 10 00 00 00 49 54 35 37"));
        assert!(out.contains("  30: "));
    }

    #[test]
    fn telemetria_formatada() {
        let t = Telemetry {
            fan_rpm: 2204,
            pump_rpm: 3030,
            fan_duty: 224,
            pump_duty: 255,
            coolant_millicelsius: 29000,
        };
        let out = format_telemetry(&t);
        assert!(out.contains("Líquido:  29,0 °C"));
        assert!(out.contains("Fan:      2204 RPM, duty 224 (88%)"));
        assert!(out.contains("Bomba:    3030 RPM, duty 255 (100%)"));
    }

    fn telemetry_with_coolant(millicelsius: i32) -> Telemetry {
        Telemetry {
            fan_rpm: 2204,
            pump_rpm: 3030,
            fan_duty: 224,
            pump_duty: 255,
            coolant_millicelsius: millicelsius,
        }
    }

    #[test]
    fn telemetria_com_liquido_invalido() {
        let out = format_telemetry(&telemetry_with_coolant(240_000));
        assert!(out.contains("Líquido:  inválido (o aparelho informou 240 °C)"));
        assert!(out.contains("Fan:      2204 RPM, duty 224 (88%)"));
        assert!(out.contains("Bomba:    3030 RPM, duty 255 (100%)"));
        assert!(!out.contains("corte de energia"));
    }

    #[test]
    fn nota_do_liquido_sai_uma_vez() {
        let bad = telemetry_with_coolant(224_000);
        let mut shown = false;
        assert!(coolant_note(&telemetry_with_coolant(29_000), &mut shown).is_none());
        assert!(
            coolant_note(&bad, &mut shown)
                .unwrap()
                .contains("corte de energia")
        );
        assert!(coolant_note(&bad, &mut shown).is_none());
    }

    #[test]
    fn intervalo_minimo() {
        assert_eq!(parse_interval("2"), Ok(2));
        assert!(
            parse_interval("1")
                .unwrap_err()
                .contains("mínimo é 2 segundos")
        );
        assert!(parse_interval("x").is_err());
    }

    #[test]
    fn probe_do_waterforce_formatado() {
        use halo_core::waterforce::probe::QueryResult;
        let mut d9 = vec![0x99, 0xD9, 0x01, 0x00];
        d9.extend([
            0x00, 0x04, 0xB0, 0x1E, 0x04, 0xB0, 0x32, 0x05, 0x78, 0x41, 0x07, 0x08,
        ]);
        let responses: [Option<Vec<u8>>; 7] = [
            Some(vec![0x99, 0xD6, 0x01, 0x06]),
            Some(vec![0x99, 0xDE, 0x00]),
            Some(vec![0x99, 0xDD, 0x02, 0x03]),
            Some(d9),
            None,
            Some(vec![0x99, 0xC7, 0x02]),
            Some(vec![0x99, 0xE8, 0x08]),
        ];
        let report = ProbeReport {
            devnode: PathBuf::from("/dev/hidraw2"),
            hid_name: Some("ITE Tech. Castor3".into()),
            results: ReadQuery::ALL
                .into_iter()
                .zip(responses)
                .map(|(query, response)| QueryResult { query, response })
                .collect(),
        };
        let out = format_waterforce_probe(&report, true);
        assert!(out.contains("Nome HID:           ITE Tech. Castor3"));
        assert!(out.contains("Firmware (D6):       1.6\n"), "{out}");
        assert!(out.contains("Modelo (DE):         Waterforce X 240 [0]\n"));
        assert!(out.contains("Modos (DD):          fan Default [2], bomba Balanced [3]\n"));
        assert!(out.contains(
            "Curva da fan (D9):   0 °C 1200 RPM, 30 °C 1200 RPM, 50 °C 1400 RPM, 65 °C 1800 RPM\n"
        ));
        assert!(out.contains("Curva da bomba (D9): sem resposta em 2 s\n"));
        assert!(out.contains("Fans RGB (C7):       2\n"));
        assert!(out.contains("LCD (E8):            modo 7\n"));
        assert!(out.contains("Resposta D6:\n  00: 99 d6 01 06"));
        assert!(out.contains("Resposta D9 01:\n  00: 99 d9 01 00 00 04 b0"));
        assert!(!out.contains("Resposta D9 02"));
        assert_eq!(out.matches("Resposta ").count(), 6);
    }

    #[test]
    fn modelo_desconhecido() {
        assert_eq!(format_reading(Reading::Model(5)), "desconhecido [5]");
    }

    #[test]
    fn pacotes_em_hexadecimal() {
        let setting =
            LedSetting::new(Effect::Static, &[Rgb(0xFF, 0x66, 0x00)], None, None).unwrap();
        assert_eq!(
            format_packets(&setting.packets()),
            "99 C9 01 64 0A 02 01\n99 CD FF 66 00\n99 B6\n"
        );
    }

    #[test]
    fn codigos_de_saida_do_led() {
        assert_eq!(led_exit_code(&ApplyError::NotFound), EXIT_NOT_FOUND);
        let denied = ApplyError::Open(OpenError::PermissionDenied(PathBuf::from("/dev/hidraw2")));
        assert_eq!(led_exit_code(&denied), EXIT_PERMISSION);
        assert_eq!(led_exit_code(&ApplyError::UnknownModel(5)), EXIT_FAILURE);
        assert_eq!(led_exit_code(&ApplyError::NoModelResponse), EXIT_FAILURE);
    }

    fn speed_status(fan: u8, pump: u8) -> SpeedStatus {
        let points = |p: [(u8, u16); 4]| p.map(|(celsius, rpm)| CurvePoint { celsius, rpm });
        SpeedStatus {
            devnode: PathBuf::from("/dev/hidraw2"),
            state: speed::Snapshot {
                taken_unix: 0,
                model: 0,
                fan_mode: fan,
                pump_mode: pump,
                fan_curve: points([(0, 1000), (30, 1000), (50, 1500), (80, 2500)]),
                pump_curve: points([(0, 2800), (30, 2800), (50, 2800), (80, 2800)]),
            },
        }
    }

    #[test]
    fn status_com_presets() {
        let out = format_speed_status(&speed_status(5, 4));
        assert!(
            out.contains("Modelo:       Waterforce X 240 [0]\n"),
            "{out}"
        );
        assert!(out.contains("Fan:          Performance [5]\n"), "{out}");
        assert!(out.contains("Bomba:        Turbo [4]\n"), "{out}");
        assert!(out.contains(
            "Slot Customized da fan (D9 01), não ativo: a fan está em Performance:\n  0 °C 1000 RPM, 30 °C 1000 RPM, 50 °C 1500 RPM, 80 °C 2500 RPM\n"
        ), "{out}");
        assert!(out.contains(
            "Curva do preset Performance, referência da interface do GCC (não lida do aparelho):\n  0 °C 2000 RPM, 30 °C 2000 RPM, 50 °C 2200 RPM, 65 °C 2500 RPM\n"
        ), "{out}");
        assert!(
            out.contains("Slot Customized da bomba (D9 02), não ativo: a bomba está em Turbo:")
        );
        assert!(out.contains("  0 °C 3150 RPM, 30 °C 3150 RPM, 50 °C 3150 RPM, 65 °C 3150 RPM\n"));
        assert!(!out.contains(", ativo"));
    }

    #[test]
    fn status_com_a_fan_em_customized() {
        let out = format_speed_status(&speed_status(1, 4));
        assert!(out.contains("Fan:          Customized [1]\n"), "{out}");
        assert!(out.contains(
            "Slot Customized da fan (D9 01), ativo:\n  0 °C 1000 RPM, 30 °C 1000 RPM, 50 °C 1500 RPM, 80 °C 2500 RPM\n"
        ), "{out}");
        // Sem tabela do GCC para a fan; só a da bomba.
        assert_eq!(
            out.matches("referência da interface do GCC").count(),
            1,
            "{out}"
        );
    }

    #[test]
    fn codigos_de_saida_da_velocidade() {
        assert_eq!(speed_exit_code(&SpeedError::NotFound), EXIT_NOT_FOUND);
        let denied = SpeedError::Open(OpenError::PermissionDenied(PathBuf::from("/dev/hidraw2")));
        assert_eq!(speed_exit_code(&denied), EXIT_PERMISSION);
        assert_eq!(speed_exit_code(&SpeedError::NoSide), EXIT_USAGE);
        let unknown = SpeedError::CurrentModeUnknown {
            side: Side::Pump,
            raw: 3,
        };
        assert_eq!(speed_exit_code(&unknown), EXIT_USAGE);
        let other = SpeedError::OtherSideUnknown {
            side: Side::Pump,
            raw: 3,
        };
        assert_eq!(speed_exit_code(&other), EXIT_USAGE);
        assert_eq!(speed_exit_code(&SpeedError::UnknownModel(5)), EXIT_FAILURE);
        let none = SpeedError::NoSnapshot(PathBuf::from("/x"));
        assert_eq!(speed_exit_code(&none), EXIT_FAILURE);
    }

    #[test]
    fn simulacao_da_curva() {
        let fan = Curve::flat(Side::Fan, 1500).unwrap();
        assert_eq!(
            format_curve_simulation(&fan, true),
            "99 E5 01 01 00\n\
             99 E5 02 ?? 00   (?? = modo atual da bomba, lido no DD na gravação)\n\
             99 E6 00 01 00 05 DC 1E 05 DC 32 05 DC 50 05 DC\n\
             99 B6\n"
        );
        let pump = Curve::flat(Side::Pump, 2600).unwrap();
        let out = format_curve_simulation(&pump, false);
        assert!(
            out.starts_with(
                "99 E5 01 ?? 00   (?? = modo atual da fan, lido no DD na gravação)\n99 E5 02 01 00\n99 E6 00 02 "
            ),
            "{out}"
        );
        assert!(!out.contains("B6"), "{out}");
    }

    #[test]
    fn aparelho_ocupado_e_codigo_5_sem_regra_udev() {
        let busy = || OpenError::Busy(PathBuf::from("/dev/hidraw2"));
        let led = ApplyError::Open(busy());
        let speed = SpeedError::Open(busy());
        let probe = ProbeError::Open(busy());
        let wf = wf_probe::ProbeError::Open(busy());
        assert_eq!(led_exit_code(&led), EXIT_FAILURE);
        assert_eq!(speed_exit_code(&speed), EXIT_FAILURE);
        assert_eq!(exit_code(&probe), EXIT_FAILURE);
        assert_eq!(waterforce_probe_exit_code(&wf), EXIT_FAILURE);
        for msg in [
            led.to_string(),
            speed.to_string(),
            probe.to_string(),
            wf.to_string(),
        ] {
            assert!(
                msg.contains("/dev/hidraw2 ocupado por outro processo do halo"),
                "{msg}"
            );
            assert!(!msg.contains("udev"), "{msg}");
        }
    }

    #[test]
    fn codigos_de_saida_da_ram() {
        use RamOutcome::*;
        assert_eq!(ram_exit_code(&[Decoded, PermissionDenied]), 0);
        assert_eq!(ram_exit_code(&[NoResponse, Decoded]), 0);
        assert_eq!(
            ram_exit_code(&[PermissionDenied, NoResponse]),
            EXIT_PERMISSION
        );
        assert_eq!(ram_exit_code(&[NoResponse, Short]), EXIT_FAILURE);
        assert_eq!(ram_exit_code(&[Failed]), EXIT_FAILURE);
    }

    #[test]
    fn probe_do_controlador_termina_com_o_aviso() {
        let target = controller::Target {
            adapter: "SMBus PIIX4 adapter port 0 at 0b00".into(),
            bus: 0,
            node: PathBuf::from("/dev/i2c-0"),
            modules: vec![],
        };
        let out = format_controllers(&target, &[]);
        assert!(out.trim_end().ends_with(RAM_READ_WARNING), "{out}");
        assert!(RAM_READ_WARNING.contains("em sequência"));
    }

    #[test]
    fn codigos_e_mensagens_do_controlador() {
        use controller::{LocateError, OpenError};
        let node = || PathBuf::from("/dev/i2c-0");
        let unreadable = |permission_denied| {
            ControllerError::Locate(LocateError::SpdUnreadable {
                failures: vec![("0-0052".into(), "sem permissão (EACCES)".into())],
                permission_denied,
            })
        };
        let cases = [
            (
                ControllerError::Locate(LocateError::Find(ram::FindError::NoAdapter)),
                EXIT_NOT_FOUND,
            ),
            (
                ControllerError::Locate(LocateError::NoSupported),
                EXIT_NOT_FOUND,
            ),
            (
                ControllerError::Locate(LocateError::NotApiV2(vec![(
                    "0-0052".into(),
                    "Fury Beast, API v1 do FURY CTRL (0x27)".into(),
                )])),
                EXIT_NOT_FOUND,
            ),
            (
                ControllerError::Locate(LocateError::NoNode {
                    adapter: "SMBus PIIX4 adapter port 0 at 0b00".into(),
                    node: node(),
                }),
                EXIT_NOT_FOUND,
            ),
            (unreadable(true), EXIT_PERMISSION),
            (unreadable(false), EXIT_FAILURE),
            (
                ControllerError::Open(OpenError::PermissionDenied(node())),
                EXIT_PERMISSION,
            ),
            (ControllerError::Open(OpenError::Busy(node())), EXIT_FAILURE),
            (
                ControllerError::Open(OpenError::AddressBusy(node(), 0x5A)),
                EXIT_FAILURE,
            ),
        ];
        for (err, code) in &cases {
            assert_eq!(controller_exit_code(err), *code, "{err:?}");
            let msg = controller_message(err);
            assert!(!msg.contains("usermod") && !msg.contains("grupo"), "{msg}");
            assert!(!msg.contains("i2cdetect"), "{msg}");
        }
        assert!(controller_message(&cases[6].0).contains("sudo"));
        assert!(!controller_message(&cases[4].0).contains("nenhum pente Kingston"));
    }

    #[test]
    fn mensagens_da_ram_sem_barramento() {
        let none = ram_find_message(&ram::FindError::NoAdapter);
        assert!(none.contains("acpi_enforce_resources=lax"), "{none}");
        assert!(none.contains("docs/hardware.md"), "{none}");
        let no_ee = ram_find_message(&ram::FindError::NoEe1004 {
            adapters: vec!["SMBus PIIX4 adapter port 0 at 0b00".into()],
        });
        assert!(no_ee.contains("ee1004"), "{no_ee}");
        assert!(no_ee.contains("acpi_enforce_resources=lax"), "{no_ee}");
        assert!(no_ee.contains("docs/hardware.md"), "{no_ee}");
        for msg in [none, no_ee] {
            assert!(
                !msg.contains("i2cset") && !msg.contains("modprobe"),
                "{msg}"
            );
        }
    }

    #[test]
    fn codigos_de_saida() {
        assert_eq!(exit_code(&ProbeError::NotFound), EXIT_NOT_FOUND);
        let denied = ProbeError::Open(OpenError::PermissionDenied(PathBuf::from("/dev/hidraw5")));
        assert_eq!(exit_code(&denied), EXIT_PERMISSION);
        let short = ProbeError::Decode(it5702::DecodeError::ShortResponse(10));
        assert_eq!(exit_code(&short), EXIT_FAILURE);
    }

    #[test]
    fn saida_da_troca_do_lcd() {
        let store = LcdSnapshotStore::new("/estado/halo");
        let mut applied = lcd_mode::Applied {
            devnode: "/dev/hidraw99".into(),
            switched: lcd_mode::Switched {
                before: lcd_mode::LcdSnapshot {
                    taken_unix: 1,
                    model: 0,
                    mode: 3,
                    logo: None,
                },
                payload: LcdMode::Faith5.payload(),
                original_created: true,
                after: Some(4),
            },
        };
        let out = format_lcd_applied(&store, &applied);
        for part in [
            "Antes:  modo 3 (Faith4)\nAgora:  modo 4 (Faith5)\n",
            "/estado/halo/waterforce-lcd.previous\n",
            "/estado/halo/waterforce-lcd.original (criado agora)\n",
            "\n99 E7 05 00\n",
            "O halo não salvou o modo",
            "termina com B6 e pode salvá-lo",
            "halo lcd waterforce restore",
        ] {
            assert!(out.contains(part), "{part}: {out}");
        }
        assert!(!out.contains("Aviso"), "{out}");
        applied.switched.before.mode = 4;
        let out = format_lcd_applied(&store, &applied);
        assert!(
            out.contains("não respondeu à leitura do logo (E9)"),
            "{out}"
        );
        applied.switched.after = None;
        let out = format_lcd_applied(&store, &applied);
        assert!(out.contains("Agora:  sem resposta\n"), "{out}");
        assert!(out.contains("O halo não salvou o modo"), "{out}");
    }

    #[test]
    fn codigos_de_saida_do_lcd() {
        assert_eq!(lcd_exit_code(&LcdModeError::NotFound), EXIT_NOT_FOUND);
        let denied = LcdModeError::Open(OpenError::PermissionDenied("/dev/hidraw99".into()));
        assert_eq!(lcd_exit_code(&denied), EXIT_PERMISSION);
        assert!(denied.to_string().contains("packaging/udev/70-halo.rules"));
        assert_eq!(lcd_exit_code(&LcdModeError::UnknownModel(5)), EXIT_FAILURE);
        assert_eq!(lcd_exit_code(&LcdModeError::NoTime), EXIT_FAILURE);
    }
}
