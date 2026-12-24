# Design

## Context

Motivação em `proposal.md`. O que condiciona o desenho:

- O `lcd.rs` lê o LCD e não tem nenhum comando de escrita. O `speed.rs` já resolve o mesmo problema para a velocidade: `DE 00`, leitura do estado, snapshot anterior/original com gravação atômica e só então a escrita.
- O `halod` envia `E0` a cada 2 s. O `flock` do `Hidraw::open` serializa os dois, e quem segura o aparelho precisa soltá-lo em até 10 s (`PROBE_BUDGET`).

O que o GCC 26.09.10.01 faz ao selecionar um modo (`ucCooler.Views/LcdControl.cs`, `OnSelectIndexChange_DisplayMode`):

1. `LcdApi.SetMode(modo)`, com o `nParam` padrão, 0;
2. espera de 200 ms;
3. nos modos 0 a 3 e 5, `LcdApi.SetDisplay` (`E2`) com os itens guardados para aquele modo;
4. espera de 200 ms e leitura da configuração.

O `B6` (`LcdApi.Save`) não está nesse fluxo: fica no `OnClickApply`. Então **trocar sem salvar é uma sequência que o GCC já produz**, e **o `Faith5` (modo 4) é o único tema em que o `E7` sozinho é a sequência completa**.

| Pacote | Bytes | Fonte |
|---|---|---|
| Modelo | `99 DE 00` → `r[2]` | `DeviceApi` do `ucCooler.dll`; já usado por `led` e `speed` |
| Ler modo | `99 E8` → `r[2] - 1` | `LcdApi.GetMode` (L44) |
| Ler logo | `99 E9` → `r[2]` | `LcdApi.GetGBTLogo` (L211) |
| Definir modo | `99 E7 <modo+1> <param> 00…` | `LcdApi.SetMode` (L66) |
| `param` no modo 4 | logo, 1 ou 2 | `LcdControl.OnChange_GBTLogo` |

Os arquivos são do `ucCooler.dll` decompilado com o `ilspycmd` (`extracted/ilspy-uccooler/`). O preenchimento com zeros até o tamanho do report é o do `CoolerApi.Send`. O `E7` nunca foi enviado a este aparelho pelo halo.

## Goals / Non-Goals

**Goals:**
- Responder no aparelho se outro modo desenha, com o menor número de escritas possível.
- Um caminho de volta testado antes da primeira escrita.

**Non-Goals:**
- Garantir que cada tema apareça completo: sem o `E2`, os itens continuam os que já estão no aparelho.
- Corrigir a tela preta de forma permanente. Isso depende do resultado e do `B6`, que ficam para a change seguinte.

## Decisions

- **Só o `E7`, sem o `E2` que o GCC manda em seguida.** Uma escrita por vez deixa claro o que causou o efeito, e o `DF` de 2026-11-01 já tinha itens ligados (CPU e líquido). O custo é que um tema de 0 a 3 ou 5 que continue preto **não** prova defeito.
  - *Alternativa:* `E7` + `E2` com os itens lidos no `DF`. Mais fiel ao GCC, mas são duas escritas novas de uma vez. Fica para a próxima change se o ensaio pedir.
