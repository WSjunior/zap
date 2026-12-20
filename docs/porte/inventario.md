# Inventário das rotas, dos eventos e dos comandos

O que cada conta atende no socket `zap.sock`, os eventos SSE, os comandos da CLI e as tarefas
periódicas do serviço, com o tratador ou os testes que cobrem cada item.

Dois testes conferem as tabelas de rotas contra o código, nos dois sentidos:
`rota_tabela_bate_com_o_inventario` (`crates/zap-servico/src/servidor/rotas/mod.rs`) compara a
seção "Rotas do socket" com a tabela `ROTAS`, e `agente_tabela_bate_com_o_inventario`
(`crates/zap-servico/src/agente/mod.rs`) compara a seção "Rotas da ponte de agente" com a
`ROTAS_AGENTE`. Rota nova entra aqui junto com a tabela.

## Rotas do socket

Valem em toda conta conectada, na ordem da tabela `ROTAS`. O tratador fica em
`crates/zap-servico/src/servidor/rotas/`. As duas rotas `/perfil/foto` só respondem na conta de
agente; nas outras, 404.

| Rota | Tratador |
|---|---|
| `GET /api/estado` | `conta::estado` |
| `POST /api/desconectar` | `conta::desconectar` |
| `GET /api/conversas` | `conversas::conversas` |
| `GET /api/conversas/{jid}` | `conversas::resumo` |
| `GET /api/conversas/{jid}/mensagens` | `conversas::mensagens` |
| `POST /api/conversas/{jid}/mensagens` | `acoes::enviar` |
| `GET /api/conversas/{jid}/foto` | `midia::foto` |
| `POST /api/conversas/{jid}/midia` | `midia::enviar` |
| `POST /api/conversas/{jid}/lida` | `acoes::lida` |
| `POST /api/conversas/{jid}/nao-lida` | `acoes::nao_lida` |
| `POST /api/conversas/{jid}/abrir` | `acoes::abrir` |
| `POST /api/conversas/{jid}/arquivar` | `acoes::arquivar` |
| `POST /api/conversas/{jid}/fixar` | `acoes::fixar` |
| `POST /api/conversas/{jid}/digitando` | `acoes::digitando` |
| `POST /api/conversas/{jid}/silenciar` | `acoes::silenciar` |
| `GET /api/conversas/{jid}/mensagens/{id}/midia` | `midia::midia` |
| `GET /api/conversas/{jid}/mensagens/{id}/miniatura` | `midia::miniatura` |
| `GET /api/conversas/{jid}/mensagens/{id}/previa` | `midia::previa` |
| `GET /api/conversas/{jid}/mensagens/{id}/interacao` | `acoes::interacao` |
| `POST /api/conversas/{jid}/mensagens/{id}/interacao` | `acoes::decidir` |
| `POST /api/conversas/{jid}/mensagens/{id}/reagir` | `acoes::reagir` |
| `POST /api/conversas/{jid}/mensagens/{id}/editar` | `acoes::editar` |
| `POST /api/conversas/{jid}/mensagens/{id}/apagar` | `acoes::apagar` |
| `POST /api/conversas/{jid}/mensagens/{id}/encaminhar` | `acoes::encaminhar` |
| `GET /api/conversas/{jid}/grupo` | `grupos::grupo` |
| `POST /api/conversas/{jid}/membros` | `grupos::membros` |
| `POST /api/conversas/{jid}/contatos` | `acoes::enviar_contatos` |
| `POST /api/conversas/{jid}/grupo/nome` | `grupos::renomear` |
| `POST /api/conversas/{jid}/grupo/descricao` | `grupos::descrever` |
| `POST /api/conversas/{jid}/grupo/foto` | `midia::foto_do_grupo` |
| `POST /api/conversas/{jid}/grupo/foto/remover` | `midia::remover_foto_do_grupo` |
| `POST /api/conversas/{jid}/sair` | `grupos::sair` |
| `POST /api/grupos` | `grupos::criar` |
| `GET /api/convites` | `grupos::previa_convite` |
| `POST /api/convites/entrar` | `grupos::entrar_por_link` |
| `GET /api/busca` | `conversas::buscar` |
| `GET /api/comunidades/{jid}` | `conversas::comunidade` |
| `GET /api/conversas/{jid}/midias` | `conversas::midias` |
| `GET /api/conversas/{jid}/contato` | `conta::contato` |
| `POST /api/marcar-todas` | `acoes::marcar_todas` |
| `POST /api/conversas/{jid}/mensagens/{id}/favoritar` | `acoes::favoritar_mensagem` |
| `GET /api/favoritas` | `conversas::favoritas` |
| `POST /api/conversas/{jid}/favorita` | `acoes::favorita` |
| `POST /api/conversas/{jid}/limpar` | `acoes::limpar` |
| `POST /api/conversas/{jid}/anteriores` | `acoes::anteriores` |
| `POST /api/conversas/{jid}/apagar` | `acoes::apagar_conversa` |
| `POST /api/conversas/{jid}/temporarias` | `acoes::temporarias` |
| `GET /api/conversas/{jid}/convite` | `grupos::convite` |
| `GET /api/bloqueados` | `conta::bloqueados` |
| `POST /api/bloqueados` | `conta::bloquear` |
| `POST /api/anonimo` | `conta::anonimo` |
| `GET /api/numero` | `conta::numero` |
| `GET /api/perfil` | `conta::perfil` |
| `POST /api/perfil` | `conta::definir_perfil` |
| `POST /api/perfil/foto` | `midia::foto_do_perfil` |
| `GET /api/privacidade` | `conta::privacidade` |
| `POST /api/privacidade` | `conta::definir_privacidade` |
| `POST /api/conversas/{jid}/grupo/config` | `grupos::configurar` |
| `GET /api/conversas/{jid}/mensagens/{id}/recibos` | `conversas::recibos` |
| `GET /api/status` | `conversas::status` |
| `GET /api/canais` | `conversas::canais` |
| `GET /api/agendamentos` | `conta::agendamentos` |
| `POST /api/agendamentos` | `conta::salvar_agendamento` |
| `POST /api/agendamentos/{id}/apagar` | `conta::apagar_agendamento` |
| `POST /api/agendamentos/{id}/enviar` | `conta::enviar_agendamento` |
| `GET /api/armazenamento` | `conta::armazenamento` |
| `POST /api/armazenamento/limpar-midia` | `conta::limpar_midia` |
| `POST /api/conversas/{jid}/enquete` | `acoes::enquete` |
| `POST /api/conversas/{jid}/mensagens/{id}/votar` | `acoes::votar` |
| `POST /api/foco` | `conversas::foco` |
| `GET /api/contatos` | `conversas::contatos` |
| `GET /api/eventos` | `conversas::eventos` |
| `POST /enviar` | `socket::enviar` |
| `GET /estatisticas` | `socket::estatisticas` |
| `GET /contatos` | `socket::contatos` |
| `GET /status` | `socket::status` |
| `GET /eventos` | `socket::eventos` |
| `POST /lida` | `socket::lida` |
| `GET /anonimo` | `socket::anonimo` |
| `POST /anonimo` | `socket::definir_anonimo` |
| `POST /abrir` | `socket::abrir` |
| `GET /automacao` | `socket::automacao` |
| `POST /automacao` | `socket::salvar_automacao` |
| `GET /perfil/foto` | `socket::foto_do_perfil` |
| `PUT /perfil/foto` | `socket::trocar_foto_do_perfil` |

