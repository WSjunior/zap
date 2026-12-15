# 0004: Ligações de voz, com a voz do agente do lado dele da ponte

Data: 15/12/2026. Situação: aceita.

## Contexto

A whatsapp-rust do `vendor/` traz a pilha de chamadas inteira (sinalização, motor de
áudio, transporte pelos relays), atrás da feature `voip`. O áudio entra e sai em PCM de
16 kHz, em quadros de 60 ms. O zap descarta os eventos de chamada.

Os pedidos são dois:

- **Conta pessoal:** atender e fazer chamadas de voz 1:1.
- **Conta de agente:** o agente atende quem pode falar com ele e liga para o dono, falando
  por uma voz em tempo real. Com o Hermes, é a voz do Codex (GPT-Live no login do ChatGPT).

No Hermes, essa voz conversa por WebRTC. O servidor só troca a oferta SDP pela sessão com
a credencial. Quem segura o áudio é o app desktop dele: os pedidos da voz chegam por um
canal de dados e viram turnos do agente.

## Alternativas

1. A voz do lado do zap: o zap faz a conexão WebRTC com o modelo de voz e manda ao agente
   só os pedidos em texto.
2. A voz do lado do agente: o zap repassa o áudio da chamada pela ponte da conta de
   agente, e o agente (no Hermes, o plugin) faz a conexão com o modelo de voz.
3. Aposentar o agente e deixar só a voz, sem ferramentas nem memória.

## Decisão

Alternativa 2.

- **O zap atende e faz a chamada.** Ele repassa o PCM pela ponte e grava o registro da
  chamada e a transcrição que o agente devolve.
- **A ponte não sabe qual voz nem qual fornecedor fala.** O zap continua genérico. A
  credencial e a troca da sessão de voz ficam no agente, e os pedidos feitos por voz viram
  turnos normais dele, com ferramentas e aprovações.
- **Na conta pessoal, o áudio fica no `zap serve`.** Ele usa o microfone e o alto-falante
  da máquina; a janela e a bandeja só controlam a chamada.
- **Quem fala com o agente:** atende o dono e os remetentes autorizados do `conta.toml`,
  sem lista nova. Por conta própria, o agente liga só para o dono.
- **Uma chamada por conta de cada vez.** A segunda é recusada como ocupado.

## Consequências

- **O agente segura uma conexão WebRTC fora do app desktop dele.** No Hermes, o plugin
  precisa de uma pilha WebRTC em Python e de um teste com a sessão de voz trocada por
  dublê.
- **A ponte ganha um fluxo de áudio nos dois sentidos, que não pode atrasar.** O zap toca
  silêncio quando falta quadro do agente e descarta o que chega atrasado, para não acumular
  atraso na chamada.
- **A troca de fornecedor de voz não mexe no zap.** Outro agente também pode usar a ponte
  com a voz que quiser.
- **Vídeo, chamada em grupo e link de chamada ficam fora.** A pilha da biblioteca cobre
  esses casos, então dá para acrescentar depois sem mudar a ponte de áudio.
