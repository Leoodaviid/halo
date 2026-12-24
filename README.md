# halo

Controle de RGB nativo para Linux, feito para o hardware deste PC. A ideia é cobrir o que o RGB Fusion 2.0 e o GIGABYTE Control Center fazem no Windows, com uma interface própria e minimalista: um ícone na barra superior do GNOME que abre um painel com cores, zonas, efeitos e perfis.

Não é um clone da interface da Gigabyte nem uma camada sobre o OpenRGB. O halo fala direto com cada controlador. O código do OpenRGB serve só como referência de protocolo.

## Estado

Fase de análise concluída em 2026-10-20. Já existem ferramentas que só leem, sem alterar nada, e o controle de LED do Waterforce (ver abaixo):

```sh
cargo run -q -p halo-cli -- probe it5702 --raw          # placa-mãe
cargo run -q -p halo-cli -- telemetry waterforce         # fan, bomba e líquido
cargo run -q -p halo-cli -- probe waterforce --raw      # leituras do Waterforce
cargo run -q -p halo-cli -- probe waterforce-lcd --raw  # estado do LCD do Waterforce (só lê)
cargo run -q -p halo-cli -- probe ram --raw             # SPD dos pentes (exige o lax)
sudo target/debug/halo probe ram-controller            # controladores RGB da RAM (root)
sudo target/debug/halo led ram off                     # apaga a RAM; on reacende, default volta ao padrão
sudo target/debug/halo led ram static --color 0000ff   # cor fixa na RAM; --brightness de 0 a 100
sudo target/debug/halo led ram restore --dry-run       # o que o boot e o acordar reaplicariam
```

O `halo probe ram` só lê o arquivo `eeprom` que o driver `ee1004` do kernel publica no sysfs: não abre `/dev/i2c-*` e não precisa de root nem do grupo `i2c`. O barramento só existe com o parâmetro de boot `acpi_enforce_resources=lax` (ver "RAM Kingston DDR4" em [docs/hardware.md](docs/hardware.md)). Para cada pente, mostra o tipo, o fabricante, o part number e se o RGB é do tipo que o FURY CTRL controla (bytes 330, 359 e 360 do SPD). Sem o adaptador ou sem o `ee1004`, sai com código 3.

O `halo probe ram-controller` lê o controlador RGB de cada pente Fury DDR4 da API v2 do FURY CTRL (Beast SE, Beast Refresh, Renegade Refresh), em `0x58` + slot do SPD: o índice de posição (`0x0B`), o estilo (`0x09`) e a velocidade (`0x0E`). Não escreve nada. Ele abre o `/dev/i2c-N` e por isso roda com `sudo`; o halo não pede o grupo `i2c` (ver "SMBus da RAM" em [docs/permissions.md](docs/permissions.md)). Sem pente da API v2, não abre o nó e sai com código 3. Se nada responder, também sai com 3; outra falha da transação sai com 5.

O `halo led ram off` apaga os pentes (brilho `0x20` = 0, como o `setDRAMDDR5_AllOff` do FURY CTRL), o `on` reacende com o brilho padrão do FURY CTRL (80) sem mudar o efeito, e o `default` volta ao efeito padrão (rainbow com velocidade 25, o `setDRAMDDR5_DefaultRainbow`), que é o de fábrica destes pentes. Os três não leem os pentes: só escrevem, dentro da moldura do FURY CTRL (`0x08` = `0x53` … `0x44`), com o índice de posição de cada pente (`0x0B`) calculado pelos slots. Séries de leituras com o efeito animando já travaram o rainbow, por isso o `probe ram-controller` também não deve ser rodado em sequência (ver "Teste de controle" em [docs/hardware.md](docs/hardware.md)). O `--dry-run` mostra as transações sem abrir nada. Se uma escrita falhar nas 30 tentativas, as seguintes não saem e a mensagem manda repetir o comando, que refaz a moldura inteira.

O `halo led ram static --color RRGGBB [--brightness N]` põe uma cor fixa nos pentes, com o brilho de 0 a 100 (padrão 80). Ele envia a sequência do modo estático do FURY CTRL (`applyDRAMLEDmode`) em duas molduras: a primeira só com o índice de cada pente e a segunda com o estilo 0, a direção, o atraso, a velocidade, o número de cores (`0x30`), o número de pentes (`0x27`), o brilho e a cor (`0x31`–`0x33`). Com dois pentes, são 30 escritas e nenhuma leitura; a fonte de cada byte está em "Modo estático: sequência e proveniência" em [docs/hardware.md](docs/hardware.md). Uma cor fora de `RRGGBB` ou um brilho acima de 100 saem com código 2 antes de qualquer acesso, e o mesmo vale para `--color` ou `--brightness` com `off`, `on` ou `default`. O pente não guarda a cor depois de um corte de energia, por isso cada `off`, `on`, `default` ou `static` que dá certo grava o estado em `/var/lib/halo/ram-led`, como o FURY CTRL grava o perfil. O estado guarda o efeito separado de ligado/desligado: `static` → `off` → `on` continua sabendo a cor. O `halo led ram restore` reaplica esse estado, esperando até 30 s pelos pentes salvos, e o `halo led ram suspend` apaga os pentes sem gravar nada. Duas unidades de sistema chamam os dois no boot, ao suspender e ao acordar, como o FURY CTRL faz no Windows. O `packaging/install.sh` mostra os comandos com `sudo` para instalá-las (ver "Reaplicar a RAM no boot e ao acordar" em [docs/permissions.md](docs/permissions.md)).