## Rotas da ponte de agente

Só no socket de uma conta de agente (marcada no `conta.toml` dela), na ordem da tabela
`ROTAS_AGENTE`. O tratador fica em `crates/zap-servico/src/agente/`.

| Rota | Tratador |
|---|---|
| `GET /agente/configuracao` | `fila::configuracao` |
| `GET /agente/pendentes` | `fila::pendentes` |
| `POST /agente/assumir` | `fila::assumir` |
| `POST /agente/concluir` | `fila::concluir` |
| `POST /agente/iniciar` | `fila::iniciar` |
| `POST /agente/estado` | `fila::estado` |
| `POST /agente/enviar` | `envio::enviar` |
| `GET /agente/aprovacoes` | `envio::confirmar_aprovacao` |
| `POST /agente/aprovacoes` | `envio::enviar_aprovacao` |
| `GET /agente/midia` | `midia::midia` |
| `POST /agente/arquivo` | `midia::arquivo` |
| `POST /agente/ligar` | `chamada::ligar` |
| `POST /agente/chamadas/transcricao` | `chamada::transcricao` |
| `GET /conta` | `conta::consultar` |
| `POST /conta` | `conta::gravar` |

Fora da tabela, porque não é pedido e resposta: o WebSocket `GET /agente/chamada` (ponte de áudio
das ligações), em `chamada::conectar`, montado por `Servidor::com_agente` quando o `Agente` tem as
chamadas.

## Rotas das chamadas

