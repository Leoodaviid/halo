# it5702-led Specification

## Purpose

Controlar a fita ARGB ligada ao `D_LED1` da placa-mãe pelo controlador ITE IT5702, com cor estática e desligar, só com pacotes conferidos no OpenRGB e no driver oficial do GIGABYTE Control Center.

## Requirements

### Requirement: Cor estática no D_LED1
O `halo led it5702 static --color RRGGBB` SHALL enviar, nesta ordem, os feature reports `CC 32 00`, `CC 25` e `CC 28`, cada um com 64 bytes completados com zeros. O `CC 25` SHALL levar a zona `0x20`, o tipo 1 (estático), o brilho máximo e a cor na ordem `B G R 00`. O `CC 28` SHALL selecionar só a zona `0x20`.

#### Scenario: Vermelho no brilho padrão
- **WHEN** o usuário pede a cor `ff0000` sem brilho
- **THEN** o `CC 25` enviado é `cc 25 20 00 00 00 00 00 00 00 00 01 ff 00 00 00 ff 00`, seguido de zeros
- **AND** o `CC 28` enviado é `cc 28 20 00 00 00`, seguido de zeros

#### Scenario: Ordem dos canais
- **WHEN** o usuário pede a cor `112233`
- **THEN** os bytes 14 a 17 do `CC 25` são `33 22 11 00`

### Requirement: Níveis de brilho
O `static` SHALL aceitar `--brightness` de 1 a 9, com padrão 9, e enviar respectivamente 26, 51, 77, 102, 128, 153, 179, 204 e 255, os valores do GCC. Outro valor MUST ser recusado antes de abrir o aparelho, com código 2.

#### Scenario: Brilho mínimo
- **WHEN** o usuário pede o brilho 1
- **THEN** o byte 12 do `CC 25` é `1a`

#### Scenario: Fora da faixa
- **WHEN** o usuário pede o brilho 0 ou 10
- **THEN** nada é enviado e o código de saída é 2

### Requirement: Desligar a fita
O `halo led it5702 off` SHALL enviar a mesma sequência do `static` com a cor `000000` e o brilho 255, como o GCC ao desligar. As opções de cor e brilho MUST ser recusadas no `off`, com código 2.

#### Scenario: Desligar
- **WHEN** o usuário executa o `off`
- **THEN** o `CC 25` enviado tem o tipo 1, o brilho `ff` e a cor `00 00 00 00`

#### Scenario: Cor no off
- **WHEN** o usuário executa o `off` com `--color`
- **THEN** nada é enviado e o código de saída é 2

### Requirement: Cor obrigatória no static
O `static` SHALL exigir `--color` com seis dígitos hexadecimais. Sem ela, ou com um valor inválido, MUST terminar com código 2 sem procurar o aparelho.

#### Scenario: Static sem cor
- **WHEN** o usuário executa o `static` sem `--color`
- **THEN** o sistema explica que a cor é obrigatória, não abre o aparelho e termina com código 2

### Requirement: Controlador conferido antes da escrita
Antes do primeiro pacote de escrita, o sistema SHALL ler a configuração com `CC 60` e exigir uma resposta de 64 bytes cujo nome de produto comece com `IT5702`. Sem isso, MUST NOT enviar nenhum pacote de escrita, e SHALL terminar com código 5.

#### Scenario: Controlador esperado
- **WHEN** o `CC 60` responde `IT5702-GIGABYTE V2.0.10.0`
- **THEN** o sistema envia os três pacotes

#### Scenario: Outro produto
- **WHEN** o nome lido não começa com `IT5702`
- **THEN** só o `CC 60` foi enviado, a saída mostra o nome lido e o código de saída é 5

### Requirement: Comandos permitidos
O `led it5702` SHALL enviar apenas `CC 60`, `CC 32`, `CC 25` e `CC 28`. MUST NOT gravar na flash (`CC 5E`, `CC 47`), mudar a calibração (`CC 33`) ou a contagem de LEDs (`CC 34`), nem escrever o efeito de outra zona.

#### Scenario: Nenhuma gravação
- **WHEN** um `static` ou um `off` termina, com ou sem erro
- **THEN** nenhum pacote enviado tem como comando `CC 5E`, `CC 47`, `CC 33` ou `CC 34`

### Requirement: Falha no envio
Se um pacote de escrita falhar ou não for aceito com os 64 bytes, o sistema MUST NOT enviar os seguintes, e SHALL dizer qual pacote falhou, avisar que a fita pode ter mudado e terminar com código 5.

#### Scenario: Falha no efeito
- **WHEN** o envio do `CC 25` falha
- **THEN** o `CC 28` não é enviado, a saída cita o `CC 25` e o código de saída é 5

### Requirement: Simulação
Com `--dry-run`, o sistema SHALL validar os argumentos e mostrar em hexadecimal os três pacotes de escrita, sem procurar nem abrir o aparelho.

#### Scenario: Simulação sem o aparelho
- **WHEN** o usuário simula uma cor válida numa máquina sem o IT5702
- **THEN** a saída mostra o `CC 32`, o `CC 25` e o `CC 28`, e o código de saída é 0

### Requirement: Acesso e saída
O sistema SHALL achar o controlador por `048d:5702` e usage page `0xFF89`, com acesso exclusivo durante o envio. Sem o aparelho, SHALL terminar com código 3; sem permissão, com código 4 e a indicação da regra udev; ocupado, com código 5. No sucesso, SHALL informar o nó e que nada foi gravado na flash.

#### Scenario: Sem o controlador
- **WHEN** não há hidraw do `048d:5702` com a usage page `0xFF89`
- **THEN** nada é enviado e o código de saída é 3

#### Scenario: Aplicado
- **WHEN** os três pacotes são aceitos
- **THEN** a saída mostra o que foi aplicado, o nó e o aviso de que nada foi gravado na flash, e o código de saída é 0