A telemetria lê o hwmon do driver `gigabyte_waterforce`, sem abrir o aparelho. Uma temperatura do líquido acima de 100 °C aparece como `Líquido:  inválido (o aparelho informou 224 °C)`, e uma nota no stderr explica o caso. O Castor3 já informou valores assim, e eles só voltaram ao normal depois de desligar o PC com corte de energia (ver "Bomba plana e temperatura errada no `DA`" em [docs/hardware.md](docs/hardware.md)). Fan e bomba continuam sendo mostradas, e o código de saída continua 0.

O probe do Waterforce precisa da regra udev do halo (ver [docs/permissions.md](docs/permissions.md)). Ele envia só os pedidos de leitura `D6`, `DE 00`, `DD`, `D9 01`, `D9 02`, `C7` e `E8` (ver [docs/protocols/castor3.md](docs/protocols/castor3.md)). Exemplo de saída, com valores ilustrativos:

```text
Dispositivo:        /dev/hidraw2
Nome HID:           ITE Tech. Castor3
Firmware (D6):       1.6
Modelo (DE):         Waterforce X 240 [0]
Modos (DD):          fan Default [2], bomba Balanced [3]
Curva da fan (D9):   0 °C 1200 RPM, 30 °C 1200 RPM, 50 °C 1400 RPM, 65 °C 1800 RPM
Curva da bomba (D9): sem resposta em 2 s
Fans RGB (C7):       2
LCD (E8):            modo 7
```

O número entre colchetes é o byte bruto. O modo 3 (FixedRPM) aparece como Balanced, como no GCC. Com `--raw`, a saída mostra também os primeiros 64 bytes de cada resposta, com o pedido no título (`Resposta D9 01:`). Se algum pedido ficar sem resposta, o comando termina com código 5.

### LED do Waterforce

