# Tasks

## 1. Escrita do modo no core

- [x] 1.1 Criar `crates/halo-core/src/waterforce/lcd_mode.rs` com os modos aceitos no `set` (`faith1` a `faith5`, `function`) e o pacote `99 E7 <modo+1> <param>` (`LcdApi.SetMode`). Verificar com testes dos bytes dos seis modos, do `param` do logo e do preenchimento até 6144
- [x] 1.2 Criar o snapshot do LCD (`waterforce-lcd.previous` e `.original`), reusando `state_dir`, `Which` e `write_atomic` do `speed.rs`. Verificar com testes de ida e volta, arquivo ausente, truncado, com modo 12 e com o original preservado na segunda gravação
- [x] 1.3 Implementar a troca e a restauração contra os traits `OutputReports` e `InputReports`: `DE 00`, `E8`, `E9` no modo 4, snapshot, `E7`, 200 ms e `E8`, com prazo de 10 s. Verificar com um aparelho falso que registra os pacotes: um teste para cada cenário da spec, incluindo modelo desconhecido, modo fora da tabela, falha no snapshot, troca não confirmada, prazo insuficiente para o `E7` e nenhum `B6`, `E2`, `E4` ou `FB` em qualquer caminho
- [x] 1.4 Tolerar a falta de resposta do `E9` (`LcdApi.GetGBTLogo`) no modo 4: snapshot com `logo=none`, aviso na saída e volta com `param` 0. Verificar com testes dos cenários "Logo sem resposta", "Volta ao Faith5 sem logo" e "Logo que o GCC não envia"

## 2. Comando na CLI

- [x] 2.1 Adicionar `halo lcd waterforce set <modo> [--dry-run]` e `restore [--original]`, com o aviso de modo não salvo e os códigos 0, 2, 3, 4 e 5. Verificar com testes em `crates/halo-cli/tests/lcd.rs`: simulação sem aparelho e sem snapshot, modo recusado com código 2, sysfs vazio com código 3 e `restore` sem snapshot com código 5
- [x] 2.2 Documentar o comando, os snapshots e o aviso sobre o `B6` no `README.md`. Verificar rodando o `--dry-run` como está escrito lá
- [x] 2.3 Rodar `cargo fmt --check`, `cargo clippy --workspace --all-targets` e `cargo test --workspace` e verificar que terminam sem erro nem aviso, com o `lcd_nenhum_comando_de_escrita` inalterado

## 3. Ensaio no aparelho (aval do usuário antes de cada escrita)

- [x] 3.1 Ler o estado de partida com `halo probe waterforce-lcd --raw` (só `E8` e as leituras do modo, `LcdControl.cs`) e perguntar ao usuário o que a tela mostra. Verificar que a saída e a observação foram anotadas; se a tela já desenha, parar e rever o ensaio com o usuário
- [x] 3.2 Com o aval, enviar `99 E7 05 00` (`LcdApi.SetMode`) por `halo lcd waterforce set faith5`, sem usar o painel nem perfis durante o ensaio. Verificar o código 0, o modo 4 no `E8`, o que a tela mostra e o `halod` ativo sem erro no journal
- [x] 3.3 Se o `faith5` não desenhar, com um aval para cada, enviar `99 E7 04 00`, `99 E7 06 00` e `99 E7 01 00` (`LcdApi.SetMode`; `faith4`, `function` e `faith1`), parando no primeiro que desenhar. Verificar o `E8` e a observação de cada um; se o `faith5` desenhar, registrar esta task como dispensada. **Dispensada em 2026-12-24:** a tela já desenhava, e o usuário aprovou só a ida ao `faith5` e a volta
- [x] 3.4 Com o aval, enviar `99 E7 <modo+1> <param>` do snapshot (`LcdApi.SetMode`) por `restore --original`. Verificar que o `E8` e o `probe waterforce-lcd` voltam ao estado da 3.1, e perguntar ao usuário em que modo ele quer deixar a tela

## 4. Registro do resultado

- [x] 4.1 Atualizar `docs/hardware.md` (seção "LCD aceso e todo preto") com os pacotes, as respostas, as observações e a conclusão, e o `docs/protocols/castor3.md` com a sequência do `OnSelectIndexChange_DisplayMode` e a confiança do `E7`. Verificar que cada afirmação separa o que foi visto do que é inferido
- [x] 4.2 Atualizar `docs/roadmap.md`: a troca de modo feita e os itens, cores, carrossel e `B6` como a próxima change do LCD. Verificar com `openspec validate waterforce-lcd-config --strict`
