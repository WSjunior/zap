# Fixtures do `zap-api`

JSON das respostas e dos pedidos da API, com dados fictícios. É o contrato dos tipos do `zap-api`:
cada tipo tem um teste de serialização contra estes arquivos, nos dois sentidos. Os arquivos são
fixos e não há gerador: mudança de contrato se faz editando o arquivo junto com o tipo e o teste.

- O corpo é o que a rota escreve, indentado, com a ordem das chaves da resposta. Horários em
  segundos Unix a partir de 7/12/2026 12:00 em São Paulo; os horários em texto saem em RFC 3339
  com o fuso de São Paulo, como no serviço.
- Dados fictícios: números `5511999990xxx`, grupos `120363000000000xxx@g.us`, LIDs `9900000000xx@lid`.
  O grupo autorizado, o dono da conta de agente e o bot de interação são
  `120363000000000077@g.us`, `5511999990002@s.whatsapp.net` e `5511999990003@s.whatsapp.net`.
- O agente só lê do grupo o pedido dos últimos 5 minutos no relógio real, então o `em` do pedido de
  `agente-pendentes-grupo.json` é um horário fixo (`Base + 1300`), não o da hora em que o pedido
  foi gravado.
- As fixtures `api-mensagens-flags.json` e `api-conversa-saiu.json` vêm de um banco com o estado
  depois das outras rotas `/api/*`, porque essas rotas mudam o banco.
- Ficam de fora as respostas binárias (foto, mídia e miniatura da conversa, `GET /agente/midia`,
  `GET /perfil/foto`).

## Rotas `/api/*`

