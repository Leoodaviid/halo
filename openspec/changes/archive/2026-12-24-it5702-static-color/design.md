# Design

## Context

Motivação em `proposal.md`. O que condiciona o desenho:

- O `it5702.rs` já acha o controlador e lê o `CC 60`. O `Hidraw` já envia feature reports e toma o `flock`.
- O controlador **não devolve o efeito nem a cor atuais**: o `CC 60` traz só a configuração. Não dá para fazer snapshot nem `restore`.
- Em 2026-11-01, `CC 32 00`, `CC 25` e `CC 28` funcionaram nesta placa com vermelho e branco (`docs/hardware.md`).

Fontes de cada pacote. OpenRGB `72262b8`, `Controllers/GigabyteRGBFusion2USBController/`. GCC 26.09.10.01, `RgbMotherboard.dll` (sha256 `6e4d80a6…e22e`) de `GBT_rgbMotherboard_UC_26.08.27.01.exe`, decompilada com o `ilspycmd` em `extracted/ilspy-mb-RgbMotherboard/`, classe `MCU_8297`:

| Pacote | OpenRGB | GCC |
|---|---|---|
| `CC 60` + leitura | `RefreshHardwareInfo` | `GetMcuInfo` |
| `CC 32 <máscara>` | `SetStripBuiltinEffectState`; bit `0x01` = `D_LED1` | `Enable_DLedStripCtrl`; o mesmo bit |
| `CC 25`, zona `0x20` | `PktEffect::Init`, `HDR_D_LED1` = 5 | `write_to_mcu`, `32 + iDivis`; divisão 5 = `Strip_0`, zona `2^5` |
| tipo 1, `period0` = 0 | `EFFECT_STATIC` | `SetLedEffect`, `Mode_Sel` = 1, `wTime_base0` = 0 |
| cor em `B G R 00` | `RGBToBGRColor` | `dwColor0 = iColor & 0xFFFFFF`, little-endian |
| brilho | 0 a 255 | `LedBrightness`, índice de 0 a 8 no estático |
| `CC 28 20` | `ApplyEffect` | `Apply(2^5)` |
| desligar | sem equivalente | `TurnOffLed` e `TurnOff_DStrip`: estático, cor 0, brilho 255 |

As duas fontes montam os mesmos bytes.

## Goals / Non-Goals

**Goals:**
- Enviar só bytes que o software oficial também envia nesta situação.
- Deixar o módulo pronto para receber outras zonas e efeitos, sem criá-los agora.

**Non-Goals:**
- Voltar ao que a fita mostrava antes do halo.
- Fazer a cor sobreviver a um corte de energia.

## Decisions

- **`CC 32 00` fixo, sem guardar a máscara.** O roadmap sugeria guardar o valor anterior, mas ele não pode ser lido. O GCC parte de 0 na memória (`strip_ctrl_bit`), limpa o bit da fita e envia 0 na primeira vez. O efeito colateral é religar os efeitos internos do `D_LED2`, que está vazio.
  - *Alternativa:* gravar a máscara em disco. Ela ficaria errada depois de um boot ou do uso do OpenRGB.
- **Espera de 50 ms depois do `CC 32`**, a do `SetStripBuiltinEffectState`. O teste de 2026-11-01 funcionou sem ela, mas é barata.
- **Brilho em 9 níveis, os do GCC**, em vez de 0 a 255. O halo só envia valores que o software oficial envia. O décimo item da tabela repete 255, e o GCC limita o estático ao índice 8.
- **`off` com cor 0 e brilho 255, não brilho 0**, porque é assim que o GCC desliga.
- **Conferir o nome no `CC 60`, sem conferir a placa pelo DMI.** No GCC, a divisão 5 é a `Strip_0` em todo IT5702. O nome basta para não escrever num chip diferente com o mesmo VID:PID.
- **Sem o reset do OpenRGB nem do GCC** (`ResetController`, `ClearIT8297Parameter`), que apaga todas as zonas. O teste de 2026-11-01 mostrou que ele não é necessário.
- **Nada de flash.** O `CC 47` depende do bit `0x01` do `support_cmd_flag`, que nesta placa é 0: o GCC desiste do comando nesse caso (`SaveLedParameter`). O `CC 5E` (`SaveSetting`) grava na flash e fica para uma change própria. O caminho provável para a cor voltar no boot é reaplicá-la, como na RAM.
- **Módulo `it5702/led.rs`**, com um trait de feature reports para os testes usarem um aparelho falso. O probe não muda.
- **O script provisório é removido**, para não haver dois caminhos de escrita, um deles sem `flock`.

## Risks / Trade-offs

- [O estado anterior da fita não pode ser lido nem restaurado] → Avisar antes do ensaio e perguntar que cor deixar no fim.
- [O estado depois de um corte de energia não é conhecido] → O halo não promete nada; se for visto por acaso, anotar em `docs/hardware.md`.
- [Outro programa, como o OpenRGB, não respeita o `flock` do halo] → Não usar os dois ao mesmo tempo; dizer isso no `README.md`.
- [Verde e azul nunca foram testados isolados] → O ensaio testa os dois.
- [Só o `CC 32` pode chegar, se o seguinte falhar] → A mensagem diz que a fita pode ter mudado; repetir o comando é seguro.