Em toda conta conectada, nas tabelas `ROTAS_CHAMADAS` e `ROTAS_DE_PESSOA`; o `/chamadas/ligar` e o
`/chamadas/camera` só nas contas de pessoa (a de agente liga pelo `/agente/ligar` e não tem vídeo). O
tratador fica em `crates/zap-servico/src/chamadas/rotas.rs`.

Fora da tabela, porque não é pedido e resposta: o WebSocket `GET /chamadas/video` (o vídeo já
comprimido entre a janela e o motor, só nas contas de pessoa), em
`crates/zap-servico/src/chamadas/video.rs`.

| Rota | Tratador |
|---|---|
| `POST /chamadas/atender` | `rotas::atender` |
| `POST /chamadas/recusar` | `rotas::recusar` |
| `POST /chamadas/desligar` | `rotas::desligar` |
| `POST /chamadas/mudo` | `rotas::mudo` |
| `GET /chamadas/transcricao` | `rotas::transcricao` |
| `POST /chamadas/ligar` | `rotas::ligar` |
| `POST /chamadas/camera` | `rotas::camera` |

## Comportamentos do socket e da ponte

| Item | Testes |
|---|---|
| socket `zap.sock` com permissão 0600, trava da instância (`zap.lock`) e remoção do socket órfão | `socket_atende_pelo_zap_sock_com_permissao_e_trava` (zap-servico/tests/servico/socket.rs) |
| rotas `/agente/*` e `/conta` só na conta de agente; a agenda só na conta de pessoa | `conta_de_pessoa_tem_a_agenda_e_nao_tem_a_ponte` (zap/src/servico.rs); `conta_marcada_como_agente_tem_a_ponte_e_nao_tem_a_agenda` (zap/src/servico.rs) |
| ponte de áudio das ligações: um agente por vez, entrada só do dono e dos autorizados, PCM nos dois sentidos, fim e queda do WebSocket, `/agente/ligar` e transcrição | `ponte_chamada_*` (zap-servico/tests/servico/ponte_chamada.rs) |
| rotas `/perfil/foto` só na conta de agente | `socket_perfil_somente_com_a_foto_dos_agentes` (zap-servico/tests/servico/rotas/socket.rs) |
| `GET /eventos` e `GET /api/eventos` entregam o mesmo fluxo SSE | `sse_eventos_e_abrir` (zap-servico/tests/servico/sse.rs) |
| cliente do socket: espera de 200 ms, repete só a conexão, prazo do envio + 15 s | `espera_tenta_a_cada_200_ms_ate_o_teto` (zap-sock/src/transporte.rs); `prazo_do_envio_e_o_do_go` (zap-sock/src/cliente.rs); `pedido_sai_uma_vez_quando_o_servico_sobe_durante_a_espera` (zap-sock/src/transporte.rs) |
| envio por chave: a reserva "incerto" impede o reenvio depois de perder a confirmação | `socket_envio_com_chave_incerto_nao_repete` (zap-servico/tests/servico/rotas/socket.rs); `ponte_nao_repete_resposta_apos_perder_confirmacao` (zap-servico/tests/servico/agente/api.rs); `falha_que_nao_saiu_nao_conta_como_incerta_nem_repete` (zap-servico/tests/servico/agente/api.rs) |
| resposta do agente só ao pedido assumido pelo mesmo processo (`X-Zap-Gateway` e `X-Zap-Seq`) | `concluir_so_pelo_gateway_que_assumiu_e_com_estado_valido` (zap-servico/tests/servico/agente/fila.rs); `resposta_no_grupo_so_ao_pedido_assumido_e_enquanto_o_grupo_vale` (zap-servico/tests/servico/agente/grupo.rs) |
| sem sessão, a conta atende só o estado, os eventos e os pedidos de QR code e de código, e o `POST /api/desconectar` responde 409; as outras rotas respondem 412 | `estado_traz_a_conexao_em_andamento` (zap-servico/src/servidor/rotas/conexao.rs); `desconectar_pela_api_volta_a_conta_para_a_conexao_e_mantem_o_historico` (zap/src/servico.rs); `envio_sem_conta_responde_que_nao_saiu` (zap-servico/src/servidor/rotas/conexao.rs); `codigo_vai_com_o_telefone_so_em_digitos` (zap-servico/src/servidor/rotas/conexao.rs) |

## Eventos SSE

A serialização fica no `zap-api` e a publicação no `zap-servico`.

