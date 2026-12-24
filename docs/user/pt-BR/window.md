# A janela do BigSound

Este guia percorre a janela página por página: o que cada controle mostra e o
que muda quando você mexe nele.

A janela tem duas colunas, sempre à vista; a largura mínima é 770 px. À
esquerda fica a lista de páginas, cada uma com o seu estado embaixo do nome
e, em Ouvir e Falar, o volume no fim da linha:

| Página | O estado mostra | Exemplo |
|---|---|---|
| Ouvir | onde o som toca, ou em quantos lugares | Notebook 72%, 2 lugares |
| Falar | o microfone em uso | Microfone interno 100% |
| Programas | quantos programas tocam, usam o microfone e gravam o som | 2 tocando · 1 no microfone |
| Dispositivos | quantas placas de som e fones Bluetooth estão conectados | 3 conectados |

A janela abre em **Ouvir**. Quando o serviço de som para, ou o
WirePlumber reinicia sem parar, uma faixa no alto de todas as páginas diz
isso, com **Reiniciar o serviço de som**; quando reiniciar não resolveu,
**Pedir ajuda a uma IA**. Um plugin que falhou aparece na faixa de Ouvir
ou de Falar, com **Tentar de novo**, e o item dessa página mostra um ícone
de erro no lugar do seu; um silêncio, como a saída no mudo, aparece no
primeiro cartão de Ouvir com o botão que resolve.

