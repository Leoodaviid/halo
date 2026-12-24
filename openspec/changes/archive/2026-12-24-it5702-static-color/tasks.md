# Tasks

## 1. Escrita no core

- [x] 1.1 Criar `crates/halo-core/src/it5702/led.rs` com os pacotes `CC 32 00`, `CC 25` e `CC 28` do `D_LED1`, os 9 níveis de brilho e o desligar. Verificar com testes dos 64 bytes para `ff0000`, `112233`, brilho 1 e 9 e `off`, comparando o `ff0000` com o `--dry-run` do script provisório
- [x] 1.2 Implementar o envio contra um trait de feature reports: `CC 60`, conferência do nome, `CC 32`, 50 ms, `CC 25` e `CC 28`. Verificar com um aparelho falso que recusa qualquer outro comando: ordem dos pacotes, resposta curta, outro produto e falha ou envio curto em cada pacote, sem os seguintes
- [x] 1.3 Registrar em `docs/hardware.md` o que o GCC confirma (`MCU_8297`: pacotes, níveis de brilho, desligar, `CC 47` sem suporte neste firmware) e onde está a DLL no `CLAUDE.md`. Verificar que cada afirmação cita a função

## 2. Comando na CLI

- [x] 2.1 Adicionar `halo led it5702 static|off`, com `--color`, `--brightness` e `--dry-run`, e os códigos 0, 2, 3, 4 e 5. Verificar com testes de integração: simulação sem aparelho, `static` sem cor, `off` com cor, brilho 0 e 10, sysfs vazio
- [x] 2.2 Documentar o comando no `README.md`, com o que ele não faz (flash, outras zonas, uso junto com o OpenRGB), e corrigir em `docs/permissions.md` a frase de que o halo não escreve no IT5702. Verificar rodando os exemplos com `--dry-run`
- [x] 2.3 Remover `scripts/dev/it5702-dled1-color.py` e os links para ele em `docs/hardware.md` e `docs/roadmap.md`. Verificar com uma busca pelo nome do arquivo
- [x] 2.4 Rodar `cargo fmt --all --check`, `cargo clippy --workspace --all-targets` e `cargo test --workspace`. Verificar que terminam sem erro nem aviso

## 3. Ensaio no aparelho (aval do usuário antes de cada escrita)

- [x] 3.1 Rodar `halo probe it5702 --raw` (só `CC 60`, `RefreshHardwareInfo`) e perguntar o que a fita mostra. Verificar que a leitura é igual à de 2026-11-01 e anotar a observação. Feito em 2026-12-24: leitura igual; o usuário acha que a fita estava vermelha, como o cooler
- [x] 3.2 Com o aval, enviar `CC 32 00`, `CC 25` e `CC 28` (`MCU_8297.SetLedEffect` e `Apply`) com vermelho, verde e azul, um por vez. Verificar o código 0 e a cor vista em cada um. Feito em 2026-12-24 (14:00:25, 14:00:44 e 14:01:07): código 0 nos três, e o usuário viu vermelho, verde e azul
- [x] 3.3 Com o aval, enviar branco nos brilhos 1 e 9 (`LedBrightness`). Verificar que o usuário vê a diferença. Feito em 2026-12-24 (14:01:15 e 14:01:22): código 0 nos dois, e o usuário viu o branco fraco no 1 e mais forte no 9
- [x] 3.4 Com o aval, enviar o `off` (`TurnOffLed`), depois a cor que o usuário quiser deixar. Verificar que a fita apagou e reacendeu, e que o `halo probe it5702` continua respondendo igual. Feito em 2026-12-24 (14:01:31 e 14:01:45): código 0 nos dois, o usuário viu a fita apagar e voltar ao vermelho, e a leitura ficou igual

## 4. Registro do resultado

- [x] 4.1 Registrar o ensaio em `docs/hardware.md`, separando o que foi visto do que é inferido, e atualizar o item 3 da Fase 1 em `docs/roadmap.md` (`D_LED1` feito; `D_LED2`, 12 V e reaplicar no boot pendentes). Verificar com `openspec validate it5702-static-color --strict`