- **`set` limitado aos modos 0 a 5.** Os modos 6 a 9 mostram arquivos que o halo não envia, o 11 depende do `FB`, e nada no fluxo do 7A4D esclarece o 10. O `restore` aceita de 0 a 11, porque devolve ao aparelho um modo em que ele já estava.
- **O modo atual fora de 0 a 11 bloqueia a troca**, porque o halo não teria um snapshot que soubesse restaurar.
- **`set faith5` usa `param` 0**, como o GCC na seleção. O `restore` do modo 4 usa o logo lido no `E9`, como o `OnChange_GBTLogo`.
- **A falta do `E9` não bloqueia a troca.** O `E9` nunca foi pedido a este aparelho; exigi-lo deixaria a tela presa no `Faith5` se ele não respondesse. Nesse caso, o snapshot leva `logo=none`, a saída avisa e a volta ao modo 4 usa `param` 0. Um erro de comunicação continua bloqueando.
- **Um logo lido fora de 0 a 2 não impede sair do modo 4, só o `restore` dele**, porque o halo não envia um byte que o GCC não envia.
- **Módulo novo `waterforce/lcd_mode.rs`.** O `lcd.rs` continua sem nenhum comando de escrita, e o teste `lcd_nenhum_comando_de_escrita` continua valendo sem exceções. Do `lcd.rs` vêm os nomes e a decodificação; do `speed.rs`, `state_dir`, `Which` e o `write_atomic`, que passa a ser visível dentro de `waterforce`.
- **Snapshot próprio, `waterforce-lcd.previous` e `.original`**, em texto `chave=valor` com versão, como o da velocidade, com data, modelo, modo e logo (só no modo 4). Juntar os dois faria um `restore` do LCD mexer na fan.
- **`halo lcd waterforce set|restore`**, no mesmo formato de `halo speed waterforce`. A leitura continua no `halo probe waterforce-lcd`, sem um `status` duplicado.
- **Conferência com `E8` depois de 200 ms**, a espera do GCC. Ela prova que o firmware aceitou o modo, não que a tela desenha; isso só o usuário vê.
- **Prazo de 10 s com o aparelho aberto.** No pior caso são quatro leituras de 2 s e 200 ms, ou 8,2 s. O `E7` só sai se couberem no prazo a espera e a conferência; sem isso, nada é enviado.
- **Mesmo modo também é enviado.** Reenviar o `Faith4` pode fazer a tela redesenhar, e é um teste barato.

### Ordem do ensaio

1. `probe` e olhar a tela: a última observação é de 2026-11-01. Se ela já desenha, parar e registrar, porque a hipótese muda.
2. `set faith5`: a única sequência completa do GCC. É o teste que decide.
3. Só se o 2 não desenhar: `set faith4` (reenvio), `set function` e `set faith1`, um de cada vez.
4. `restore --original`, para provar a volta.

**Resultado do passo 1, em 2026-12-24:** a tela desenha os indicadores no modo 3, com a mesma configuração lida em 2026-11-01. A hipótese de que o `Faith4` não desenha caiu. Com o aval do usuário, o ensaio foi reduzido ao `set faith5` e ao `restore --original`, os dois confirmados no `E8`, e o passo 3 foi dispensado. A tabela abaixo valia para a tela preta.

| Resultado | Conclusão |
|---|---|
| `faith5` desenha | a hipótese do tema se confirma; a próxima change salva o modo e trata itens e cores |
| só outro modo desenha | o problema depende do modo; registrar quais |
| nenhum desenha | `Faith5` descartaria a hipótese do tema; os outros ficam inconclusivos sem o `E2` |

## Risks / Trade-offs

- [Primeira escrita no LCD deste aparelho] → O pacote vem do caminho do GCC para este modelo, o `DE 00` é conferido antes, vai um único `E7` por execução e cada um pede o aval do usuário.
- [O `B6` é o mesmo comando para LED, velocidade e LCD: uma cor aplicada no painel durante o ensaio pode salvar o modo novo] → Aviso na saída do comando; no ensaio, não usar o painel, perfis nem `led`/`speed`. O `restore --original` seguido de um `B6` de qualquer aplicação desfaria isso.
- [O firmware pode salvar o modo sozinho, sem o `B6`] → Não dá para excluir. O original guarda o modo de partida.
- [A tela pode ficar pior do que preta] → `restore --original`; o corte de energia é a segunda saída, já que o modo não foi salvo.
- [O `halod` perde ticks enquanto o comando roda] → No máximo 8,2 s, dentro do watchdog de 20 s, como no probe.

## Open Questions

- O modo trocado sem `B6` sobrevive a um corte de energia? Pode ser respondido no ensaio, se o usuário quiser, e não muda o que será construído aqui.
