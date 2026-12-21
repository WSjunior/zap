//! Respostas e corpos das rotas do socket, das rotas `/api/*` e da ponte de agente.

use serde_json::json;

use zap_api::{
    Agendamento, Armazenamento, Bloqueados, ConfiguracaoAgente, ConfirmacaoMenu, Entrada,
    EntradaAgente, Erro, EstadoAutomacao, EstadoConexao, Falhas, FotoPerfilSalva, GrupoCriado,
    GruposComunidade, HistoricoMensagens, InfoContato, InfoGrupo, Interacao, LinkConvite,
    ListaAgendamentos, ListaBusca, ListaCanais, ListaContatos, ListaConversas, ListaMensagens,
    ListaRecibos, ListaStatus, Marcadas, MensagemUI, ModoAnonimo, PaginaMensagens, PedidoEnvio,
    Perfil, PreviaConvite, Privacidade, RespostaEnvio, RespostaInteracao, RespostaOk,
    ResumoConversa, ResumoEnvios, SoJid, StatusConexao,
};

use crate::apoio;

// Mensagens.
ida_e_volta!(mensagens_mensagem_ui_enviada: MensagemUI = "api-mensagem-enviada.json");
ida_e_volta!(mensagens_mensagem_ui_midia_enviada: MensagemUI = "api-midia-enviada.json");
ida_e_volta!(mensagens_mensagem_ui_enquete: MensagemUI = "api-enquete.json");
ida_e_volta!(mensagens_mensagem_ui_do_historico: MensagemUI = "historico-mensagem.json");
ida_e_volta!(mensagens_lista_da_conversa_direta: ListaMensagens = "api-mensagens.json");
ida_e_volta!(mensagens_com_flags_de_midia_e_todos: ListaMensagens = "api-mensagens-flags.json");
ida_e_volta!(mensagens_lista_do_grupo: ListaMensagens = "api-mensagens-grupo.json");
ida_e_volta!(mensagens_lista_de_cartoes_de_contato: ListaMensagens = "api-contatos-enviados.json");
ida_e_volta!(mensagens_pagina_de_favoritas: PaginaMensagens = "api-favoritas.json");
ida_e_volta!(mensagens_pagina_de_midias: PaginaMensagens = "api-midias.json");
ida_e_volta!(mensagens_busca_geral: ListaBusca = "api-busca.json");
ida_e_volta!(mensagens_busca_na_conversa: ListaBusca = "api-busca-conversa.json");
ida_e_volta!(mensagens_recibos: ListaRecibos = "api-recibos.json");
ida_e_volta!(mensagens_interacao: Interacao = "api-interacao.json");
ida_e_volta!(mensagens_interacao_nula: Option<Interacao> = "api-interacao-nula.json");
ida_e_volta!(mensagens_resposta_da_interacao: RespostaInteracao = "api-interacao-resposta.json");

// Conversas e contatos.
ida_e_volta!(conversas_resumo: ResumoConversa = "api-conversa.json");
ida_e_volta!(conversas_resumo_de_grupo_que_saiu: ResumoConversa = "api-conversa-saiu.json");
ida_e_volta!(conversas_lista: ListaConversas = "api-conversas.json");
ida_e_volta!(conversas_lista_arquivadas: ListaConversas = "api-conversas-arquivadas.json");
ida_e_volta!(conversas_canais: ListaCanais = "api-canais.json");
ida_e_volta!(conversas_grupos_da_comunidade: GruposComunidade = "api-comunidade.json");
ida_e_volta!(conversas_lista_do_historico: Vec<ResumoConversa> = "historico-conversas.json");
ida_e_volta!(conversas_info_contato: InfoContato = "api-contato.json");
ida_e_volta!(conversas_status: ListaStatus = "api-status.json");
ida_e_volta!(conversas_bloqueados: Bloqueados = "api-bloqueados.json");
ida_e_volta!(conversas_numero_no_whatsapp: SoJid = "api-numero.json");
ida_e_volta!(contatos_da_api: ListaContatos = "api-contatos.json");
ida_e_volta!(contatos_da_api_conta_agentes: ListaContatos = "api-contatos-agentes.json");

// Grupos e convites.
ida_e_volta!(grupos_info: InfoGrupo = "api-grupo.json");
ida_e_volta!(grupos_criado: GrupoCriado = "api-grupo-criado.json");
ida_e_volta!(grupos_falhas_dos_membros: Falhas = "api-membros.json");
ida_e_volta!(grupos_previa_do_convite: PreviaConvite = "api-convite-previa.json");
ida_e_volta!(grupos_entrada_por_convite: Entrada = "api-convite-entrada.json");
ida_e_volta!(grupos_link_do_convite: LinkConvite = "api-convite-link.json");

// Conta: estado, perfil, privacidade, armazenamento.
ida_e_volta!(conta_estado: EstadoConexao = "api-estado.json");
ida_e_volta!(conta_status_do_socket: StatusConexao = "sock-status.json");
ida_e_volta!(conta_modo_anonimo: ModoAnonimo = "sock-anonimo.json");
ida_e_volta!(conta_modo_anonimo_definido: ModoAnonimo = "sock-anonimo-definir.json");
ida_e_volta!(conta_perfil: Perfil = "api-perfil.json");
ida_e_volta!(conta_privacidade: Privacidade = "api-privacidade.json");
ida_e_volta!(conta_armazenamento: Armazenamento = "api-armazenamento.json");
ida_e_volta!(conta_marcar_todas: Marcadas = "api-marcar-todas.json");
ida_e_volta!(conta_foto_de_perfil_salva: FotoPerfilSalva = "perfil-foto.json");