| Evento | Testes |
|---|---|
| `mensagem` | `eventos_mensagem` (zap-api/tests/serializacao/eventos.rs); `publica_mensagem_e_conversa` (zap-servico/tests/servico/captura.rs) |
| `conversa` | `eventos_conversa` (zap-api/tests/serializacao/eventos.rs); `publica_mensagem_e_conversa` (zap-servico/tests/servico/captura.rs) |
| `recibo` | `eventos_recibo` (zap-api/tests/serializacao/eventos.rs); `recibo_avanca_estado` (zap-servico/tests/servico/captura.rs) |
| `presenca` | `eventos_presenca` (zap-api/tests/serializacao/eventos.rs); `presenca_so_publica` (zap-servico/tests/servico/captura.rs) |
| `recarregar` | `eventos_recarregar` (zap-api/tests/serializacao/eventos.rs) |
| `antigas` | `eventos_antigas` (zap-api/tests/serializacao/eventos.rs) |
| `automacao` | `eventos_automacao_e_politica_sem_payload` (zap-api/tests/serializacao/eventos.rs); `salvar_automacao_publica_e_recusa_lista_invalida` (zap-servico/tests/servico/automacao.rs) |
| `politica` | `eventos_automacao_e_politica_sem_payload` (zap-api/tests/serializacao/eventos.rs) |
| `anonimo` | `eventos_anonimo` (zap-api/tests/serializacao/eventos.rs); `modo_anonimo_nao_fica_online` (zap-servico/tests/servico/acoes/conversa.rs) |
| `abrir` | `eventos_abrir` (zap-api/tests/serializacao/eventos.rs); `sse_eventos_e_abrir` (zap-servico/tests/servico/sse.rs) |
| `foco` | `eventos_foco` (zap-api/tests/serializacao/eventos.rs); `foco_aplica_o_ultimo_valor_em_ordem` (zap-servico/src/servidor/foco.rs) |
| `chamada` | `eventos_chamada` (zap-api/tests/serializacao/eventos.rs); `estado_chamada_atendida_encerra_com_a_duracao_desde_a_conexao` (zap-servico/tests/servico/chamadas.rs) |
| `pareamento` | `mudanca_chega_a_quem_escuta_e_encerrar_fecha_o_fluxo` (zap-servico/src/servidor/rotas/conexao.rs) |
| nome desconhecido | `eventos_nome_desconhecido_e_recusado` (zap-api/tests/serializacao/eventos.rs) |
| transporte: `: conectado`, `: ping` a cada 25 s, fila de 256 por assinante, cabeçalhos | `sse_ida_e_volta` (zap-servico/tests/servico/sse.rs); `sse_ping_a_cada_25_segundos` (zap-servico/tests/servico/sse.rs); `sse_assinante_lento_e_desligado` (zap-servico/tests/servico/sse.rs); `assinante_lento_e_descartado_sem_bloquear` (zap-servico/src/eventos.rs) |
| contagem das janelas abertas e o aviso quando a última fecha | `sse_ultima_aba_fechada_avisa` (zap-servico/tests/servico/sse.rs) |
| leitura no cliente (o tray reconecta a cada 5 s) | `escuta_entrega_os_eventos_e_reconecta_a_cada_5_s` (zap-sock/src/escuta.rs); `evento_desconhecido_nao_derruba_a_escuta` (zap-sock/src/escuta.rs) |

## Comandos da CLI

O texto de cada comando e das opções fica no `zap help` (`crates/zap/src/ajuda.rs`).

