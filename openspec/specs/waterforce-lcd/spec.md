# waterforce-lcd Specification

## Purpose
Ler e, nas próximas changes, controlar o LCD 320×320 do AORUS Waterforce (Castor3, `1044:7a4d`) com os mesmos pedidos que o GIGABYTE Control Center envia, começando só pela leitura do estado da tela.

## Requirements

### Requirement: Leituras por modo
O `halo probe waterforce-lcd` SHALL enviar primeiro `99 E8` e, depois, só as leituras que o `LcdControl` do GCC 26.09.10.01 faz para o modo lido (`r[2] - 1`), nesta ordem: modos 0 a 3 e 5, `DF` e `EA <modo+1>`; modo 4, `E9` e `EA <modo+1>`; modo 6, `EA <modo+1>`; modos 7 a 9, a lista de mídia (`F3`, `F4`, `F5`), `FD <modo+1>` e `FA <disco>`; modo 11, `FC`. Em qualquer outro modo, SHALL enviar só o `E8`.

#### Scenario: Modo 3
- **WHEN** a resposta do `E8` é `99 e8 04`
- **THEN** o sistema envia exatamente `99 E8`, `99 DF` e `99 EA 04`, nesta ordem, e nada mais

#### Scenario: Modo 4
- **WHEN** a resposta do `E8` é `99 e8 05`
- **THEN** o sistema envia exatamente `99 E8`, `99 E9` e `99 EA 05`

#### Scenario: Modo de imagem
- **WHEN** a resposta do `E8` é `99 e8 08` (modo 7) e o `F4` informa 2 itens
- **THEN** o sistema envia `99 E8`, `99 F3 01`, `99 F4 01`, `99 F5 01 00`, `99 F5 01 01`, `99 FD 08` e `99 FA 42`, nesta ordem

#### Scenario: Modo sem leituras
- **WHEN** a resposta do `E8` é `99 e8 0b` (modo 10)
- **THEN** o sistema envia só o `99 E8`, diz que o GCC não lê mais nada nesse modo e termina com código 0

### Requirement: Pedidos permitidos
Os únicos pacotes do `halo probe waterforce-lcd` SHALL ser os do requisito "Leituras por modo", cada um como output report `0x99` completado com zeros até 6144 bytes. O probe MUST NOT enviar `E7`, `E2`, `E4`, `FB`, `F0`, `F1`, `F2`, `F6`, `FE`, `B6`, nem nenhum comando de LED, fan, bomba ou dados de CPU. O `F3` MUST ser enviado só nos modos 7 a 9.

#### Scenario: Nenhuma escrita
- **WHEN** o probe termina, em qualquer modo
- **THEN** nenhum pacote enviado tem como comando `E7`, `E2`, `E4`, `FB`, `F0`, `F1`, `F2`, `F6`, `FE` ou `B6`

### Requirement: Lista de mídia como no GCC
Nos modos 7 a 9, a lista SHALL ser lida como no `LcdApi.GetMediaList`: `99 F3 <modo-6>`, uma espera de 500 ms sem ler resposta, `99 F4 <modo-6>` com a quantidade em `r[3]`, e, para cada item `i`, `99 F5 <modo-6> <i>`, aceitando só a resposta que repete `99 F5 <modo-6> <i>`, com a marca de loop em `r[4]` e o nome UTF-8 a partir de `r[6]`, até o primeiro byte zero. O disco do `FA` SHALL ser `B` (`0x42`) nos modos 7 e 8 e `E` (`0x45`) no modo 9 (`LcdApi.GetDisk`).

#### Scenario: Resposta de outro item
- **WHEN** chega `99 f5 01 00 ...` enquanto o pedido é `99 F5 01 01`
- **THEN** o sistema descarta essa resposta e espera a do item 1

#### Scenario: Vídeo
- **WHEN** o modo lido é 9
- **THEN** o espaço livre é pedido com `99 FA 45`

### Requirement: Resposta filtrada pelo comando
Cada pedido SHALL aceitar só o input report cujo primeiro byte de dados é o comando enviado, descartando os outros (como os `DA` de status do kernel), por até 2 segundos. Se o `E8` não responder, o sistema MUST NOT enviar mais nada, SHALL dizer que o modo não respondeu e SHALL terminar com código 5. Se outra leitura não responder, o sistema SHALL mostrar as outras e terminar com código 5.