// Envio pelo socket.
ida_e_volta!(envio_pedido_de_texto: PedidoEnvio = "sock-pedido-envio-texto.json");
ida_e_volta!(envio_pedido_de_aviso: PedidoEnvio = "sock-pedido-envio-aviso.json");
ida_e_volta!(envio_pedido_de_enquete: PedidoEnvio = "sock-pedido-envio-enquete.json");
ida_e_volta!(envio_pedido_de_midia: PedidoEnvio = "sock-pedido-envio-midia.json");
ida_e_volta!(envio_pedido_de_aprovacao: PedidoEnvio = "sock-pedido-envio-aprovacao.json");
ida_e_volta!(envio_resposta: RespostaEnvio = "sock-enviar.json");
ida_e_volta!(envio_resumo: ResumoEnvios = "sock-estatisticas.json");

// Automação e agentes.
ida_e_volta!(automacao_estado_do_socket: EstadoAutomacao = "sock-automacao.json");

// Agenda.
ida_e_volta!(agenda_lista: ListaAgendamentos = "api-agendamentos.json");
ida_e_volta!(agenda_salvo: Agendamento = "api-agendamento-salvo.json");

// Ponte de agente.
ida_e_volta!(agente_configuracao: ConfiguracaoAgente = "agente-configuracao.json");
ida_e_volta!(agente_pendentes: Vec<EntradaAgente> = "agente-pendentes.json");
ida_e_volta!(agente_pendentes_do_grupo: Vec<EntradaAgente> = "agente-pendentes-grupo.json");
ida_e_volta!(agente_confirmacao_da_aprovacao: ConfirmacaoMenu = "agente-aprovacao-confirmacao.json");
ida_e_volta!(agente_aprovacao_enviada: RespostaEnvio = "agente-aprovacao-enviada.json");
ida_e_volta!(agente_arquivo_enviado: RespostaEnvio = "agente-arquivo.json");
ida_e_volta!(agente_enviado: RespostaEnvio = "agente-enviar.json");
ida_e_volta!(agente_enviado_de_novo: RespostaEnvio = "agente-enviar-repetido.json");

// Histórico (`zap historico`).
ida_e_volta!(historico_de_mensagens: HistoricoMensagens = "historico-mensagens.json");

// `{ok}` e `{erro}`.
ida_e_volta!(ok_da_api: RespostaOk = "api-ok.json");
ida_e_volta!(ok_do_socket_lida: RespostaOk = "sock-lida.json");
ida_e_volta!(ok_do_socket_automacao: RespostaOk = "sock-automacao-salvar.json");
ida_e_volta!(ok_do_agente: RespostaOk = "agente-ok.json");
ida_e_volta!(erro_acao: Erro = "api-erro-acao.json");
ida_e_volta!(erro_agenda_indisponivel: Erro = "api-erro-agenda-indisponivel.json");
ida_e_volta!(erro_conversa_nao_encontrada: Erro = "api-erro-conversa-nao-encontrada.json");
ida_e_volta!(erro_interacao_encerrada: Erro = "api-erro-interacao-encerrada.json");
ida_e_volta!(erro_limite_de_fixadas: Erro = "api-erro-limite-fixadas.json");
ida_e_volta!(erro_pedido_invalido: Erro = "api-erro-pedido-invalido.json");
ida_e_volta!(erro_so_minhas: Erro = "api-erro-so-minhas.json");
ida_e_volta!(erro_temporizador: Erro = "api-erro-temporizador.json");
ida_e_volta!(erro_pedido_de_envio_invalido: Erro = "sock-erro-pedido-envio-invalido.json");
ida_e_volta!(erro_conflito_do_agente: Erro = "agente-erro-conflito.json");
ida_e_volta!(erro_destino_do_agente: Erro = "agente-erro-destino.json");
ida_e_volta!(erro_pedido_invalido_do_agente: Erro = "agente-erro-pedido-invalido.json");

/// Correção de contrato 1: a fixture do `GET /contatos` traz `JID`, `Nome` e `Numero` em
/// maiúsculas; o tipo lê essa forma e escreve em minúsculas. O grupo de tamanho conhecido traz os
/// `participantes`, e os outros itens saem sem o campo.
#[test]
fn contatos_do_socket_go_saem_em_minusculas() {
    let volta = apoio::volta_de::<ListaContatos>(
        &apoio::texto_da_fixture("sock-contatos.json"),
        "sock-contatos.json",
    );
    let esperado = json!({
        "contatos": [
            {"jid": "120363000000000099@newsletter", "nome": "Canal de Notícias Fictício", "numero": ""},
            {"jid": "120363000000000012@g.us", "nome": "Trilhas Fictícias", "numero": ""},
            {"jid": "120363000000000011@g.us", "nome": "Avisos da Comunidade", "numero": ""},
            {"jid": "5511999990011@s.whatsapp.net", "nome": "Ana Fictícia", "numero": "5511999990011"},
            {"jid": "5511999990013@s.whatsapp.net", "nome": "Carla Teste", "numero": "5511999990013"},
            {"jid": "120363000000000010@g.us", "nome": "Comunidade Fictícia", "numero": ""},
            {"jid": "120363000000000013@g.us", "nome": "Grupo de Corrida Fictício", "numero": "", "participantes": 7}
        ]
    });
    assert_eq!(volta, esperado);
}