| Comando | Testes |
|---|---|
| despacho: sem comando ou com comando desconhecido sai com 2, falha do comando sai com 1 | `sem_comando_mostra_a_ajuda_na_saida_de_erro_com_codigo_2` (zap/src/cli.rs); `comando_desconhecido_sai_com_2` (zap/src/cli.rs); `falha_do_comando_sai_com_erro_e_codigo_1` (zap/src/cli.rs); `flag_invalida_sai_com_2_nos_comandos_exit_on_error_e_1_nos_outros` (zap/src/cli.rs) |
| pasta de dados (`$XDG_DATA_HOME/zap`, uma pasta por conta) e chave do histórico | `pasta_dados_usa_xdg_data_home` (zap/src/pastas.rs); `pasta_dados_ignora_xdg_relativo` (zap/src/pastas.rs); `conta_dos_agentes_tem_pasta_propria_e_nome_invalido_falha` (zap/src/pastas.rs); `chave_fica_na_pasta_de_configuracao_xdg` (zap/src/pastas.rs) |
| `zap help` | `help_vai_para_a_saida_padrao_com_codigo_0` (zap/src/cli.rs); `ajuda_do_comando_sai_com_0` (zap/src/cli.rs) |
| `zap serve` | `serve_sobe_responde_pelo_socket_e_encerra_no_sinal` (zap/src/servico.rs); `conta_sem_sessao_conecta_pelo_socket_e_volta_a_esperar_se_o_celular_desconecta` (zap/src/servico.rs); `serve_converte_o_banco_em_claro_antes_de_abrir_o_motor` (zap/src/servico.rs) |
| `zap pair` | `exige_o_telefone` (zap/src/pareamento.rs); `confirmado_espera_os_lotes_do_historico` (zap/src/pareamento.rs); `recusado_no_celular_falha_com_o_motivo` (zap/src/pareamento.rs) |
| `zap send` | `send_pessoal_resolve_o_destino_no_historico_e_cita_o_nome` (zap/src/envio.rs); `send_pela_conta_dos_agentes_aceita_numero_sem_contato` (zap/src/envio.rs); `send_pessoal_recusa_arquivo` (zap/src/envio.rs) |
| `--espera` (duração como `30s`, `1m30s`) | `aceita_as_duracoes_do_go` (zap/src/duracao.rs) |
| `zap avisar` | `avisar_vai_ao_dono_pela_conta_de_agente_unica` (zap/src/envio.rs); `avisar_com_duas_contas_de_agente_exige_a_conta` (zap/src/envio.rs); `avisar_com_arquivo_manda_o_tipo_pela_extensao_e_legenda_opcional` (zap/src/envio.rs) |
| `zap agentes status` | `agentes_status_imprime_o_json_com_o_escape_do_go` (zap/src/envio.rs); `agentes_explica_o_uso_e_aponta_o_configurar_para_zap_contas` (zap/src/envio.rs) |
| `zap contas` | `listar_mostra_a_situacao_de_cada_conta` (zap/src/contas.rs); `listar_marca_as_contas_de_agente` (zap/src/contas.rs) |
| `zap contas adicionar` | `adicionar_cria_a_proxima_conta_e_liga_o_servico_dela` (zap/src/contas.rs); `adicionar_conta_de_agente_grava_a_marca_antes_de_ligar_o_servico` (zap/src/contas.rs) |
| `zap contas agente` | `agente_marca_a_conta_e_reinicia_o_servico_so_ao_marcar` (zap/src/contas.rs); `agente_sem_opcoes_mostra_a_politica` (zap/src/contas.rs); `agente_desmarcar_apaga_a_marca_e_reinicia` (zap/src/contas.rs) |
| `zap contas remover` | `remover_desliga_o_servico_e_apaga_a_pasta` (zap/src/contas.rs); `conta_conectada_ou_sem_resposta_so_sai_com_forcar` (zap/src/contas.rs) |
| `zap tray` e `zap abrir` | `cliente_nativo_ao_lado_do_zap_ou_no_path` (zap/src/janela.rs) |
| `zap historico` | `historico_le_sem_servico_e_exige_a_conta` (zap/src/historico.rs); `historico_filtra_conversas_e_mensagens` (zap/src/historico.rs) |
| `zap sql` | `varios_comandos_devolvem_a_tabela_do_ultimo` (zap/src/sql.rs); `tsv_e_limite_com_o_aviso_de_corte` (zap/src/sql.rs); `le_a_conta_escolhida_em_modo_leitura` (zap/src/sql.rs) |

## Tarefas periódicas do serviço

| Tarefa | Testes |
|---|---|
| agenda: olha a cada 20 s, atraso máximo de 6 h, nova tentativa em 5 min | `executar_olha_a_agenda_a_cada_20_segundos` (zap-servico/tests/servico/agenda.rs); `agendador_atraso_e_falha` (zap-servico/tests/servico/agenda.rs) |
| automação: conciliação a cada 30 s ou por evento | `executar_concilia_a_cada_30_segundos_e_a_cada_evento` (zap-servico/tests/servico/automacao.rs); `rajada_de_eventos_vira_uma_conciliacao_so` (zap-servico/tests/servico/automacao.rs) |
| ressincronização do app state (uma vez por versão da marca) | `ressincroniza_uma_vez` (zap-servico/tests/servico/estado.rs); `ressincroniza_de_novo_quando_a_marca_e_de_versao_anterior` (zap-servico/tests/servico/estado.rs) |
| limpeza do cache de mídia (2 GB, o menos usado sai primeiro) | `midia_limite_do_cache` (zap-servico/tests/servico/midia.rs); `limpeza_poupa_o_usado_no_ultimo_minuto` (zap-servico/src/midia/cache.rs) |
| foco da janela publicado ao serviço, o último valor vale | `foco_aplica_o_ultimo_valor_em_ordem` (zap-servico/src/servidor/foco.rs) |