#### Scenario: E8 sem resposta
- **WHEN** nenhum `99 e8` chega em 2 segundos
- **THEN** só o `99 E8` foi enviado, a saída diz que o modo não respondeu e o código de saída é 5

#### Scenario: Status do kernel no meio
- **WHEN** chega `99 da ...` antes de `99 df ...`
- **THEN** o sistema descarta o `DA` e usa o `DF`

### Requirement: Nome do modo
O sistema SHALL mostrar o caminho do hidraw e o modo com o número e o nome do `DisplayMode` do GCC: 0 a 4, `Faith1` a `Faith5`; 5, `Function`; 6, `Text`; 7, `Image`; 8, `Gif`; 9, `Video`; 10, `Pet`; 11, `Carousel`; outro número, "desconhecido".

#### Scenario: Modo 3
- **WHEN** a resposta do `E8` é `99 e8 04`
- **THEN** a saída mostra o modo 3, `Faith4`

### Requirement: Itens exibidos
Para o `DF`, o sistema SHALL listar os itens ligados pelos bytes `r[2..10]` iguais a 1, com os nomes do `enum Display` do GCC na ordem dos bits (`FanRPM`, `CPUClock`, `PumpRPM`, `CPUName`, `CPUTemperature`, `CPUThread`, `LiquidTemperature`, `RAMTemperature`, `Fahrenheit`), dizer quando nenhum está ligado e mostrar o `r[11]` cru.

#### Scenario: Tela sem itens
- **WHEN** a resposta do `DF` tem `r[2..10]` todos em 0
- **THEN** a saída diz que nenhum item está ligado

#### Scenario: Itens ligados
- **WHEN** a resposta do `DF` tem 1 em `r[6]` e `r[8]`
- **THEN** a saída lista `CPUTemperature` e `LiquidTemperature`

### Requirement: Cores das zonas
Para o `EA`, o sistema SHALL mostrar as duas cores, `r[3..5]` e `r[6..8]`, em `RRGGBB` (`RGBUtil(r, g, b)` do `LcdApi.GetZoneColor`).

#### Scenario: Duas zonas
- **WHEN** a resposta do `EA` é `99 ea 04 ff 00 00 00 00 ff`
- **THEN** a saída mostra a zona 1 em `ff0000` e a zona 2 em `0000ff`

### Requirement: Saída bruta e permissão
Com `--raw`, o sistema SHALL mostrar também os primeiros 64 bytes de cada resposta recebida. Sem acesso ao hidraw, SHALL dizer que a regra udev do halo precisa ser instalada e terminar com código 4. Sem o aparelho, SHALL terminar com código 3 sem enviar nada.

#### Scenario: Sem o Waterforce
- **WHEN** não há hidraw do `1044:7a4d`
- **THEN** nada é enviado e o código de saída é 3

### Requirement: Tempo máximo com o aparelho
O probe SHALL manter o hidraw aberto, e com ele o lock exclusivo, por no máximo 10 segundos, para que o feed e a proteção do `halod` (lock de 5 s, watchdog de 20 s) consigam o aparelho a tempo. Depois do `E8`, cada pedido SHALL sair só se ainda houver prazo, com a espera limitada ao que sobrar. Esgotado o prazo, o sistema SHALL mostrar o que leu, dizer que o prazo acabou e terminar com código 5.

#### Scenario: Prazo esgotado
- **WHEN** o prazo acaba antes das leituras do modo
- **THEN** nenhum pedido seguinte é enviado, a saída diz que o prazo acabou e o código de saída é 5

### Requirement: Item de mídia sem resposta
Na lista de mídia, o primeiro `F5` sem resposta SHALL encerrar a lista; o sistema SHALL seguir com o `FD` e o `FA` e terminar com código 5.

#### Scenario: Lista muda
- **WHEN** o `F4` informa 30 arquivos e o primeiro `F5` não responde
- **THEN** só um `F5` é enviado, o `FD` e o `FA` seguem, e o código de saída é 5

