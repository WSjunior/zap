# 0002: Backend em Rust sobre a whatsapp-rust, num workspace de crates

Data: 13/12/2026. Situação: aceita. Substitui em parte o 0001 (página web e transporte).

## Contexto

O backend do zap é Go com o whatsmeow: o `zap serve` grava o histórico em SQLite em
claro, publica a API numa porta TCP local (com cookie, `web.segredo` e a página em
`internal/web/pagina`) e no socket Unix, e roda uma instância por conta (pessoal e
agentes). O cliente nativo em Rust com GPUI (0001) fala com essa API. O pedido é
trocar o backend por Rust sobre a whatsapp-rust, aproveitando o que o ZapFast (MIT)
já resolveu, com fronteira clara entre o nosso código e o motor de terceiros, sem
perder nenhuma rota, comando, tabela, evento ou regra do sistema atual, e com os
bancos cifrados.

## Alternativas

1. Manter o Go com o whatsmeow e só cifrar o banco.
2. Adotar o ZapFast inteiro, com a interface egui dele.
3. Backend próprio em Rust sobre a whatsapp-rust, num workspace de crates em camadas,
   com o motor isolado atrás de uma trait nossa e o cliente GPUI que já existe.
4. Como a 3, mas com a whatsapp-rust 0.8.0 do crates.io em vez de um commit do git.

## Decisão

