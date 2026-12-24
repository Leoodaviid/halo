# Proposal

## Why

Em 2026-11-01, o LCD do Waterforce estava aceso e sem desenhar nada, com a configuração lida normal (modo 3, `Faith4`), e nem o corte de energia nem parar o `halod` resolveu (`docs/hardware.md`, "LCD aceso e todo preto"). A hipótese mais forte é que esse tema não desenha, e o único jeito de testá-la é trocar o modo, o que o halo ainda não faz.

## What Changes

- Comando novo `halo lcd waterforce set <modo>`, com os modos `faith1` a `faith5` e `function`. Ele confere o modelo, grava um snapshot, envia um único `E7` e lê o modo de volta.
- Comando novo `halo lcd waterforce restore [--original]`, que volta ao modo de antes da última troca, ou de antes da primeira.
- `--dry-run` no `set`, que só mostra o pacote.
- Nenhum `B6`: o halo não salva o modo nesta change. É o que o GCC faz ao selecionar um modo, antes do Aplicar.
- Ensaio no aparelho, com aval do usuário antes de cada escrita, para dizer se a tela volta a desenhar em outro modo.

Fora do escopo: itens (`E2`), cores (`E4`), carrossel (`FB`), salvar (`B6`), escolha do logo do `Faith5`, modos de texto, mídia, mascote e carrossel como alvo do `set`, `halod`, D-Bus e painel.

## Capabilities

### New Capabilities

Nenhuma.

### Modified Capabilities

- `waterforce-lcd`: ganha a troca de modo com snapshot e restauração, e a proibição de escritas do requisito "Pedidos permitidos" passa a valer só para o probe.

## Impact

- `crates/halo-core/src/waterforce/`: módulo novo para a escrita do modo; o `lcd.rs` continua só de leitura. O `speed.rs` compartilha a gravação atômica e o diretório de estado.
- `crates/halo-cli/src/main.rs` e `crates/halo-cli/tests/`: subcomando `lcd`.
- Arquivos novos em `$XDG_STATE_HOME/halo/`: `waterforce-lcd.previous` e `waterforce-lcd.original`.
- `README.md`, `docs/hardware.md`, `docs/protocols/castor3.md` e `docs/roadmap.md`.
- Sem dependência nova, sem mudança no `halod` nem na extensão.