O menu principal (☰, ou `F10`) tem **Salvar como perfil…**, **Importar
perfil…**, **Exportar perfil…** e **Restaurar o padrão…**; depois **Algo errado com o som?** e
**Relatório para o suporte…**; e **Atalhos de teclado** e **Sobre o
BigSound**. Restaurar o padrão… pergunta antes e diz o que volta e o que
fica. Algo errado com o som? abre "O que está acontecendo?", que lista
sintomas e o que fazer com cada um; está em
[Diagnóstico](troubleshooting.md#o-que-está-acontecendo). O relatório confere a
instalação com `bigsound doctor` para quem ajuda você; está em
[Relatar um problema](troubleshooting.md#relatar-um-problema). Sobre traz, em
Créditos, os projetos que criaram os modelos dos filtros de voz. Os
atalhos de teclado estão no [README](../../../README.md#use).

`bigsound-app --page listen`, `speak`, `programs` ou `devices` abre a
janela nessa página, ou leva a ela a janela que já está aberta; `--page
help` abre "O que está acontecendo?".
`bigsound-app --input` faz o mesmo com **Falar**. O botão de configurações
do applet BigSound, na bandeja do Plasma, abre a janela.

Todo número ao lado de uma barra aceita digitação: clique nele, ou chegue
a ele com `Tab` e aperte `Enter`, digite o valor e confirme com `Enter`;
`Esc` desiste. Embaixo aparece a faixa aceita ("De 0% a 200%"), e um número
fora dela deixa o valor como estava. Um volume
no mudo diz **Mudo** no lugar da porcentagem, na cor de aviso; mudar o
volume tira do mudo. Mudar o volume de uma saída toca um clique curto por
ela, para você ouvir quão alto está; no BigDesktop o clique segue a
configuração de som dele.

A roda do mouse sobre uma barra rola a página, para que descer por uma
página de volumes não mude o que passa embaixo do ponteiro. A barra só
responde à roda quando tem o foco do teclado, depois de um clique nela ou de
chegar a ela com `Tab`. As setas do teclado e os leitores de tela mudam a
barra como sempre.

A janela abre na hora e acompanha as configurações do BigSound sem
consultas periódicas: uma mudança feita pelo terminal, ou um dispositivo
conectado, aparece assim que acontece. Ela não precisa de um serviço do
BigSound, nem para o **Voz**. Se uma alteração falha, a
janela diz por quê (outro programa alterando as configurações, nenhum
dispositivo de som em uso, o WirePlumber sem a configuração do BigSound) e os
controles voltam ao que as configurações guardam.

## Ouvir

![Página Ouvir: Alto-falantes sobre a cor de destaque com Escolher outro, o selo e o nível em blocos, o volume, Ajustar à minha audição e Equalizador, Tipo de aparelho e Modo noite, Ajustar ao meu gosto e Ajustes de cada saída](../../../assets/screenshots/main-light.png)

Ouvir junta onde o som toca e como ele soa. O primeiro cartão tem o
mesmo formato do de Falar: sobre a cor de destaque, o nome da saída em uso
com o modelo embaixo e **Escolher outro**.

**Escolher outro** abre a lista das saídas, cada uma com o ícone, o nome e o
modelo; a em uso tem a marca. Num Bluetooth a lista avisa: "O som chega um
pouco atrasado, e o volume máximo é limitado". Escolher uma saída passa o
som para ela. Com duas saídas ou mais, a lista termina em **Tocar em
vários lugares…**, que troca a lista por caixas de marcar, com a saída em
uso já marcada. Cada caixa vale assim que você marca ou desmarca: com duas
ou mais marcadas, o som toca em todas; com uma, só nela. A última caixa
marcada não desmarca. Se a saída em uso for desmarcada, a primeira marcada
passa a ser a saída em uso.

Com o som em vários lugares, o cartão diz "2 lugares" (ou quantos forem) e
os nomes deles, e mostra um volume para cada lugar,
cada um com o seu processamento. Uma nota avisa que os lugares podem tocar
um pouco fora de sincronia, com **Ajustar a sincronia**, que mostra
**Acertar a sincronia**, de −200 a +200 ms: positivo atrasa os outros
lugares, negativo atrasa a saída em uso. Um acerto já feito aparece direto.
O acerto fica guardado para a próxima vez. Um programa que você mandou para
uma saída em Programas continua só nela. A
[linha de comando](command-line.md#tocar-em-mais-de-um-lugar-ao-mesmo-tempo)
diz como o atraso entre as saídas é medido.

**Ajustes de cada saída**, no fim da página, abre
[Saídas de som](#saídas-de-som-e-microfones), com o volume de cada lado, o
conector, **Sincronizar com a imagem**, os formatos no HDMI e as correções
de cada saída. O link de uma TV em Dispositivos abre a mesma página.

Embaixo do nome, um selo diz se a saída toca: **Tocando** com o programa
que toca ("Tocando • Firefox"), **Pronto • Nada tocando**, **Mudo** ou **Sem
serviço de som**; ao lado fica o nível em blocos, com a escala em dB. O
nível lê o som depois do volume da saída e só mede enquanto a página está à
vista e algo toca; a janela escondida ou minimizada não mede nada. Com o
som perto do máximo, o cartão avisa: "**Alto demais: pode distorcer.**
Abaixe aqui e aumente no receiver ou na caixa de som."

Depois vem o **Volume** da saída em uso, com o botão de mudo, e embaixo
**Ajustar à minha audição** e **Equalizador**, que abrem as páginas deles.
O teste de som, com a pergunta **Você ouviu o som?**, fica em
[Saídas de som](#saídas-de-som-e-microfones). Num Bluetooth, uma linha diz:
"Bluetooth: o volume máximo é limitado e o som chega um pouco atrasado.
Para tocar ou gravar ao vivo, use cabo."

Quando o computador vê por que não há som, o cartão diz o motivo numa
linha, com um botão que resolve. A janela confere, nesta ordem, o que ela
já lê do serviço de som:

| O cartão diz | Quando | O botão |
|---|---|---|
| Nenhum aparelho de som encontrado | não há placa de som nem Bluetooth que toque, e nenhuma placa daria som em outro modo | **Ver os aparelhos** abre Dispositivos |
| Sem som: a placa de som … está desligada / agora só grava | não há saída, e o modo da placa é o motivo | **Conferir a placa de som** leva ao botão que resolve em Placas a conferir |
| Sem som: nada está conectado onde … toca | a placa diz que nada está ligado para o modo da saída em uso, como um HDMI sem tela | **Conferir a placa de som** |
| Sem som: … está no mudo | a saída em uso está no mudo | **Ativar o som** |
| Sem som: o volume está em 0 % | o volume da saída em uso é 0 % | **Mostrar o volume** põe o foco no volume |
| … está no mudo | o único programa que toca está no mudo | **Ativar o som** tira o programa do mudo |
| … está em 0% | o único programa que toca está em 0 % | **Ver o programa em Programas** abre Programas |

Uma saída padrão que não é placa de som nem Bluetooth, como um filtro, não
é conferida. A linha some assim que o motivo deixa de valer.


Enquanto um fone Bluetooth é a saída em uso e um programa grava o
microfone dele, o fone fica no modo de chamada, que toca a música abafada.
O cartão diz então "O microfone do fone está numa chamada", com **Usar …**,
com o nome de outro microfone: ele passa a ser o microfone em uso, os
programas que gravam o fone passam para ele, e o fone volta ao modo de
música.

Logo abaixo, um cartão diz para o que o BigSound otimiza a saída:
"Otimizado para Alto-falantes do notebook", quem escolheu ("Escolhido pelo
BigSound" ou "Escolhido por você") e o que o tipo faz. **Trocar** abre a
lista de tipos: **Automático** (com o tipo que ele escolhe), Alto-falantes
do notebook, Fones de ouvido, Caixa Bluetooth, TV ou monitor, Caixas de som
e **Som original (sem melhorias)**, e os perfis que você salvou. Enquanto
o tipo é escolha sua, **Voltar ao automático** devolve a escolha do
Automático. O que cada tipo faz está em [Perfis](profiles.md).

Uma saída que o BigSound não reconhece toca o som original, e o cartão
pergunta **Caixa de som ou fone?** no lugar, com **Caixa de som**, **Fones
de ouvido** e **Outro…**, que abre a mesma lista; a resposta fica lembrada
para o dispositivo naquele conector. A linha dela em
[Saídas de som](#saídas-de-som-e-microfones) também pode dispensar a
pergunta.

Depois do cartão, **Modo noite** abaixa explosões e outros estouros repentinos e deixa as
vozes em destaque: um estágio de picos de 4:1 acima de −12 dBFS, sem ganho
de compensação; enquanto ele está ligado, o volume fica estável como se
**Volume estável** estivesse em Bastante ou mais.

**Som original (sem melhorias)** é como se desligam as melhorias de um
aparelho: "O BigSound não mexe no som deste dispositivo; sem atraso". Num
Bluetooth ele diz "Sem melhorias; fica só a proteção do Bluetooth contra
distorção". Escolhido, o cartão diz "Sem melhorias: modo noite,
equalizador e ajustes ficam desligados", Saídas de som marca a faixa dele
com **Em uso · Som original**, e Modo noite, **Ajustar à minha audição**, o
**Equalizador** e Ajustar ao meu gosto ficam indisponíveis: o BigSound
recusa mudá-los. Escolha outro tipo de aparelho para voltar a ajustar o
som. O que o Som original faz está em [Perfis](profiles.md#som-original).

Com as melhorias desligadas para todos os aparelhos, pela linha de comando
(`bigsound disable`) ou por uma versão anterior do BigSound, Ouvir diz **As
melhorias estão desligadas** ("Todos os aparelhos tocam o som original"),
com **Ligar melhorias**. Uma faixa no topo da página diz quando o WirePlumber
está sem a configuração do BigSound ou um plugin falhou, com o botão que
resolve; **Tentar de novo** apaga a marca do plugin e carrega o
processamento de novo. A mesma faixa aparece quando um plugin marcado deixa
um microfone sem os filtros.

Por fim vêm **Ajustar ao meu gosto**, que abre a página descrita abaixo, e
**Ajustes de cada saída**.

## Ajustar ao meu gosto

![Ajustar ao meu gosto: a saída em uso, Vozes e volume, Grave, e Som envolvente com os ajustes finos](../../../assets/screenshots/advanced-light.png)

A página é da saída em uso, com o nome dela no alto sobre **Tudo no
normal** ou o que você mudou, com **Voltar ao normal**. Cada som aparece
uma vez, primeiro a quantidade e embaixo os ajustes finos, fechados:

1. **Vozes e volume**: **Deixar as vozes mais claras** e **Volume
   estável**, que dizem a quantidade em palavras: **Desligado**, **Pouco**,
   **Médio** ou **Bastante**. Vozes mais claras realça a presença e o ar das
   vozes, já audível em Pouco; volume estável deixa um vídeo ou uma cena
   perto do volume do outro ao longo de alguns segundos (um nivelador de
   volume percebido, EBU R128).
2. **Grave**, em palavras, que reforça o grave que a caixa toca e recria o
   que ela não toca.
3. **Som envolvente**: Desligado, Suave, Natural ou Intensa, com a linha
   que diz o que a escolha faz e, no fone, que
   [filmes e jogos em 5.1 ou 7.1](profiles.md#filmes-e-jogos-em-51-e-71)
   tocam ao seu redor; **Ajustes finos do som envolvente** têm o modelo de
   cabeça, a **Quantidade** e a **Abertura**.
4. **Equalizador**, que abre o [Equalizador](#equalizador).
5. **Estéreo e proteção**: **Largura do estéreo** e **Proteção contra
   estouro**; **Ajustes finos** têm **Teto de saída**, **Recuperação da
   proteção** e **Ganho de entrada**.
6. **Meus perfis**: **Salvar como perfil…** e **Perfis salvos**, a página
   dos perfis que você salvou. Um clique num deles o toca; cada um tem um
   menu ⋮, também aberto pelo clique direito, com Renomear…, Exportar… e
   Excluir. Excluir pergunta antes, porque os ajustes do perfil se perdem
   e não há como desfazer. **Importar…** fica no alto dessa página.

As barras de valor contínuo marcam o valor da otimização em uso, e o número
delas aceita digitação.

## Falar

![Página Falar: Microfone interno com Escolher outro sobre a cor de destaque, Pronto e o nível em blocos, Volume, Nivelar, os botões Ouvir minha voz, Ajustar volume e Equalizador; depois Reduzir ruído de fundo com a intensidade e a detecção de voz, Reduzir eco do ambiente e Só a minha voz](../../../assets/screenshots/speak-light.png)

Falar é a página do microfone em uso; o título dela é **Entrada de
áudio**. O primeiro cartão mostra o nome do microfone, como "Microfone
interno", com o modelo embaixo, sobre a cor de destaque.

**Escolher outro** abre a
lista dos microfones, **Falar por**, cada um com ícone, nome e modelo; o
que está em uso tem a marca. Escolher um passa a gravar por ele. Com dois
microfones ou mais, a lista termina em **Ajustar cada microfone…**, que abre
**Microfones**, onde cada um tem o seu volume e os seus ajustes (veja
[Microfones](#saídas-de-som-e-microfones)).

Embaixo do nome, uma pílula diz **Pronto** com o que o nível quer dizer:
"Bom nível", "Baixo", "Quase alto demais" ou "Alto demais", também quando
nenhum programa grava o microfone: Falar o mantém aberto para lê-lo, e o
indicador de microfone do sistema mostra o BigSound usando-o; ou "Mudo",
"Sem entrada" ou "Sem serviço de som". Ao lado, o nível acende em blocos
sobre uma escala de −30 a 0 dB. Depois vêm:
- **Volume**, o volume do microfone.
- **Ajustar o volume automaticamente**, a mesma chave
  [do ⌄ de cada microfone](#o--de-cada-microfone). Funciona também sem
  **Reduzir ruído de fundo**: nesse caso o BigSound tira o ruído só do que
  ele escuta para achar a sua voz, não do que os programas gravam.
- **Nivelar** (ⓘ): leva a sua voz ao volume ideal, como no rádio; em 0 %
  fica desligado. Uma voz baixa sobe e uma voz alta desce em cerca de um
  segundo, tanto mais quanto maior o valor, e as palavras mantêm a forma
  natural. Respiração e ruídos entre elas não mudam o ajuste. Quem fala
  perto do microfone também sobe: **Só a minha voz** tira essas pessoas. Com
  o Nivelar ligado, **Ajustar o volume automaticamente** nunca passa o
  microfone de 100 %, onde o som poderia distorcer.
- **Ouvir minha voz**, que toca o microfone 2 s depois na saída em uso e
  vira **Parar de ouvir**. Fica ligado até você desligar ou fechar o
  BigSound. Use fones: pelas caixas, o som volta para o microfone.
- **Ajustar volume**, que abre o [Ajustar volume](#ajustar-volume).
- **Equalizador**, que abre o [equalizador da voz](#equalizador-da-voz).

Embaixo do cartão, um cartão por filtro:
- **Reduzir ruído de fundo**, com um interruptor: ligado, "Elimina
  ventilador, teclado, trânsito e ruídos do ambiente", e o ícone ganha a
  cor de destaque; desligado, o microfone passa sem mudança, para música
  ou som que você quer gravar. Enquanto ele roda, **Qualidade** escolhe o
  modelo de IA: **Leve**, o DeepFilterNet3 ("Modelo de IA DFN3: usa pouco o
  processador"), ou **Alta qualidade**, o DPDFNet-2 de 48 kHz, que tira
  mais por umas 5 vezes o processador. Os dois também silenciam o
  microfone enquanto você não fala, com cerca de 66 ms de atraso no total.
  Com o pacote opcional `voice-isolator-native` e um processador com AVX2 e FMA,
  **Máxima**, o Inworld Voice Isolator ("Modelo de IA Voice Isolator:
  remove tudo menos a sua voz e usa cerca de 4 núcleos do processador"),
  mantém só a voz, tirando também vozes mais baixas em volta, com cerca de
  140 ms de atraso e sem detecção de voz: o próprio modelo silencia as
  pausas. **Pausar no silêncio**, desligado de início, deixa o modelo
  descansar de um segundo depois que você para de falar até voltar a falar,
  o que economiza processamento e bateria; uma voz muito baixa pode ser
  cortada. **Máxima (GPU)** roda o mesmo modelo em uma placa de
  vídeo com Vulkan 1.3, usando pouco do processador; fica indisponível
  enquanto nenhuma placa deste computador o roda, ou num processador sem
  F16C. Com o filtro desligado, um microfone na Máxima toca o grafo do
  Leve, que custa pouco.
  Ligá-lo liga os filtros do microfone, se estavam desligados. A
  **Intensidade** diz quanto do ruído sai; menos deixa a voz mais natural.
  A **Detecção de voz**: "Deixa mudo enquanto
  ninguém fala. 1 mantém vozes baixas; 5 silencia mais e pode cortar
  palavras fracas". Trocar a qualidade a põe no nível que combina com o
  modelo: 3 no Leve, 1 na Alta qualidade. Com o Leve e um ajuste dele feito
  pela linha de comando (`dfn-snr-gate`, `dfn-post-filter` ou
  `dfn-startup-mute`), uma linha diz "Valores definidos pela linha de
  comando substituem os recomendados do modelo DFN3.", com **Voltar ao
  padrão**.
- **Reduzir eco do ambiente**: "Remove da captura de áudio os sons que você
  estiver ouvindo em caixas de som ligadas no computador". O menu tem
  **Automático**, que o reduz quando o microfone pode ouvir as caixas de
  som e não com fones, **Sempre** e **Desligado**; uma etiqueta ao lado do
  título diz o que ele faz agora: "Quem está na chamada não ouve a própria
  voz de volta", "Desligado com fones" ou "Parado".
- **Só a minha voz** (experimental), "Remove a voz de outras pessoas". Usa
  o VoxLock (aprende com 3 s da sua voz; cerca de 36 ms de atraso, um
  núcleo inteiro do processador), que tira as outras vozes, mas não o
  ruído. É independente do filtro de ruído: com o filtro de ruído ligado,
  ele limpa o som primeiro e o VoxLock deixa passar só a sua voz;
  desligado, o VoxLock roda sozinho.

Sem nenhuma configuração sua, Nivelar começa em 50%, Reduzir ruído de
fundo no Leve com a intensidade em 90%, e Reduzir eco do ambiente no
Automático.

### Só a minha voz

Só a minha voz precisa do pacote `voxlock-native` e de um computador que
rode o VoxLock sem atrasar o som. A janela pergunta isso ao
`biglinux-microphone-cli voice-print show` cada vez que Falar aparece e
depois de gravar ou apagar a voz; a primeira pergunta depois de instalar
ou atualizar o pacote mede o processador por alguns segundos. Sem o
pacote, o interruptor fica indisponível e a linha diz "Precisa do pacote
voxlock-native, que não está instalado."; num computador lento demais,
"Este computador é lento demais para usar sem atrasar a voz.".

Ligar Só a minha voz sem uma voz gravada abre **Gravar sua voz**:
leia em voz alta, sozinho, o texto do cartão. O medidor mostra o nível,
a barra enche só enquanto ele ouve voz, até 6 s de voz (20 s no máximo),
e a linha embaixo diz "Ouvindo sua voz…" ou, em negrito, "Fale um pouco
mais alto". **Cancelar**, fechar o diálogo ou fechar a janela param a
gravação e deixam a voz que havia. No fim, "Sua voz foi gravada" liga
Só a minha voz, com **Pronto**, que fecha, e **Gravar de novo**. Se ele ouviu
voz de menos, ou a gravação falhou, a página diz por quê, com **Tentar de
novo**. A gravação fica só neste computador, em
`~/.local/share/voxlock-native/voice.f32`. Com uma voz gravada, o
interruptor vale na hora.

Com Só a minha voz em uso, embaixo dele aparecem **Gravar de novo** e
**Excluir minha voz**. Excluir pergunta antes ("Excluir a sua
voz?"): Só a minha voz é desligado em todos os microfones, e a voz é
apagada. O filtro de ruído fica como estava.

Se o pacote sai ou a voz some depois de ligar, o microfone toca sem Só a
minha voz, só com o filtro de ruído escolhido, e o cartão diz por quê:
"Outras vozes passam: não há voz gravada para Só a minha voz.", com
**Gravar sua voz**, ou "Outras vozes passam: Só a minha voz não está
instalado (o pacote voxlock-native).".

Quando um plugin falha e tira os filtros do microfone em uso, uma faixa no
alto de Falar diz qual, como em Ouvir, com **Tentar de novo**.

Estes controles mudam os filtros que o microfone em uso toca: os de todos
os microfones, ou os próprios dele, se ele tem. Neste caso, a página diz
"Só para …, que tem filtros próprios". Reduzir eco do ambiente é de
todos os microfones.

### Equalizador da voz

O **Equalizador**, em Falar, abre o da voz: **Natural** ("Sua voz como ela
é", nenhum ponto seu), **Podcast** ("Mais corpo e presença, como no
rádio") ou **Personalizado** ("Moldado por você no equalizador"), e doze pontos de −20 a +20 dB sobre o espectro do
que o microfone grava, com as mesmas regras do [Equalizador](#equalizador).

Com Natural escolhido, o **Tom automático**, ligado por padrão, corrige um som
abafado, estridente ou com graves demais. Ele aprende com cerca de um minuto
da sua voz em cada microfone enquanto os programas gravam, ignora as vozes
mais baixas, e o que aprendeu toca a partir da próxima gravação: o tom nunca
muda durante uma. Ele corta no máximo 6 dB, reforça no máximo 3 dB e não mexe
em nada acima de 8 kHz. Os pontos mostram o que toca; mover um deles torna a
curva sua. Ele só aprende nos microfones cujo volume se ajusta
automaticamente.

### Os ajustes finos do som envolvente

Eles têm o modelo de cabeça, a **Quantidade**, de 0 a 100 % (50 % por
padrão), que diz quanto o som sai de dentro da cabeça, misturando o som
direto com o das caixas virtuais, e a **Abertura** das caixas virtuais. A
Abertura para só nos ângulos medidos e mostra o ângulo em graus ("47°"). O ângulo vale
quando você solta a barra, ou meio segundo depois da última seta do
teclado; um ângulo digitado vai para o ângulo medido mais perto. Enquanto
o som carrega no ângulo novo, cerca de um segundo, um indicador gira ao
lado do número. Com a profundidade em Desligado,
as duas barras ficam indisponíveis e o grupo diz que valem com Suave,
Natural ou Intensa. O que cada
uma faz ao som está em
[Perfis](profiles.md#profundidade).

## Equalizador

**Equalizador**, em Ajustar ao meu gosto, abre esta página. Doze pontos,
de 32 Hz a 16 kHz, cada um de −20 a +20 dB, sobre a curva que eles formam e
o espectro ao vivo do som que sai, já equalizado. A curva passa por cada
ponto: vizinhos não se somam, e o ponto mais grave e o mais agudo são
prateleiras. Arraste um ponto para mudar a frequência e o ganho, ou
escolha-o e digite a frequência, o ganho e a largura. Um ponto levado além
do que a curva alcança com os vizinhos onde estão para no mais longe que
ela alcança, e a legenda diz que os vizinhos o limitam: mova-os também para
levá-lo além. A curva é calculada com os mesmos filtros que tocam o som, e a
legenda diz de quanto a quanto ela vai.

**Curva** toca a **Padrão**, a do perfil, a **Plano** ou a
**Personalizado**, a última que você moldou, que fica guardada enquanto
outra toca. Plano só aparece quando a Padrão ainda não é plana, como
num perfil seu. **Volume automático** abaixa o som o quanto os pontos o
levantam, para que um reforço mude o timbre e não o volume.

Quando o som fica alto demais numa frequência que os pontos levantam, uma
linha avisa e **Abaixar esses pontos** os abaixa; **Desfazer** os traz de
volta.

**Corrigir meu fone**, no fim do Equalizador enquanto a saída em uso pode
ter fone (não nas caixas do notebook nem numa tela), toca nela a correção
do modelo do seu fone. Em [autoeq.app](https://autoeq.app), escolha o modelo, o formato
**Equalizer APO (ParametricEQ)** e baixe o `ParametricEQ.txt`; depois use
**Importar…** e escolha o arquivo. A linha diz o que vale, como "Correção
para Sennheiser HD 600 aplicada · 10 filtros". A chave desliga a correção
sem esquecê-la, **Trocar…** importa outra e a lixeira a remove. O BigSound
não baixa nem traz correções: o arquivo é o que você escolheu.

O BigSound lê do arquivo a linha `Preamp` e até 10 filtros `PK`, `LSC` e
`HSC` (`LS` e `HS` com Q), cada um com `Fc` de 10 Hz a 20 kHz, `Gain` de
−20 a 20 dB e `Q` de 0,1 a 10, e o pré-ganho de −30 a 12 dB; linhas de
comentário e filtros `OFF` não contam. Um arquivo com outra coisa (outro
tipo de filtro, `Channel`, `Include`, um valor fora da faixa, mais de
10 filtros, mais de 64 KiB) é recusado inteiro, com a linha e o motivo.

Enquanto a correção toca, o perfil deixa de tocar a curva do próprio
equalizador nesta saída: a curva do perfil Headphones é para fones em
geral, e o arquivo já corrige este. As faixas que você mudou nesta saída
continuam valendo. Desligada ou removida, a curva volta.

## Programas

![Página Programas: os cartões de Jogo, de Rádio com a capa e a faixa que toca e de Notificações do computador, e o de um gravador](../../../assets/screenshots/programs-light.png)

**Tocando** tem um cartão por programa que toca, na ordem em que começaram,
e **Notificações do computador** no fim. **Gravando** aparece quando algum
programa grava, com um cartão para cada um. Sem nada tocando nem gravando,
a página mostra o cartão **Nada tocando**, e Notificações do computador continua
embaixo dele. Na barra lateral, Programas diz quantos tocam e quantos
gravam: "2 tocando · 1 no microfone".

Um cartão de Tocando tem, na primeira linha:

- o ícone e o nome do programa, e ao lado do nome o que ele toca;
- embaixo do nome, o medidor do som dele com a palavra do nível ("Bom
  nível", "Alto demais"), "Em silêncio" quando nada soa e "Mudo" quando
  o programa está no mudo;
- o mudo e o volume com a porcentagem.

E na segunda:

- **Tocando em: Alto-falantes**, que abre o menu de onde o programa toca.
  O menu começa por "Sempre o dispositivo em uso", o padrão.
- Os botões do player de mídia, quando um combina com o programa (veja
  abaixo).
- **Voz**, que liga o filtro de voz só naquele programa; com
  ele ligado aparece **Ligar sempre neste programa** (veja
  [Voz nos programas](clearer-voice.md)).
- **Volume de cada lado** (ou **de cada canal**), num som de dois lados ou
  mais: mostra um volume para cada lado, com a porcentagem que aceita
  digitação. O volume do cartão mantém a diferença entre os lados.

Numa janela estreita o volume passa para uma linha própria, embaixo do
nome.

O cartão de **Notificações do computador** é o volume com que começa todo som de
aviso e de notificação. O medidor dele mostra o aviso que toca.

O cartão de um programa que grava tem o nome, o que ele ouve ("Ouvindo o
Microfone interno" ou "Gravando o que toca em Alto-falantes"), o ponto
vermelho com "Usando o microfone" ou "Gravando o som" e o medidor do som que ele recebe. Embaixo:

- **Gravar de**, com os microfones e "O que toca em …" para cada saída; com
  o processamento ligado, essa escolha diz "(sem as melhorias do BigSound)",
  porque a gravação recebe o som antes do processamento. A saída em uso que
  toca o Som original não tem essa nota: quem a grava ouve o que ela toca.
- **Volume desta gravação**, com o mudo, que diz quanto o programa ouve de
  você ou do que toca.
- **Volume de cada lado**, como nos cartões de Tocando.

Quando um player de mídia (MPRIS) combina com o programa, o cartão usa o que
o player diz:

- Ao lado do nome aparecem o título, o artista e o álbum, as partes que o
  player informa, e "· Pausado" quando pausado. Um texto longo termina em
  "…"; parar o ponteiro sobre ele mostra o texto inteiro.
- No lugar do ícone aparece a capa do álbum, quando o player aponta um
  arquivo do computador. Uma capa na internet não é baixada: o cartão fica
  com o ícone do programa.
- Quando o programa se apresenta só com o nome do executável, o cartão usa
  o nome e o ícone que o player dá a si mesmo.
- O cartão aberto tem os botões de faixa anterior, tocar ou pausar e
  próxima faixa. Anterior e próxima aparecem quando o player tem uma lista
  para percorrer, e ficam apagados quando não há faixa para onde ir.

Sem player, o cartão mostra ao lado do nome o título que o próprio programa
dá ao som, quando ele dá um.

## Saídas de som e Microfones

Estas páginas fazem o que o pavucontrol faz. Todo volume é a mesma faixa:
nome e detalhe do aparelho, "Em uso", as ferramentas e, embaixo, o mudo, a
barra de 0 a 200 % com uma marca em 100 % e o nível do som dentro dela. O
número aceita digitação, e a dica dele mostra o valor em dB; a dica da
barra mostra o pico do som que chega, em dBFS ("Pico: −12,3 dBFS"). Acima
de 100 %, a nota "Acima de 100%, o som pode distorcer." leva à **Proteção
contra estouro**.

Numa entrada, e na saída em uso quando ela toca o Som original ou está com a
**Proteção contra estouro** desligada, a faixa mostra **Chegou ao máximo**
assim que o som chega ao máximo (0 dBFS), que é quando ele distorce: "O som
está distorcendo; abaixe o volume". A marca fica até você clicar nela. Com
a proteção ligada, como as saídas Bluetooth sempre têm, ela não aparece: o
limitador do BigSound segura o som abaixo do máximo.

Numa entrada que um programa grava, uma linha embaixo do volume diz o que
o nível significa, com as palavras do medidor de Falar: "Sem som" até
−60 dBFS, "Baixo" até −42 dBFS, "Bom nível" até −6 dBFS, "Quase alto
demais" até −3 dBFS e, acima disso, "Alto demais". O nível que ela lê cai devagar
depois de cada pico, para a palavra não mudar entre uma sílaba e outra. No
mudo, ou quando ninguém mais grava, a linha some.

**Saídas de som** lista as saídas na ordem do sistema; Configurar mostra
uma delas sozinha, como a página dela:

- O botão de rádio, ou o nome, põe uma saída em uso sem tirá-la do lugar.
- **Testar o som**, na faixa da saída em uso, "Toca um som curto, em
  volume moderado": um segundo de 440 Hz a −20 dBFS, que passa pelo
  processamento e pelo volume da saída. Depois a faixa pergunta **Você
  ouviu o som?**, com **Sim** e **Não**. **Não** diz o motivo que a janela
  vê, com o botão que resolve (a mesma lista do primeiro cartão de
  Ouvir); se ela não vê nenhum, diz que o computador está tocando naquela
  saída e em que volume, e pede para conferir se a TV, a caixa ou o fone
  está ligado e com o volume aberto, com **Tentar outro aparelho**,
  que abre **Escolher outro** em Ouvir.
- **Mais configurações** abre, primeiro, em todo aparelho que não seja
  Bluetooth, **Nome**: escreva como quer chamar o aparelho e aperte `Enter`. Todo programa passa a mostrar esse nome
  depois que o serviço de som reinicia, o que a janela pergunta antes de
  fazer; **Nome original** volta ao nome do aparelho. Depois vem **Volume de
  cada lado** (num aparelho de dois canais) ou **Volume de cada caixa** (num de mais canais, como um
  5.1); um aparelho de um canal só não tem essa parte. Ligada, ela dá um
  volume a cada canal do perfil atual, e numa saída cada canal tem
  **Testar**: um som de um segundo só naquele canal, que passa pelo
  processamento. Numa entrada de mais de dois canais ela se chama
  **Volume de cada canal**. Depois vêm o conector, **Sincronizar com a
  imagem**, que atrasa ou adianta o som de −500 a 500 ms, e, no HDMI ou
  S/PDIF, os formatos que o aparelho decodifica. Embaixo, só para ler, o
  **Formato em uso**, em que o PipeWire abriu o aparelho, como "2 canais,
  48 kHz, S32LE"; um aparelho que ninguém usa fica suspenso e mostra
  "nenhum, nada tocando". Microfones tem a mesma linha.
- Na saída em uso, a menos que seja um alto-falante embutido ou uma tela,
  **Mais configurações** tem também **Ajustar à minha audição**, descrito
  abaixo.
- Uma saída que o BigSound não reconhece pergunta "Caixa de som ou fone?".
- Tocar em vários lugares fica em Escolher outro, em
  [Ouvir](#ouvir).

**Ajustar à minha audição** abre uma página que acerta o som da saída em uso
para cada ouvido. Antes de um teste ela diz o que o teste faz, e **Começar o
teste** o abre. Com o fone na cabeça, você primeiro muda o volume até um bipe
nos dois ouvidos ficar baixo, mas fácil de ouvir, e depois não mexe mais no
volume. Bipes de três pulsos curtos então sobem num ouvido e depois no outro,
em seis tons (1, 2, 4 e 8 kHz, depois 500 e 250 Hz); aperte **Ouvi**, ou a
barra de espaço, assim que ouvir um. Cada tom é achado duas vezes: o bipe
sobe de 5 em 5 dB até você apertar, desce 10 dB e sobe de novo de 2 em 2 dB,
e quando as duas respostas diferem uma terceira decide. O primeiro ouvido
repete o tom de 1 kHz no fim, para conferir. Os bipes tocam de −80 a
−20 dBFS, e nada fica guardado antes de **Usar este ajuste**.

As seis faixas de cada ouvido seguem então como cada tom se compara com o que
um ouvido normal ouve ali e com o outro ouvido, nas inclinações do NAL-R, uma
regra com que se ajustam aparelhos auditivos: o ouvido que ouve menos um tom
recebe mais dele, e dois ouvidos que ouvem como um ouvido normal não recebem
nada. Um tom que um ouvido não ouviu, ou cujas respostas diferiram, aparece
pelo nome, e dá para testar só aquele tom de novo. Os dois ouvidos descem
juntos para nada tocar mais alto do que o fone tocava antes, e enquanto o
ajuste sobe alguma faixa, o limitador segura os picos 1 dB abaixo do máximo.

A página tem então um interruptor que toca o ajuste ou o guarda sem tocar;
**Comparar**, que alterna o som com e sem o ajuste no mesmo volume
percebido; e um gráfico por ouvido, em que tocar num ponto o sobe ou desce
1 dB por toque, dentro de ±20 dB, e **Voltar ao valor do teste** desfaz isso.
**Testar este som de novo**, **Fazer o teste todo de novo** e **Remover o
ajuste** vêm por último.

Durante o teste a saída toca sem os efeitos do BigSound e sem a correção do
fone, para cada bipe chegar a um ouvido só, como o fone o toca. Mudar o volume
pausa o teste e põe de volta o volume do teste; mudar a saída em uso ou o
conector o interrompe, porque os níveis já não se comparam. O resultado fica
guardado para aquela saída e conector. Isto não é um exame médico: o teste
equilibra o que cada ouvido escuta com este fone e não mede a audição.

Nenhuma correção toca no Som original nem com o processamento desligado.

**Microfones**, em **Ajustar cada microfone…** no Escolher outro de Falar, lista as entradas com os mesmos
controles:

- Um fone Bluetooth que toca música tem o microfone desligado para a música
  tocar melhor; ele aparece embaixo das entradas, como "Microfone do …",
  com **Usar este microfone**, que põe o fone no modo de conversa.
- O ⌄ de cada microfone cuida do volume para a sua voz e dos filtros só
  daquele microfone; está em
  [Os filtros do microfone](#os-filtros-do-microfone).
- **O som que toca, para gravação** tem uma faixa por saída. O volume e o
  mudo dela valem só para quem grava aquela saída, e a faixa diz quem grava
  agora. Quem grava uma saída recebe o som antes do BigSound: com o
  processamento ligado, a faixa diz "sem as melhorias do BigSound", menos na
  saída em uso que toca o Som original.

**Placas a conferir** aparece acima da lista, em Saídas de som e em
Microfones, quando
o perfil de uma placa é o motivo de ela não dar som ali, ou de dar som pior
do que poderia; com a lista vazia também. Cada linha diz a placa e a causa,
e **Ligar** ou **Usar** troca a placa para o perfil que resolve. A troca
vale na hora e pode ser desfeita em [Dispositivos](#dispositivos); a linha
some quando o PipeWire mostra o perfil novo. As causas e a escolha do
perfil estão em [Diagnóstico](troubleshooting.md#sem-som-numa-saída-ou-entrada).

O nível do som só é medido nas faixas da página à vista, numa saída que
toca ou numa entrada que algum programa grava. Com a janela escondida ou
minimizada, ou em outra página, nada é medido.

## Dispositivos

![Página Dispositivos: os cartões de TV ou monitor, Áudio interno, Fone Bluetooth com o codec e a chave do microfone e Conectar um fone Bluetooth](../../../assets/screenshots/devices-light.png)

Quem chega por **Não achou seu aparelho?**, no fim da lista de **Escolher
outro** de Ouvir ou de Falar, vê no alto, acima dos cartões, **Procurando um
microfone?** ou **Procurando onde o som sai?**. Quando um cartão tem um modo
que daria o aparelho, o aviso diz o cartão e o modo ("Em “Fone Bluetooth”,
escolha “Ouvir e falar” em Modo deste aparelho.") e o foco vai para o modo
desse cartão. Sem nenhum, ele diz para conectar ou ligar o aparelho, e o foco
vai para **Conectar um fone Bluetooth…**. O leitor de tela lê o aviso na
chegada, e o aviso some quando você sai de Dispositivos.

Dispositivos mostra um cartão para cada placa de som e cada fone ou caixa
Bluetooth, em duas colunas, ou numa só com a janela abaixo de 840 px. O
item da barra lateral conta os cartões: "3 conectados", "1 conectado" ou
"Nenhum conectado".

Cada cartão tem o ícone, o nome e, embaixo, o modelo: o chip de uma placa
interna ("Realtek ALC257"), o nome de um Bluetooth ("WH-1000XM4") ou, numa
saída de vídeo, a tela e o conector ("AVR-X1700H · HDMI / DisplayPort").
**Modo deste aparelho** decide quais saídas e entradas a placa
oferece. Os modos aparecem pelo uso, com o nome técnico embaixo na
lista: primeiro **Desligado**, depois os modos com microfone, depois os que
só tocam e, por último, **Canais separados (avançado)**. Num Bluetooth,
**Ouvir e falar** e **Só para ouvir**. Nas outras placas, o nome diz o que a
saída toca e o que a entrada grava: **Som e microfone**, ou **Fone e
microfone** num microfone USB, webcam ou headset, cuja saída é a do fone;
**Só som, sem microfone**; **Só microfone, nada toca**; **Caixas 5.1** e **Caixas
7.1**; **Saída digital estéreo** e **Surround 5.1 para receiver**; numa
saída de vídeo, **Estéreo** e **Surround 5.1**, e **Estéreo, saída 2** na
segunda saída da placa. Um modo sem nome conhecido mostra o nome técnico. Os
modos digitais que o sistema inventa para microfones USB, webcams e
headsets, que não têm conector digital, não aparecem. Um modo que a placa
não pode usar agora aparece apagado na lista, com "(indisponível)", e não
pode ser escolhido.

- Num Bluetooth, uma linha embaixo do modo diz o que ele custa: "Som
  melhor; o microfone do fone fica desligado" em Só para ouvir, e "Para chamadas; o som perde
  qualidade" em Ouvir e falar.
- Quando o modo em uso não tem microfone e nenhum outro aparelho tem, o
  cartão avisa "Este modo não tem microfone: sua voz não chega às
  chamadas." e oferece o modo com microfone ("Usar Som e microfone"). Só
  um cartão avisa, e uma placa com fio vem antes do fone Bluetooth, cujo
  microfone piora a música.
- Se o modo em uso ficou indisponível, o cartão avisa: "Este modo não está
  disponível agora. Ligue a TV ou o receiver e confira o cabo HDMI." Num
  Bluetooth o aviso manda conectar o fone de novo, e nas outras placas
  conferir o cabo; nos dois casos, ou escolher outro modo.
- Numa TV ou monitor com saída, **Formatos do aparelho e teste das
  caixas, em Saídas de som** abre Mais configurações daquela saída.
- Num Bluetooth, **Qualidade do som sem fio (codec)** escolhe entre os codecs que o fone
  aceita no modo em uso, cada um com o que faz embaixo do nome ("Padrão:
  funciona com todos os fones", "Voz em chamadas, boa"); o Opus, que só
  funciona entre dois computadores com PipeWire, não aparece, e **Ligar o
  microfone do fone sozinho** (`bluetooth.autoswitch-to-headset-profile`,
  do WirePlumber) passa o fone
  para Ouvir e falar "Quando um programa pedir". A chave é uma só: com
  mais de um fone Bluetooth, cada cartão a mostra e a linha diz "em todos
  os fones Bluetooth". Sem um fone Bluetooth com microfone conectado, ela
  não aparece.

O último cartão, **Conectar um fone Bluetooth…**, "Abre o Bluetooth do
sistema": o das configurações do BigDesktop, nele, e nos outros o módulo
Bluetooth do Plasma, o Blueman ou o painel do GNOME, o primeiro que estiver
instalado. Sem nenhum deles, o cartão não aparece.

Sem placa de som e sem Bluetooth, a página mostra **Nenhum dispositivo de
som**, "O computador não encontrou placa de som, caixa nem fone. Conecte
caixas, fones ou um fone Bluetooth.", com o mesmo botão do Bluetooth.

Embaixo dos cartões, **Todas as saídas em mono**
(`node.features.audio.mono`, do WirePlumber) faz os dois lados tocarem o
mesmo som, útil para quem ouve de um ouvido só.

## Os filtros do microfone

O filtro de microfone limpa a voz antes que qualquer programa a grave. Ele
aparece em dois lugares: em [Falar](#falar), com os filtros que o microfone
em uso toca, e no ⌄ de cada microfone, em Microfones, com o volume para a
sua voz, **Ouvir o microfone** e os filtros só daquele microfone. Os
ajustes ficam em `~/.config/biglinux-microphone`, os mesmos que o applet
da bandeja e o `biglinux-microphone-cli` mudam.

### O ⌄ de cada microfone

Depois do conector, o ⌄ de um microfone tem:

- **Ajustar o volume automaticamente**, ligado desde o início: enquanto um
  programa grava, o volume segue a voz mais próxima do microfone, e vozes
  mais baixas, como a de um colega em outra mesa, quase não o aumentam. Não
  é preciso medir nada antes. Se você mudar o volume, ele espera 3 s e volta
  a se ajustar à sua voz. Se você baixar o botão de ganho do próprio
  microfone, ele reconhece a sua voz e compensa depois de alguns segundos de
  fala, em geral em até meio minuto. Desligado, "O volume fica onde você deixar".
  Um microfone num modo pro-audio começa com ele desligado. Quem fala tão
  alto e tão perto quanto você é tomado por você: para isso, use **Só a
  minha voz**.
- **Manter o volume entre dois limites**, para quem quer restringi-lo: o
  volume fica entre **Volume mínimo (%)** e **Volume máximo (%)**, de 0 a
  300 %. Ao ligar, os limites começam 20 pontos abaixo e acima do volume
  atual; **Aplicar limites de volume** grava os que você mudar. O
  **Nivelar** vem antes, porque outro volume desfaria o que ele faz:
  com ele ligado, um limite acima de 100 % vale 100 %, e um microfone sem
  controle de volume próprio fica em 100 % seja qual for o limite. Só o
  microfone em uso é seguido: num outro, a linha diz "enquanto está em
  uso".
- **Volume para sua voz**, que diz se o volume já foi ajustado para a sua
  voz, com **Ajustar volume**. Com o volume automático ligado, medir é
  opcional: só faz o volume começar no ponto certo. Com o microfone no
  mudo, o botão fica indisponível.
- **Ouvir o microfone**, que toca o microfone 2 s depois na saída em uso,
  para você ouvir como ele soa. Use fones de ouvido: nas caixas, o som
  volta para o microfone. Ele para quando você o desliga, quando o
  microfone sai ou quando a janela fecha; se parar sozinho, a linha diz
  por quê ("Parou: …").
- **Filtros deste microfone**: **Filtro de ruído**, **Qualidade** (Leve,
  Alta qualidade ou, onde roda, Máxima, no processador ou na placa de vídeo), **Intensidade**, **Só a minha voz**, que pergunta e grava
  a voz como em [Falar](#só-a-minha-voz), e **Mais filtros**, com o
  **Igualar voz alta e baixa** e o **Equalizador** com
  **Ajustar o equalizador**. O microfone segue os filtros de todos os
  microfones até você mudar um filtro aqui: a mudança dá a ele filtros
  próprios, que partem dos de todos, e Falar passa a mudar os dele. A linha diz qual vale ("Segue os filtros de todos os microfones"
  ou "Configurações próprias deste microfone"), e **Voltar ao padrão** faz o
  microfone seguir os de todos de novo. Uma nota diz quando o microfone
  grava de outro jeito: "Os filtros rodam depois do cancelamento de eco",
  "Grava sem filtros" ou a falha que o deixou sem filtros. Num microfone
  que os filtros não alcançam, como um num modo pro-audio, a linha diz
  "Os filtros do BigSound não chegam a este microfone".

### Ajustar volume

**Ajustar volume** mede a sua voz e acerta o volume daquele microfone.
Clique em **Começar** e continue falando, na altura e na distância de
sempre, até a barra encher. O primeiro quarto acerta o volume, depois de
ouvir pelo menos 3 segundos de voz; o resto aprende o timbre da sua voz, até
somar 20 segundos de fala. Durante a
medição o microfone toca só o filtro de ruído, em Alta qualidade e 100 %, e
o detector de voz dele silencia todo o resto, mesmo onde os filtros do
microfone estão desligados, para que só a sua voz acerte o volume.
**Nivelar**, o equalizador e os outros filtros mudam o som depois dele, por
isso ficam desligados até o microfone voltar aos seus ajustes no fim. O volume nunca sobe enquanto a sua voz já aparece alta, e
termina com os momentos mais altos da sua voz em "Bom nível" no medidor.
Num microfone que os filtros do BigSound não alcançam, o diálogo avisa
enquanto ouve, e outros sons também podem mexer no volume. Aparece então
"Seu microfone está ajustado", com
**Pronto** e **Ajustar de novo**. Se a medição não ouviu uma voz, ou ouviu
menos de 3 segundos dela em 20 segundos, o BigSound tenta devolver o volume
ao que era e aparece "Não foi possível ajustar o microfone", com o motivo e
**Tentar de novo**. **Cancelar**, ou fechar o diálogo, interrompe a medição e
tenta devolver o volume e os ajustes de antes. Com o volume já ajustado, o
botão passa a ser **Terminar agora**: ele, ou fechar o diálogo, mantém o
volume e não salva o timbre.

É pelo timbre que [o volume automático](#o--de-cada-microfone) separa a sua
voz de outra quando você abaixa o próprio microfone. São 18 números para
cada microfone: a força média da sua voz do tom mais grave ao mais agudo:
nenhuma gravação, e nada do que você diz. O BigSound guarda esses números,
junto com o que o **Tom automático** aprendeu, em
`~/.local/state/biglinux-microphone/voice-curves.json` (dentro de
`$XDG_STATE_HOME`, onde ela estiver definida), que só a sua conta de usuário
pode ler. O arquivo fica neste computador e não é enviado para nenhum
lugar. Sem o **Ajustar volume**, o volume automático, cuja chave também mostra
o arquivo, aprende o mesmo resumo
com a voz mais próxima enquanto um programa grava, seja de quem for. Depois
de **Ajustar volume**, só uma fala parecida com a sua o refina. Para esquecer, apague o arquivo enquanto nenhum
programa grava.

## O applet da bandeja

O applet **BigSound**, na bandeja do Plasma, deixa os botões do dia a dia a um
clique. Um clique do meio no ícone liga ou desliga o filtro do microfone sem
abrir o applet, e o ícone continua na bandeja com tudo desligado. O botão de configurações no topo do applet abre esta janela,
onde estão todos os outros ajustes.

- **Filtro do microfone**: a chave principal do filtro.
- **Remover ruído do que você ouve**: cada som que toca agora, com o seu botão,
  como em **Programas**: duas abas de um navegador são dois sons, numerados
  quando o navegador não diz o nome deles. O botão vale até o som terminar.
  **Sempre no** programa limpa os sons dele daqui em diante, também nas
  próximas vezes: desmarque para parar. Desligar um som não desliga os
  próximos. Os programas escolhidos antes que não tocam nada também aparecem,
  para esquecer. Só as vozes são mantidas, então use em chamadas, aulas e
  vídeos, não em músicas ou jogos.