### Requirement: Troca de modo do LCD
O `halo lcd waterforce set <modo>` SHALL trocar o modo da tela com um único `99 E7 <modo+1> 00`, o pacote do `LcdApi.SetMode` do GCC 26.09.10.01, completado com zeros até 6144 bytes. Cada execução SHALL enviar no máximo um `E7`, sem repetição nem reenvio.

#### Scenario: Do Faith4 para o Faith5
- **WHEN** o aparelho é um X 240 no modo 3 e o usuário pede `faith5`
- **THEN** o sistema envia, nesta ordem, `99 DE 00`, `99 E8`, `99 E7 05 00` e `99 E8`, e nada mais

#### Scenario: Mesmo modo
- **WHEN** o aparelho está no modo 3 e o usuário pede `faith4`
- **THEN** o sistema envia o `99 E7 04 00` do mesmo jeito

### Requirement: Modos aceitos na troca
O `set` SHALL aceitar só `faith1` a `faith5` (0 a 4) e `function` (5). Qualquer outro nome, entre eles os modos 6 a 11 do GCC, que dependem de arquivos ou de configuração que o halo não escreve, MUST ser recusado antes de abrir o aparelho, com a lista dos modos aceitos e código 2.

#### Scenario: Modo de vídeo recusado
- **WHEN** o usuário pede o modo `video`
- **THEN** o sistema mostra os modos aceitos, não abre o aparelho e termina com código 2

### Requirement: Comandos permitidos na troca
O `set` e o `restore` do LCD SHALL enviar apenas `DE 00`, `E8`, `E9` (só com a tela no modo 4) e um `E7`. Eles MUST NOT enviar `B6`, `E2`, `E4`, `FB`, comandos de mídia, de LED, de velocidade nem dados de CPU.

#### Scenario: Nada é salvo
- **WHEN** um `set` ou um `restore` do LCD termina, com ou sem erro
- **THEN** nenhum pacote enviado tem como comando `B6`

### Requirement: Estado conferido antes da troca
Antes do `E7`, o sistema SHALL exigir, cada uma em até 2 segundos, a resposta do `DE 00` com `r[2]` igual a 0, 1 ou 2 e a do `E8` com um modo de 0 a 11. Se faltar uma delas ou um valor estiver fora da faixa, MUST NOT enviar o `E7` nem gravar snapshot, e SHALL terminar com código 5. No modo 4, SHALL também pedir o `E9`, mas a falta de resposta em 2 segundos MUST NOT impedir a troca: o snapshot fica sem o logo, e a saída avisa.

#### Scenario: Modelo não reconhecido
- **WHEN** a resposta ao `DE 00` tem `r[2]` igual a 5
- **THEN** só o `99 DE 00` foi enviado, a saída mostra o valor lido e o código de saída é 5

#### Scenario: Modo atual fora da tabela
- **WHEN** a resposta do `E8` é `99 e8 0d` (modo 12)
- **THEN** o sistema não envia o `E7`, não grava snapshot e termina com código 5

#### Scenario: Logo sem resposta
- **WHEN** a tela está no modo 4, o `E9` não responde e o usuário pede `faith4`
- **THEN** o snapshot guarda o modo 4 sem logo, o sistema envia `99 E7 04 00` e a saída avisa que o logo não foi lido

### Requirement: Snapshot do modo antes da troca
Antes do `E7`, o sistema SHALL gravar o modo lido e, no modo 4, o logo ou a marca de que ele não foi lido, como snapshot anterior do LCD em `$XDG_STATE_HOME/halo/` (ou `~/.local/state/halo/`), e também como original se ainda não houver um. Os snapshots do LCD SHALL ser separados dos da velocidade. Se a gravação falhar, MUST NOT enviar o `E7`.

#### Scenario: Primeira troca
- **WHEN** não há snapshot do LCD e o usuário troca do modo 3 para outro
- **THEN** o anterior e o original guardam o modo 3 antes do envio do `E7`

#### Scenario: Trocas seguintes
- **WHEN** já há um original com o modo 3 e o usuário troca do modo 4 para o 5
- **THEN** o anterior passa a guardar o modo 4, e o original continua com o modo 3

#### Scenario: Diretório sem permissão de escrita
- **WHEN** o diretório de estado não pode ser gravado
- **THEN** o sistema informa o caminho, não envia o `E7` e termina com código 5

