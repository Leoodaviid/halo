# Proposal

## Why

O halo controla o Waterforce e a RAM, mas da placa-mãe só lê. Faltava uma fita para conferir o resultado, e desde 2026-11-01 há uma no `D_LED1`: um script provisório já a deixou vermelha e branca. O driver oficial do GCC, decompilado agora, confirma os mesmos pacotes e mostra como desligar.

## What Changes

- Comando novo `halo led it5702 static --color RRGGBB [--brightness 1-9]`: cor fixa na fita do `D_LED1`.
- Comando novo `halo led it5702 off`: apaga a fita como o GCC, com o estático preto.
- `--dry-run` nos dois, que só mostra os pacotes.
- Antes de escrever, o halo confere o controlador com a leitura `CC 60`, que já existe no probe.
- Nada é gravado na flash.
- O script provisório `scripts/dev/it5702-dled1-color.py` sai, substituído pelo comando.

Fora do escopo: `D_LED2`, zonas de 12 V, efeitos (`it5702-effects`), cor por LED, contagem de LEDs, calibração, gravação na flash, reaplicar no boot, `halod`, D-Bus e painel.

## Capabilities

### New Capabilities

- `it5702-led`: controle da fita ARGB do `D_LED1` da placa-mãe, com cor estática e desligar.

### Modified Capabilities

Nenhuma. O `it5702-probe` continua enviando só o `CC 60`.

## Impact

- `crates/halo-core/src/it5702.rs` e um módulo novo `it5702/led.rs`.
- `crates/halo-cli/src/main.rs` e `crates/halo-cli/tests/`: subcomando `led it5702`.
- `README.md`, `docs/hardware.md`, `docs/permissions.md` (diz que o halo não escreve no IT5702) e `docs/roadmap.md`.
- Sem dependência nova e sem mudança na regra udev, no `halod` ou na extensão.