| Arquivo | Origem | Status | Conteúdo |
|---|---|---|---|
| `api-agendamento-salvo.json` | POST /api/agendamentos | 200 | `Agendamento` salvo, com `proxima` calculada |
| `api-agendamentos.json` | GET /api/agendamentos | 200 | `{agendamentos: [Agendamento]}` (único e semanal, nas duas contas) |
| `api-armazenamento.json` | GET /api/armazenamento | 200 | `{midia, fotos, banco, sessao}` |
| `api-bloqueados.json` | GET /api/bloqueados | 200 | `{jids}` |
| `api-busca-conversa.json` | GET /api/busca?q=&conversa= | 200 | `{mensagens: [ResultadoBusca]}` dentro da conversa |
| `api-busca.json` | GET /api/busca?q= | 200 | `{mensagens: [ResultadoBusca]}` |
| `api-canais.json` | GET /api/canais | 200 | `{conversas: [ResumoConversa]}` |
| `api-comunidade.json` | GET /api/comunidades/{jid} | 200 | `{grupos: [ResumoConversa]}` |
| `api-contato.json` | GET /api/conversas/{jid}/contato | 200 | `InfoContato` |
| `api-contatos-agentes.json` | GET /api/contatos?q=&conta=agentes | 200 | a mesma forma, lida do socket dos agentes |
| `api-contatos-enviados.json` | POST /api/conversas/{jid}/contatos | 200 | `{mensagens: [MensagemUI]}` (cartões de contato) |
| `api-contatos.json` | GET /api/contatos?q= | 200 | `{contatos: [{jid, nome, numero}]}` |
| `api-conversa.json` | GET /api/conversas/{jid} | 200 | `ResumoConversa` |
| `api-conversa-saiu.json` | GET /api/conversas/{jid} | 200 | `ResumoConversa` de grupo de que a conta saiu (`saiu`) |
| `api-conversas-arquivadas.json` | GET /api/conversas?arquivadas=1 | 200 | a mesma forma, só as arquivadas |
| `api-conversas.json` | GET /api/conversas | 200 | `{conversas: [ResumoConversa], arquivadas}` |
| `api-convite-entrada.json` | POST /api/convites/entrar | 200 | `Entrada` |
| `api-convite-link.json` | GET /api/conversas/{jid}/convite | 200 | `{link}` |
| `api-convite-previa.json` | GET /api/convites?link= | 200 | `PreviaConvite` |
| `api-enquete.json` | POST /api/conversas/{jid}/enquete | 200 | `MensagemUI` da enquete |
| `api-erro-acao.json` | POST /api/conversas/{jid}/mensagens/{id}/reagir | 502 | erro genérico de uma ação que falhou |
| `api-erro-agenda-indisponivel.json` | POST /api/agendamentos | 503 | agenda desligada |
| `api-erro-conversa-nao-encontrada.json` | GET /api/conversas/{jid} | 404 | erro `{erro}` |
| `api-erro-interacao-encerrada.json` | POST /api/conversas/{jid}/mensagens/{id}/interacao | 409 | erro `{erro}` |
| `api-erro-limite-fixadas.json` | POST /api/conversas/{jid}/fixar | 409 | erro de limite de conversas fixadas |
| `api-erro-pedido-invalido.json` | POST /api/conversas/{jid}/silenciar | 400 | corpo JSON inválido |
| `api-erro-so-minhas.json` | POST /api/conversas/{jid}/mensagens/{id}/editar | 403 | erro de ação permitida só nas mensagens desta conta |
| `api-erro-temporizador.json` | POST /api/conversas/{jid}/temporarias | 400 | erro de temporizador inválido |
| `api-estado.json` | GET /api/estado | 200 | estado da conexão: `{conectado, eu, anonimo}` |
| `api-favoritas.json` | GET /api/favoritas | 200 | `{mensagens: [MensagemUI], total}` |
| `api-grupo-criado.json` | POST /api/grupos | 200 | `GrupoCriado` |
| `api-grupo.json` | GET /api/conversas/{jid}/grupo | 200 | `InfoGrupo` com participantes |
| `api-interacao-nula.json` | GET /api/conversas/{jid}/mensagens/{id}/interacao | 200 | `null` (sem interação) |
| `api-interacao-resposta.json` | POST /api/conversas/{jid}/mensagens/{id}/interacao | 200 | `{estado, mensagem}` |
| `api-interacao.json` | GET /api/conversas/{jid}/mensagens/{id}/interacao | 200 | `Interacao` |
| `api-marcar-todas.json` | POST /api/marcar-todas | 200 | `{n}` |
| `api-membros.json` | POST /api/conversas/{jid}/membros | 200 | `{falhas: [FalhaMembro]}` |
| `api-mensagem-enviada.json` | POST /api/conversas/{jid}/mensagens | 200 | `MensagemUI` devolvida pelo envio de texto |
| `api-mensagens-flags.json` | GET /api/conversas/{jid}/mensagens | 200 | `{mensagens: [MensagemUI]}` com vídeo em GIF de visualização única, vídeo redondo, figurinha animada e `mencionaTodos` |
| `api-mensagens-grupo.json` | GET /api/conversas/{jid}/mensagens?limite=10 | 200 | `{mensagens: [MensagemUI]}` do grupo (menção, enquete com votos, remetente @lid, reação) |
| `api-mensagens.json` | GET /api/conversas/{jid}/mensagens | 200 | `{mensagens: [MensagemUI]}` da conversa direta (citação, reação, imagem, editada, apagada, favorita, documento, voz) |
| `api-midia-enviada.json` | POST /api/conversas/{jid}/midia | 200 | `MensagemUI` devolvida pelo envio de mídia |
| `api-midias.json` | GET /api/conversas/{jid}/midias?categoria=midia | 200 | `{mensagens: [MensagemUI], total}` |
| `api-numero.json` | GET /api/numero?n= | 200 | `{jid}` |
| `api-ok.json` | POST /api/conversas/{jid}/lida (e todas as ações que respondem `{ok}`) | 200 | `{ok: true}` |
| `api-perfil.json` | GET /api/perfil | 200 | `Perfil` |
| `api-privacidade.json` | GET /api/privacidade | 200 | `Privacidade` |
| `api-recibos.json` | GET /api/conversas/{jid}/mensagens/{id}/recibos | 200 | `{recibos: [Recibo]}` |
| `api-status.json` | GET /api/status | 200 | `{contatos: [StatusContato]}` |

## Socket Unix

| Arquivo | Origem | Status | Conteúdo |
|---|---|---|---|
| `sock-anonimo-definir.json` | POST /anonimo | 200 | `{ligado}` |
| `sock-anonimo.json` | GET /anonimo | 200 | `{ligado}` |
| `sock-automacao-salvar.json` | POST /automacao | 200 | `{ok}` |
| `sock-automacao.json` | GET /automacao | 200 | `EstadoAutomacao` `{config, estado}`, com o `agente_nome` de uma conta de agente |
| `sock-contatos.json` | GET /contatos?q= | 200 | `{contatos: [Candidato]}` com as chaves sem tag (`JID`, `Nome`, `Numero`) |
| `sock-enviar.json` | POST /enviar | 200 | `RespostaEnvio` `{id, em}` (em RFC 3339 no fuso de São Paulo) |
| `sock-erro-pedido-envio-invalido.json` | POST /enviar | 400 | erro `{erro}` |
| `sock-estatisticas.json` | GET /estatisticas | 200 | `ResumoEnvios` |
| `sock-lida.json` | POST /lida | 200 | `{ok}` |
| `sock-pedido-envio-aprovacao.json` | `PedidoEnvio` montado por um agente (aprovação) | — | `PedidoEnvio` com `menu` (`MenuAprovacao`) |
| `sock-pedido-envio-aviso.json` | corpo de POST /enviar | — | `PedidoEnvio` de aviso (tipo e origem padrão omitidos) |
| `sock-pedido-envio-enquete.json` | corpo de POST /enviar | — | `PedidoEnvio` de enquete (agendamento) |
| `sock-pedido-envio-midia.json` | corpo de POST /enviar | — | `PedidoEnvio` com arquivo em base64 |
| `sock-pedido-envio-texto.json` | corpo de POST /enviar | — | `PedidoEnvio` de texto com menção |
| `sock-status.json` | GET /status | 200 | `{conectado}` |