Alternativa 3. O ZapFast entra como referência de solução (sessão, cifra, eventos),
não como dependência nem interface. A 0.8.0 do crates.io (alternativa 4) não tem a
correção do erro 400 no envio para grupo (issues #2233 e #2247).

| Tema | Decisão |
|---|---|
| Motor | `whatsapp-rust` por git, fixada num commit do `main` posterior à 0.8.0 (`79fdb00`), com as features `sqlite-storage`, `tokio-transport`, `tokio-runtime`, `tokio-native`, `ureq-client` e `ring` (sem um provedor de criptografia o transporte e o cliente de mídia falham com `MissingCryptoProvider`). Sem `voip`. |
| `vendor/` | Só recebe cópia de crate do motor quando precisarmos alterá-lo; entra pelo `[patch]` do `Cargo.toml` raiz e fica em `exclude` do workspace (regra em `vendor/README.md`). |
| Banco do motor | `whatsapp-rust-sqlite-storage` (Diesel), aberto por `SqliteDatabase::open(url, config)` com `with_connection_init` aplicando `PRAGMA key` e uma leitura de conferência; o `zap-motor` usa também o `diesel` direto para o `sql_query`. |
| Histórico | rusqlite 0.43 com `bundled-sqlcipher-vendored-openssl` (preso na 0.43 porque o Diesel do motor exige `libsqlite3-sys` 0.40), com o mesmo esquema v12 de hoje. |
| Chave | 32 bytes aleatórios em hexa em `$XDG_CONFIG_HOME/zap/chave` (ou `~/.config/zap/chave`), arquivo 0600 e pasta 0700, criada na primeira abertura; uma chave para as duas contas. |
| Mídia | Continua em claro na pasta de dados: a cifra pedida é a do banco. |
| API | Só no socket Unix (`zap.sock`, 0600), HTTP/1.1. Saem a porta 47430, o `web.segredo`, o cookie, `/entrar`, `/entrada`, a CSP e a página web. |
| Eventos | `ChannelEventHandler::unbounded()` (o `new()` tem fila de 256 e descarta o mais novo), nunca os callbacks do `Bot`. Mensagens são gravadas só pelo hook de durabilidade, uma transação por lote, antes do ACK; o `Event::Messages` que chega depois com os mesmos itens não grava de novo. |
| Contas | Um processo por conta, como hoje (`zap serve` e `zap serve --conta agentes`). |
| Sessões | Não migram entre bibliotecas: as duas contas pareiam de novo por código, a conta dos agentes primeiro. |
| Ligações | Fora desta entrega. |

### Crates

O repositório vira um workspace Cargo virtual na raiz (`crates/*`, `vendor/*` fora),
com versões, lints e perfis centralizados e a toolchain fixada em `rust-toolchain.toml`.

| Crate | Camada | Conteúdo | Pode depender de |
|---|---|---|---|
| `zap-api` | 0 | DTOs de todas as rotas, nomes e payloads dos eventos SSE, códigos e corpo de erro | serde, serde_json |
| `zap-motor-contrato` | 0 | trait `Motor`, enum `EventoMotor`, erros do motor; usa os tipos de mensagem e JID do motor | waproto, wacore-binary |
| `zap-regras` | 1 | destino, contas e automação, mídia, regras do tray, agenda, autorização do Hermes | zap-api, waproto, jiff, unicode |
| `zap-historico` | 2 | abertura com chave, conversão do banco em claro, migrações v1–v12, consultas | zap-api, zap-regras, waproto, rusqlite, jiff |
| `zap-servico` | 2 | gravação de eventos, ações, mídia e fotos, agenda, automação, envios dos agentes, Hermes, ligações (estado e ponte de áudio), servidor HTTP/SSE/WebSocket no socket | zap-api, zap-motor-contrato, zap-regras, zap-historico, zap-sock, zap-audio (sem o dispositivo), waproto, wacore-binary, tokio, axum, ureq, image |
| `zap-sock` | 2 | cliente HTTP e SSE pelo socket Unix | zap-api |
| `zap-motor` | 2 | implementação de `Motor` com a whatsapp-rust; conversão de eventos; sessão cifrada; pareamento | zap-motor-contrato, whatsapp-rust e crates dela (whatsapp-rust-sqlite-storage, diesel, rusqlite), tokio, ureq |
| `zap-motor-falso` | 2 | motor falso dos testes do serviço (apoio a teste, só em `[dev-dependencies]`) | zap-motor-contrato, waproto, wacore-binary, tokio |
| `zap-audio` | 2 | áudio das ligações: quadros, conversão de taxa e, com a feature `dispositivo`, o microfone e o alto-falante | zap-motor-contrato, rubato, cpal |
| `zap-tray` | 2 | ícone (StatusNotifierItem), contador, notificações D-Bus, abrir o cliente | zap-api, zap-sock, zap-historico, zap-regras, tokio, ksni, zbus, image |
| `zap` | 3 | CLI e `serve`: liga o `zap-servico` ao `zap-motor` | todos abaixo |
| `zap-cliente` | 3 | interface GPUI | zap-api, zap-sock, gpui, gstreamer, qrcode |

Invariantes:

- `whatsapp-rust` só aparece na árvore de `zap-motor` e de `zap`.
- `zap-servico` não depende de `zap-motor`; nos testes, usa o motor falso do `zap-motor-falso`, que
  só entra em `[dev-dependencies]`.
- `zap-cliente` não depende de `zap-servico`, `zap-historico` nem `zap-motor`.
- Nenhuma aresta normal sobe de camada.

## Consequências

- O motor fica atrás da trait `Motor`: atualizar a whatsapp-rust (que muda de API a cada
  versão menor) mexe só no `zap-motor` e vira uma tarefa com teste do adaptador.
- Histórico e sessão ficam cifrados com SQLCipher; o banco em claro de hoje é convertido
  uma vez pelo `serve`, e o histórico já cifrado não abre no Go.
- A página web e a porta TCP deixam de existir: a API passa a valer só no socket Unix,
  cuja permissão 0600 é a autenticação, e as telas que só a página tinha entram no
  cliente GPUI. O cliente troca o transporte TCP com cookie pelo socket (0001).
- O formato JSON de cada rota e evento continua o do Go; o plugin do
  Hermes não muda de contrato. As rotinas de RPG e o plugin moram no repositório do Hermes: aqui
  fica só o genérico, como as mensagens agendadas.
- As duas contas precisam parear de novo. Durante a convivência o Go continua compilando
  e rodando até a retirada.
- Ligações continuam fora, agora por decisão de escopo, não por limite da biblioteca.