### Requirement: Restauração do modo
O `halo lcd waterforce restore` SHALL enviar `99 E7 <modo+1> <param>` com o modo do snapshot anterior ou, com `--original`, do original, com o logo salvo como `<param>` no modo 4, e `00` nos outros modos ou se o logo não foi lido. SHALL aceitar qualquer modo salvo de 0 a 11 e fazer as mesmas conferências e o mesmo snapshot do `set`. O original MUST NOT ser alterado.

#### Scenario: Volta ao Faith4
- **WHEN** o snapshot anterior guarda o modo 3 e a tela está no modo 5
- **THEN** o sistema envia `99 DE 00`, `99 E8`, `99 E7 04 00` e `99 E8`, e o anterior passa a guardar o modo 5

#### Scenario: Volta ao Faith5 com logo
- **WHEN** o snapshot guarda o modo 4 com o logo 2
- **THEN** o `E7` enviado é `99 E7 05 02`

#### Scenario: Volta ao Faith5 sem logo
- **WHEN** o snapshot guarda o modo 4 sem logo
- **THEN** o `E7` enviado é `99 E7 05 00`

### Requirement: Snapshot do LCD validado
Sem o snapshot pedido, ou com um arquivo ilegível, incompleto, com modo fora de 0 a 11 ou com logo fora de 0 a 2, os valores que o GCC envia, o `restore` SHALL informar o caminho do arquivo e terminar com código 5 sem abrir o aparelho.

#### Scenario: Sem snapshot
- **WHEN** o usuário pede o `restore` e nunca houve uma troca
- **THEN** o sistema diz que não há estado para restaurar, e nada é enviado

#### Scenario: Snapshot corrompido
- **WHEN** o arquivo do snapshot anterior está truncado
- **THEN** o sistema mostra o caminho do arquivo, e nada é enviado

#### Scenario: Logo que o GCC não envia
- **WHEN** o `E9` responde 3 no modo 4 e o usuário troca para `faith4`
- **THEN** a troca é feita, e um `restore` desse snapshot é recusado sem abrir o aparelho

### Requirement: Modo conferido depois da troca
Depois do `E7`, o sistema SHALL esperar 200 ms, ler o `E8` e mostrar o modo anterior e o atual. Se o modo lido for outro ou o `E8` não responder em 2 segundos, SHALL dizer que o `E7` foi enviado mas a troca não foi confirmada, indicar o `restore` e terminar com código 5.

#### Scenario: Troca confirmada
- **WHEN** o usuário pede `faith5` e o segundo `E8` responde `99 e8 05`
- **THEN** a saída mostra a troca do modo 3 (`Faith4`) para o 4 (`Faith5`), e o código de saída é 0

#### Scenario: Aparelho manteve o modo
- **WHEN** o usuário pede `faith5` e o segundo `E8` responde `99 e8 04`
- **THEN** a saída diz que a troca não foi confirmada, nenhum outro `E7` é enviado e o código de saída é 5

### Requirement: Aviso de que o modo não foi salvo
Depois de uma troca ou restauração enviada, a saída SHALL dizer que o halo não salvou o modo e que uma aplicação de LED ou de velocidade, que termina com `B6`, pode salvá-lo.

#### Scenario: Troca bem-sucedida
- **WHEN** o `set` termina com código 0
- **THEN** a saída traz o aviso e o comando para voltar ao modo anterior

### Requirement: Simulação da troca
O `set --dry-run` SHALL mostrar em hexadecimal o `E7` que seria enviado, sem procurar nem abrir o hidraw e sem gravar snapshot.

#### Scenario: Simulação
- **WHEN** o usuário simula a troca para `faith5`
- **THEN** a saída mostra `99 E7 05 00`, nenhum dispositivo é aberto e nenhum snapshot é gravado

### Requirement: Acesso ao aparelho na troca
O `set` e o `restore` SHALL manter o hidraw aberto, e com ele o lock exclusivo, por no máximo 10 segundos, como o probe. Sem o aparelho, SHALL terminar com código 3; sem permissão, com código 4 e a indicação da regra udev do halo; nos dois casos, sem enviar nada nem gravar snapshot.

#### Scenario: Sem o Waterforce
- **WHEN** não há hidraw do `1044:7a4d`
- **THEN** nada é enviado, nenhum snapshot é gravado e o código de saída é 3