## Eventos SSE

| Arquivo | Origem | Status | Conteúdo |
|---|---|---|---|
| `sse-abrir.json` | evento `abrir` (publicado por POST /abrir) | — | `{jid}` |
| `sse-anonimo.json` | evento `anonimo` | — | `{ligado}` |
| `sse-antigas.json` | evento `antigas` | — | `{jid}` |
| `sse-automacao.json` | evento `automacao` | — | `null` |
| `sse-conversa-todas.json` | evento `conversa` | — | `{jid: ""}` (todas) |
| `sse-conversa.json` | evento `conversa` | — | `{jid}` |
| `sse-fluxo.txt` | GET /eventos (socket) e GET /api/eventos | 200 | fluxo SSE bruto: `: conectado` e um bloco `event:`/`data:` por evento abaixo, com os cabeçalhos |
| `sse-foco.json` | evento `foco` (publicado pelo serve ao receber POST /api/foco) | — | `{conversa, focada}` |
| `sse-mensagem.json` | evento `mensagem` | — | `MensagemUI` |
| `sse-politica.json` | evento `politica` | — | `null` |
| `sse-presenca-digitando.json` | evento `presenca` | — | `{jid, autor, estado}` em grupo |
| `sse-presenca-offline.json` | evento `presenca` | — | `{jid, estado, visto}` |
| `sse-recarregar.json` | evento `recarregar` | — | `{}` |
| `sse-recibo.json` | evento `recibo` | — | `{conversa, ids, estado}` |

## Ponte de agente (`/agente/*`, socket de uma conta de agente)

| Arquivo | Origem | Status | Conteúdo |
|---|---|---|---|
| `agente-aprovacao-confirmacao.json` | GET /agente/aprovacoes?chave=&opcao= | 200 | `ConfirmacaoMenu` |
| `agente-aprovacao-enviada.json` | POST /agente/aprovacoes | 200 | `RespostaEnvio` |
| `agente-arquivo.json` | POST /agente/arquivo | 200 | `RespostaEnvio` |
| `agente-configuracao.json` | GET /agente/configuracao e GET /conta | 200 | `ConfiguracaoAgente` (`autorizados` com o dono) |
| `agente-enviar-repetido.json` | POST /agente/enviar (mesma chave) | 200 | `RespostaEnvio` da reserva já enviada |
| `agente-enviar.json` | POST /agente/enviar | 200 | `RespostaEnvio` |
| `agente-erro-conflito.json` | POST /agente/assumir | 409 | erro `{erro}` |
| `agente-erro-destino.json` | POST /agente/enviar | 403 | destino não autorizado |
| `agente-erro-pedido-invalido.json` | POST /agente/estado | 400 | erro `{erro}` |
| `agente-ok.json` | POST /agente/assumir (e concluir, iniciar, estado) | 200 | `{ok}` |
| `agente-pendentes.json` | GET /agente/pendentes | 200 | lista de entradas (`MensagemUI` mais `solicitante`, `mencaoDireta` e `aprovacao` quando houver) |
| `agente-pendentes-grupo.json` | GET /agente/pendentes?depois= | 200 | pedido por menção num grupo autorizado (`solicitante`, `mencaoDireta`) e escolha do dono no menu de aprovação (`aprovacao` com `resposta_a`); o `em` do pedido no grupo sai trocado por um fixo (veja acima) |

## Histórico (`zap historico`)

| Arquivo | Origem | Status | Conteúdo |
|---|---|---|---|
| `historico-conversas.json` | `zap historico` (sem conversa) | — | `[ResumoConversa]` |
| `historico-mensagem.json` | `zap historico --conversa --id` | — | `MensagemUI` |
| `historico-mensagens.json` | `zap historico --conversa` | — | `{mensagens, antes, fim, conta}` |

## Perfil (socket dos agentes)

| Arquivo | Origem | Status | Conteúdo |
|---|---|---|---|
| `perfil-foto.json` | PUT /perfil/foto | 200 | `{id, verificado, backup}` |