`halo led waterforce <efeito>` aplica cor e efeito ao anel e às fans RGB do Waterforce, com os comandos da `GcLedLib.dll` do GIGABYTE Control Center (ver [docs/protocols/castor3.md](docs/protocols/castor3.md#anel-e-rgb-das-fans)). Antes de escrever, ele confere o modelo com `DE 00`. Cada execução manda uma sequência só, terminada por um único `B6`.

```sh
halo led waterforce static --color ff6600                    # cor estática
halo led waterforce cycle                                     # ciclo de cores
halo led waterforce tri-color --color ff0000 --color 00ff00 --color 0000ff
halo led waterforce pulse --color 00ffff --brightness 5 --speed 2
halo led waterforce off                                       # desliga o anel e as fans
halo led waterforce static --color ff6600 --dry-run           # só mostra os pacotes
```

- Efeitos: `static`, `pulse`, `flash` e `double-flash` (uma cor, padrão `ff6600`), `gradient` (uma cor, padrão `ff0000`), `cycle`, `wave` e `rainbow` (sem cor), `color-shift`, `tri-color`, `spin`, `switch`, `lego` e `aurora` (paleta de até 8 cores, completada com a última), e `off`.
- Sem `--color`, valem as cores padrão do GCC para o efeito.
- `--brightness` vai de 1 a 10 e `--speed` de 1 a 5, com padrão 10 e 5.
- `--dry-run` mostra os pacotes em hexadecimal sem procurar nem abrir o aparelho:

```text
99 C9 01 64 0A 02 01
99 CD FF 66 00
99 B6
```

O protocolo não tem leitura do estado do LED, então o modo de fábrica não pode ser restaurado com exatidão. `cycle` e `rainbow` são os mais próximos. Códigos de saída: 2 para argumento inválido, 3 para aparelho não encontrado, 4 para falta de permissão (instale a regra udev) e 5 para falha de comunicação, modelo desconhecido ou aparelho ocupado.

### Fita ARGB da placa-mãe (`D_LED1`)

`halo led it5702` controla a fita ligada ao `D_LED1` da placa-mãe (ITE IT5702), com os pacotes que o OpenRGB e o GIGABYTE Control Center usam (ver [docs/hardware.md](docs/hardware.md#placa-mãe-ite-it5702)):

```sh
halo led it5702 static --color ff0000                   # cor fixa, brilho 9
halo led it5702 static --color ffffff --brightness 3
halo led it5702 off
halo led it5702 static --color ff0000 --dry-run         # só mostra os pacotes
```

- `--brightness` vai de 1 a 9, os níveis do GCC, com padrão 9. O `off` não aceita cor nem brilho.
- Só o `D_LED1`. O comando não escreve no `D_LED2` nem nas zonas de 12 V, mas o `CC 32` pode religar os efeitos internos do `D_LED2`.
- **O controlador não informa a cor atual**, então o halo não guarda nem restaura o que a fita mostrava antes.
- **Nada é gravado na flash**, e a cor pode se perder num corte de energia.
- Não use junto com o OpenRGB: ele não respeita o acesso exclusivo do halo.
- Os códigos de saída são os mesmos do LED do Waterforce.

### Velocidade do Waterforce

`halo speed waterforce` lê e escolhe o modo da fan e da bomba, com os presets do firmware ou uma curva Customized, só com os comandos do GIGABYTE Control Center (`E5`, `E6` e `B6`, ver [docs/protocols/castor3.md](docs/protocols/castor3.md)):

```sh
halo speed waterforce status                                  # só leitura: DE 00, DD, D9 01, D9 02
halo speed waterforce set --fan quiet                         # a bomba mantém o modo atual
halo speed waterforce set --fan performance --pump turbo
halo speed waterforce set --fan quiet --pump turbo --dry-run  # só mostra os pacotes
halo speed waterforce restore                                 # volta ao estado de antes da última escrita
halo speed waterforce restore --original                      # volta ao estado de antes da primeira escrita
```

A curva Customized é **plana**: o mesmo RPM em 0, 30, 50 e 80 °C. Ela vale para um lado por vez, e o outro lado mantém o modo atual:

```sh
halo speed waterforce curve fan 1500
halo speed waterforce curve pump 2600
halo speed waterforce curve fan 1500 --dry-run       # só mostra os pacotes
halo speed waterforce curve fan 1500 --no-save       # experimental, sem B6
halo speed waterforce restore                        # volta ao estado de antes da curva
```

- A curva é plana porque o firmware não segue a temperatura do líquido. Ele segue a temperatura da CPU, que no Windows o `AorusLcdService` envia ao aparelho e no Linux ninguém envia. Sem ela, uma curva com degraus ficaria presa num ponto que você não escolheu (no aparelho, a referência se comportou como se estivesse perto de 50 °C com o líquido a 26 °C; veja `docs/hardware.md`). Um RPM fixo não depende da referência.
- Fan de 900 a 2500 RPM, a faixa do GCC. Uma curva plana não sobe com a carga: um RPM baixo pode deixar a CPU mais quente em jogos ou compilações. Para uso geral, um preset (`set --fan balanced`) é mais seguro.
- Bomba de 2600 a 2800 RPM. Essa faixa é do halo: o GCC aplica à bomba a faixa da fan, o que a deixaria mais lenta do que qualquer preset. 2600 é o Balanced da bomba, e 2800 é o maior valor que o GCC grava na curva. Para a rotação máxima, use `set --pump turbo`.
- O RPM é validado antes de procurar o aparelho, também com `--dry-run`. Na simulação, o `E5` do outro lado aparece com `??`, porque o modo dele só é lido na gravação.
- Se o outro lado estiver num modo que o halo não repete (FixedRPM, por exemplo), nada é escrito: escolha antes um preset para ele com o `set`.
- `--no-save` (experimental) envia os `E5` e o `E6` sem o `B6`. A curva vale na hora, mas não se sabe se continua depois de desligar.
- O `restore` volta os modos e reenvia a curva só do lado que estava em Customized no snapshot. Se o lado estava num preset, o slot Customized dele fica com a curva gravada por último, sem estar ativo. Uma curva com degraus guardada num snapshot, como a de fábrica, também é restaurada.

- Fan: `default`, `quiet`, `balanced`, `performance` e `turbo`. Bomba: `balanced` e `turbo`. ZeroRPM, FixedRPM, Customized e Quiet na bomba são recusados.
- O `set` sempre envia os dois `E5`, fan e bomba, como o GCC. O lado não informado repete o modo lido no aparelho.
- O `status` mostra a curva do `D9` como o slot Customized guardado no aparelho. Ela só é a curva ativa quando o modo é Customized. Para os presets, ele mostra a tabela que a interface do GCC exibe, que não é lida do aparelho.
- `--no-save` (experimental) envia os `E5` sem o `B6`. Ainda não se sabe se o modo vale assim.
- `--dry-run` exige `--fan` e `--pump` e não procura o aparelho nem grava snapshot.

Antes de cada `set`, `curve` ou `restore`, o halo grava o estado atual em `$XDG_STATE_HOME/halo/` (sem a variável, `~/.local/state/halo/`): `waterforce-speed.previous` é substituído a cada escrita, e `waterforce-speed.original` é gravado só na primeira e nunca mais alterado. Para começar um original novo, apague esse arquivo. Se a gravação falhar, nada é enviado. Dois `restore` seguidos alternam entre os dois últimos estados. Os códigos de saída são os mesmos do LED. O 2 vale também para uma curva inválida e quando o modo atual do lado não informado é um que o halo não repete.

### Modo do LCD do Waterforce

`halo lcd waterforce` troca o tema que a tela mostra, com o mesmo comando que o GIGABYTE Control Center envia ao selecionar um modo (`E7`, ver [docs/protocols/castor3.md](docs/protocols/castor3.md#modo-e-configuração)). Para só ler o estado da tela, use `halo probe waterforce-lcd`.

```sh
halo lcd waterforce set faith5              # troca o modo, sem salvar
halo lcd waterforce set faith5 --dry-run    # só mostra o pacote
halo lcd waterforce restore                 # volta ao modo de antes da última troca
halo lcd waterforce restore --original      # volta ao modo de antes da primeira troca
```

- Modos: `faith1` a `faith5` e `function`, os nomes do GCC. Texto, imagem, GIF, vídeo, mascote e carrossel são recusados, porque dependem de arquivos ou de configuração que o halo ainda não escreve. O halo também não muda os itens nem as cores de cada tema.
- **O modo não é salvo**: o halo não envia o `B6` do LCD. Mas o `B6` é o mesmo comando para a tela, o LED e a velocidade, então aplicar uma cor ou um perfil depois da troca pode salvá-la.
- Depois do `E7`, o halo lê o modo de volta. Isso mostra que o aparelho aceitou a troca, não que a tela esteja desenhando. Se a leitura não confirmar, o comando termina com código 5 e não repete o envio.
- Antes de cada troca, o modo atual vai para `waterforce-lcd.previous` e, só na primeira, para `waterforce-lcd.original`, no mesmo diretório e com as mesmas regras dos snapshots da velocidade. Os códigos de saída são os mesmos do LED.

### Daemon (`halod`)

Os testes do daemon (`cargo test`) usam `dbus-daemon` privado e `strace` para conferir que o carregamento do LED não abre hidraw.

O `halod` é o daemon do usuário: ele publica no D-Bus da sessão o LED, a velocidade e a telemetria do Waterforce e os perfis salvos, para a extensão do GNOME (ver "Extensão do GNOME"). Ele envia comandos de LED e de velocidade só quando um cliente pede, e as sequências são as mesmas da CLI, com os mesmos snapshots. A cada 2 s ele lê o sysfs (presença dos aparelhos, telemetria do hwmon e o Tctl da CPU). Rodando pela unidade, com o watchdog do systemd, ele também alimenta o X 240 com a temperatura da CPU (`E1`/`E0`, como o `AorusLcdService` do Windows), para a curva Customized acompanhar a carga. Cada início e cada resume ficam 8 s em 80 °C antes do Tctl. Com o linger, o daemon sobe no boot e continua depois do logout, então a CPU chega ao X 240 também na tela de login. Toda parada termina com 80 °C, pelo próprio daemon e pelo `halod --waterforce-cpu-safe` no `ExecStopPost`. Esse envio não usa `B6` e não muda modos nem curvas. Rodando à mão, sem o watchdog, o daemon não alimenta a CPU (ver "Alimentação da CPU" em [docs/architecture.md](docs/architecture.md)). Ele não reaplica o perfil no login nem depois da suspensão: o Waterforce guarda a velocidade e o LED gravados com `B6` mesmo sem energia (ver [docs/hardware.md](docs/hardware.md)), e o GCC também não reenvia nada no boot. Reaplicar a cada login seria um `B6` a mais, sem ganho.

#### Instalação

```sh
packaging/install.sh                   # compila, instala e sobe o halod e a extensão; também atualiza
packaging/install.sh --uninstall       # remove; perfis e snapshots ficam
```

Tudo vai para o seu usuário, sem sudo:

| O quê | Onde |
|---|---|
| `halo` e `halod` | `~/.local/bin` (ou `$BINDIR`) |
| Unidades `halod.service` e `halod-session.service` (a guarda da sessão gráfica) do systemd do usuário | `~/.config/systemd/user/` |
| Ativação pelo D-Bus de `io.github.leoodaviid.Halo1` | `~/.local/share/dbus-1/services/` |
| Extensão do GNOME Shell (`halo@leoodaviid.github.io`) | `~/.local/share/gnome-shell/extensions/halo@leoodaviid.github.io/` |

O script compila com `cargo build --release --locked` antes de tocar no que já está instalado: se a compilação falhar, nada muda. Numa atualização, ele para a unidade antes de trocar qualquer arquivo, para o `ExecStopPost` do par antigo deixar o X 240 em 80 °C. Depois habilita o `halod.service`, que sobe com o gerenciador do usuário (`default.target`), e a `halod-session.service`, que segue a sessão gráfica, e inicia o daemon, para que a atualização passe a valer na hora. Numa sessão já aberta, inicia também a guarda. Uma habilitação antiga pelo `graphical-session.target` é trocada pela nova. Com a unidade parada ou desabilitada, qualquer chamada ao nome no D-Bus sobe o daemon de novo. A extensão é copiada sem a pasta `tests/`, com o schema das preferências compilado (`glib-compile-schemas`, do pacote `libglib2.0-bin`; sem ele, o script para antes de mexer em qualquer coisa), e habilitada pelo `gsettings` (`org.gnome.shell enabled-extensions`), e a pasta só é trocada quando o conteúdo mudou. Depois de instalar ou atualizar a extensão, **saia e entre na sessão**: no Wayland o Shell não recarrega o código de uma extensão. O script só pede isso quando a extensão mudou. A desinstalação desabilita e remove a extensão e mantém os perfis (`~/.config/halo`) e os snapshots de velocidade (`~/.local/state/halo`), inclusive o `waterforce-speed.original`.

A regra udev não é instalada pelo script, porque precisa de sudo: ele só confere se ela está em `/etc/udev/rules.d/` e igual à do repositório e, se não estiver, mostra os comandos (ver [docs/permissions.md](docs/permissions.md)). Do mesmo jeito, confere o linger e o grupo `plugdev` e, se faltarem, mostra `loginctl enable-linger <usuário>` e `sudo usermod -aG plugdev <usuário>`, sem executá-los.

O que acontece no logout:

| Linger | Regra udev e grupo `plugdev` | Na tela de login |
|---|---|---|
| ligado | regra atual e usuário no grupo | o `halod` continua e manda o Tctl a cada 2 s; quando o GNOME reinicia o D-Bus da sessão, ele reconecta no mesmo processo, sem `E0` de 80 °C |
| ligado | regra antiga (só `uaccess`) ou fora do grupo | a guarda segura o logout até o `E0` de 80 °C; o feed pausa e volta no login, com 8 s em 80 °C |
| desligado | qualquer | o `halod` para com o `E0` de 80 °C, como antes |

Se o `halod` não conseguir voltar ao D-Bus da sessão em 10 s, ele sai pela proteção e a unidade o reinicia: o LCD mostra 80 °C por ~10–12 s.

Para voltar a uma versão anterior, que segue a sessão gráfica, veja o roteiro em [docs/permissions.md](docs/permissions.md).

```sh
systemctl --user status halod.service halod-session.service  # estado do daemon e da guarda
journalctl --user -u halod.service     # registro
```

Para rodar o daemon à mão, a partir do código, pare a unidade antes: com o nome já tomado, um segundo `halod` recusa e sai. À mão, sem o watchdog da unidade, ele não alimenta a CPU nem aceita a curva com degraus.

```sh
systemctl --user stop halod.service
cargo run -q -p halo-daemon            # fica rodando; uma segunda instância recusa e sai
```

Exemplos com o `busctl` (o nome do bus é `io.github.leoodaviid.Halo1`):

```sh
N=io.github.leoodaviid.Halo1; R=/io/github/leoodaviid/Halo1; W=$R/waterforce

busctl --user call $N $R $N.Manager Devices                            # todos os aparelhos, presentes ou não
busctl --user call $N $W $N.Waterforce.Led Apply sasyy static 1 ff6600 10 0
busctl --user call $N $W $N.Waterforce.Led Apply sasyy cycle 0 0 0     # 0 = padrão do efeito
busctl --user call $N $W $N.Waterforce.Speed Status                    # só leitura
busctl --user call $N $W $N.Waterforce.Speed SetPresets ss quiet ""    # "" mantém a bomba
busctl --user call $N $W $N.Waterforce.Speed SetFlatCurve sq fan 1500
busctl --user call $N $W $N.Waterforce.Speed Restore s previous
busctl --user get-property $N $W $N.Waterforce.Telemetry FanRpm CoolantMilliCelsius Available
```

- O `Devices` devolve um dicionário por aparelho (`aa{sv}`), sempre na ordem `waterforce`, `it5702`, `g502`, com as chaves `id`, `name`, `present`, `devnode` (vazio quando ausente) e `capabilities` (as interfaces que o daemon expõe para o aparelho: hoje só o Waterforce tem `led`, `speed` e `telemetry`). A ordem das chaves na saída do `busctl` varia. Um trecho, com o Waterforce em `/dev/hidraw3`:

  ```text
  aa{sv} 3 5 "id" s "waterforce" "name" s "AORUS Waterforce X" "present" b true "devnode" s "/dev/hidraw3" "capabilities" as 3 "led" "speed" "telemetry" 5 "id" s "it5702" "name" s "B550M AORUS ELITE" ...
  ```

- A presença vem só do sysfs: o daemon não abre a placa-mãe nem o mouse. O nome da placa é o `board_name` do DMI, e o do Waterforce é `AORUS Waterforce X` até a primeira operação no aparelho (LED, velocidade ou perfil), que já lê o modelo com o `DE 00`; depois vira o modelo completo, como `AORUS Waterforce X 240`, com um `DevicesChanged`. O `DevicesChanged` sai quando a presença, o caminho ou o nome de um aparelho muda.
- O `Apply` recebe o efeito, as cores (de 0 a 8, `rrggbb`), o brilho e a velocidade. Brilho ou velocidade 0 valem o padrão do efeito, e o `off` só aceita brilho 0.
- As escritas pelo D-Bus sempre terminam com `B6`. O `--no-save` e o `--dry-run` existem só na CLI.
- A propriedade `LastApplied` da interface `Led` é o último LED aplicado **pelo daemon**, e não uma leitura do aparelho, que não tem leitura do LED. Ela dura entre execuções do `halod`: cada aplicação bem-sucedida (inclusive por perfil) grava `$XDG_STATE_HOME/halo/waterforce-led.last` (padrão `~/.local/state/halo/waterforce-led.last`), em TOML, com efeito, cores, brilho e velocidade. No início, o daemon publica o valor guardado antes do primeiro `Get`, sem abrir hidraw nem reaplicar nada. Arquivo ausente ou inválido deixa a propriedade vazia; inválido ou ilegível gera aviso. Uma falha ao guardar gera aviso, mas o `Apply` que já deu certo continua com sucesso. A CLI `halo led` fala direto com o aparelho e não lê nem atualiza esse arquivo; alterações externas podem deixar o registro diferente do anel.
- Os erros têm nome sob `io.github.leoodaviid.Halo1.Error`: `InvalidArgument`, `NotFound`, `PermissionDenied`, `Busy`, `Device`, `ProfileNotFound` e `Storage`.

#### Perfis

Cada perfil é um arquivo em `$XDG_CONFIG_HOME/halo/profiles/<nome>.toml` (sem a variável, `~/.config/halo/profiles/`), com seções opcionais:

```toml
[waterforce.led]
effect = "static"
colors = ["ff6600"]
brightness = 10      # opcional, de 1 a 10
speed = 5            # opcional, de 1 a 5

[waterforce.speed]
fan = "quiet"        # um preset ou um RPM de curva plana: fan = 1500
pump = "turbo"       # o lado ausente mantém o modo atual
```

O nome tem de 1 a 32 letras minúsculas, dígitos e hífen. As regras são as da CLI, e um perfil inválido é recusado sem alterar o arquivo. Pelo D-Bus:

```sh
busctl --user call $N $R $N.Profiles Save 'sa{sv}' noite 2 \
  waterforce.led 'a{sv}' 2 effect s static colors as 1 ff6600 \
  waterforce.speed 'a{sv}' 2 fan s quiet pump s turbo
busctl --user call $N $R $N.Profiles List
busctl --user call $N $R $N.Profiles Get s noite
busctl --user call $N $R $N.Profiles Activate s noite                  # devolve as seções aplicadas
busctl --user get-property $N $R $N.Profiles ActiveProfile
busctl --user call $N $R $N.Profiles Delete s noite
```

O `Activate` aplica a velocidade antes do LED. A velocidade é lida antes (`DE 00`, `DD`, `D9 01`, `D9 02`) e só é gravada, com `B6`, se for diferente do perfil, para não gravar a flash à toa. O LED é sempre aplicado, porque não tem leitura. Se uma seção falhar, as outras são tentadas mesmo assim, o erro diz quais foram aplicadas e o perfil ativo não muda. O nome do ativo fica em `$XDG_STATE_HOME/halo/active-profile`.

### Extensão do GNOME

A extensão (`extension/`, UUID `halo@leoodaviid.github.io`, GNOME Shell 50) é um cliente do `halod`: ela só fala com o D-Bus da sessão e não abre hidraw nem lê o sysfs. Esta versão faz o mínimo:

- Na barra, o ícone do halo e a temperatura em graus inteiros (`38°`): a do líquido, que é o padrão, ou a da CPU, escolhida em "Preferências do halo…" no fim do painel (ou com `gnome-extensions prefs halo@leoodaviid.github.io`). A troca vale na hora e fica guardada entre sessões. Com a temperatura inválida (`CoolantValid` ou `CpuValid` falso), aparece `--`, e sem leitura (`Available` falso no líquido, ou um `halod` que não publica a CPU) aparece só o ícone. Nas preferências, a CPU fica desabilitada enquanto o `halod` não publica a temperatura dela.
- Com o `halod` fora do D-Bus, o ícone fica esmaecido.
- Ao clicar, o painel mostra um carrossel com os aparelhos que o `halod` encontrou: o desenho, o nome e o status ("Disponível" com controle de LED, "Detectado" sem), com setas, indicador de página, roda do mouse e as teclas Esquerda e Direita. O anel do Waterforce aparece na cor do último LED que o `halod` aplicou (cinza enquanto ele não aplicou nada). No Waterforce, o painel controla o LED: efeito (os nove de uma cor), cor (cores prontas, matiz e hex), brilho de 1 a 10 e velocidade de 1 a 5, e o liga/desliga do cabeçalho. Cada mudança vira um único `Led.Apply` quando o gesto termina (ao soltar o slider, escolher a cor ou o efeito, ou Enter no hex), nunca durante um arraste, porque cada aplicação grava no aparelho (`99 B6`). A roda do mouse não muda os sliders. Depois de logout, reboot ou corte de energia, o painel abre com o último LED guardado pelo daemon; se ele estava ligado, o switch também aparece ligado, sem envio ao abrir. Religar volta ao último estado ligado conhecido na sessão, depois ao LED do perfil ativo e, por fim, ao `cycle`. O último ligado não é guardado separadamente: se o último registro era `off`, após login vale o perfil ou `cycle`. Os efeitos de paleta aplicados por um perfil aparecem só para leitura. Os aparelhos sem controle mostram o aviso de controle em desenvolvimento. Com o daemon fora do ar, mostra o aviso e as ações "Iniciar halod" e "Ver registro" (as últimas linhas do `journalctl --user -u halod.service`), desabilitadas se a unidade não estiver instalada.
- Abaixo do título, o botão do perfil ativo ("Perfil: noite", "Sem perfil", "Ativando…", ou "—" com o daemon fora do ar) abre o menu dos perfis salvos, lido de novo a cada abertura, com o ativo marcado e o efeito do LED de cada um ao lado. Escolher um perfil pede o `Profiles.Activate`, que grava no aparelho como pela CLI. Enquanto um `Led.Apply` está em andamento ou esperando, o menu não ativa nada; um ajuste feito durante a ativação sai depois dela.
- Quando o `halod` recusa um pedido, uma faixa acima dos controles diz o motivo (aparelho não encontrado, ocupado por outro processo, sem a regra udev, falha de comunicação ou o texto do daemon), e os controles voltam ao último estado aplicado. Numa ativação, ela diz o que o perfil já aplicou e que o perfil ativo não mudou. "Tentar de novo" reenvia uma única vez o pedido que falhou, e a faixa some no pedido seguinte.
- No rodapé, no aparelho com LED, a linha de status mostra "Aplicando…" (com "1 na fila"), "Ativando perfil…", "Aplicado ao <aparelho>", "LED desligado" ou "Estado do LED desconhecido".

A extensão não sobe o daemon sozinha: ela só observa o nome no D-Bus, e iniciar é sempre um gesto seu. Um `systemctl --user stop halod.service` fica respeitado. A página de detalhes do aparelho vem na próxima change (ver [docs/roadmap.md](docs/roadmap.md)).

Os erros da extensão aparecem no registro do Shell, que no Ubuntu fica no journal do usuário. Este comando devolve as linhas do `gnome-shell` (testado aqui, no GNOME Shell 50 com Wayland):

```sh
journalctl --user -b /usr/bin/gnome-shell --no-pager | grep -iE 'halo|JS ERROR'
```

O filtro `-u org.gnome.Shell@wayland.service` não serve: ele devolve `-- No entries --`, porque o Shell da sessão não roda nessa unidade. Um erro em `enable()` desativa só a extensão.

### Desenvolvimento da extensão

```sh
sh extension/tests/run.sh                 # lógica pura (barra e painel), com o gjs, sem o Shell
sh scripts/dev/headless-smoke.sh          # precisa de: cargo build -p halo-daemon
sh scripts/dev/nested-shell.sh [--daemon] [--profile]  # precisa do mutter-dev-bin
sh scripts/dev/watch-led-applies.sh [--address <endereço>]  # conta os Led.Apply e os B6
```

- `run.sh` roda os testes de `extension/lib/` com `gjs -m` e termina com código diferente de 0 se algum falhar.
- `headless-smoke.sh` carrega a extensão num GNOME Shell headless e confere que ela fica `ACTIVE`, que sobrevive a um ciclo `disable`/`enable` e que não deixa `JS ERROR` no log. Ele usa um `halod` de teste, com um sysfs falso, e confere que a extensão não ativa o `halod`.
- `nested-shell.sh` abre um Shell aninhado numa janela, com a extensão do repositório, para ver e clicar no painel. Sem `--daemon`, o painel mostra o daemon fora do ar. Com `--daemon`, sobe um `halod` de teste com o sysfs falso de `scripts/dev/fake-sysfs.sh`: o carrossel mostra só o Waterforce, a barra mostra o líquido a 31 °C ou a CPU (um `k10temp` falso) a 45 °C, e todo `Led.Apply` falha com `NotFound`, porque o nó (`hidraw99`) não existe. Nenhum modo de teste lê o `/sys` real. `--profile` grava um perfil `teste` com o LED tri-color e o marca como ativo, para testar o religar sem estado conhecido. Ao fechar a janela, o script mostra os `Led.Apply` que passaram pelo barramento do teste, com os argumentos. Um argumento inválido termina com código 2.

- `watch-led-applies.sh` só observa o D-Bus (com o `dbus-monitor`, sem root e sem chamar nenhum método do `halod`): mostra cada `Led.Apply` com os argumentos, cada sucesso e cada erro, e no Ctrl+C os totais. Cada `Apply` que dá certo muda o `LastApplied` e manda ao Waterforce um único `99 B6`, que grava no aparelho; um erro não manda nenhum, salvo um `Device` no meio da sequência, marcado como incerto. Sem `--address`, observa o D-Bus da sessão; o `nested-shell.sh` mostra o comando com o endereço do barramento do teste.

Os dois scripts de Shell rodam isolados, com `HOME`, `XDG_*` e `XDG_RUNTIME_DIR` próprios e um D-Bus próprio: um Shell de teste com o runtime real cria `/run/user/<uid>/gnome-shell-disable-extensions`, e a sessão desliga todas as extensões no próximo início. Ao terminar, eles conferem que esse marcador não apareceu.

### Um processo por aparelho

Só um processo do halo por vez conversa com cada aparelho. Ao abrir o hidraw, o halo toma um `flock` exclusivo no nó e espera até 5 s se outro processo do halo (a CLI ou o daemon) estiver com ele. Depois disso, desiste sem enviar nada e termina com código 5: `halo: /dev/hidraw2 ocupado por outro processo do halo`. A telemetria e o `--dry-run` não abrem o hidraw e não esperam.

Precisa do Rust estável (rustup). Licença: GPL-2.0-or-later, porque a lógica de protocolo é portada do OpenRGB.

Veja:

- [docs/hardware.md](docs/hardware.md): inventário do hardware, protocolos e permissões.
- [docs/architecture.md](docs/architecture.md): arquitetura proposta.
- [docs/roadmap.md](docs/roadmap.md): fases e próximos passos.

## Hardware alvo

| Dispositivo | Controlador | Situação |
|---|---|---|
| Placa-mãe Gigabyte B550M AORUS ELITE | ITE IT5702 (`048d:5702`), USB HID | Protocolo conhecido, acesso liberado |
| AORUS Waterforce X 240, telemetria | Driver `gigabyte_waterforce` do kernel (hwmon) | Funciona, só leitura |
| AORUS Waterforce X 240, anel e fans RGB | Castor3 (`1044:7a4d`), USB HID | Funciona: `halo led waterforce`, protocolo do GCC confirmado no aparelho |
| AORUS Waterforce X 240, velocidade da fan e da bomba | Castor3 (`1044:7a4d`), USB HID | Funciona: `halo speed waterforce`, presets do firmware confirmados no aparelho; curva Customized pendente |
| AORUS Waterforce X 240, tela LCD | Castor3 (`1044:7a4d`), USB HID | Leitura pelo `halo probe waterforce-lcd` (modo, itens, cores, mídia e carrossel, como o GCC); configuração e envio de mídia pendentes |
| Mouse Logitech G502 SE HERO | `046d:c08b`, USB HID | Protocolo conhecido |
| Teclado Redragon edição Horda (só LED vermelho) | Sino Wealth (`258a:013b`), USB HID | Protocolo desconhecido e de alto risco, investigar com REA |
| RAM Kingston DDR4 (`KF3200C16D4/16GX`) | SMBus do FCH; um controlador por pente em `0x58` + slot (API v2 do FURY CTRL, registradores do `KingstonFuryDRAMController`) | Só com o `acpi_enforce_resources=lax`. SPD pelo `halo probe ram` (Fury Beast Refresh); controladores pelo `halo probe ram-controller` e `halo led ram off`/`on`/`default`/`static`, com `sudo`. Modo independente e outros efeitos pendentes |
