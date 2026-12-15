//! Corpos de pedido sem fixture: o literal segue os nomes de campo que os handlers das rotas
//! leem.

use serde_json::json;

use zap_api::{
    ConfigGrupo, ConfiguracaoAgente, CorpoApagar, CorpoAprovacao, CorpoAssumir, CorpoBloquear,
    CorpoConcluir, CorpoContatos, CorpoConversa, CorpoCriarGrupo, CorpoDescricaoGrupo, CorpoEditar,
    CorpoEncaminhar, CorpoEnquete, CorpoEnviarAgente, CorpoEnviarTexto, CorpoIniciar,
    CorpoInteracao, CorpoMembros, CorpoNomeGrupo, CorpoPerfil, CorpoPrivacidade, CorpoReagir,
    CorpoSilenciar, CorpoSim, CorpoTemporarias, CorpoVotar, DefinirAnonimo, Erro, Foco,
};

use crate::apoio::{fixture, ida_e_volta_literal};

#[test]
fn corpos_das_acoes_sobre_a_conversa() {
    ida_e_volta_literal::<CorpoEnviarTexto>(
        r#"{"texto":"oi @5511","citaId":"A1","mencoes":["5511@s.whatsapp.net"]}"#,
    );
    ida_e_volta_literal::<CorpoSim>(r#"{"sim":true}"#);
    ida_e_volta_literal::<CorpoSilenciar>(r#"{"ate":-1}"#);
    ida_e_volta_literal::<CorpoTemporarias>(r#"{"segundos":86400}"#);
    ida_e_volta_literal::<CorpoContatos>(r#"{"contatos":["5511@s.whatsapp.net"]}"#);
    ida_e_volta_literal::<CorpoEnquete>(
        r#"{"pergunta":"Qual?","opcoes":["a","b"],"multipla":true}"#,
    );
    ida_e_volta_literal::<Foco>(r#"{"conversa":"5511@s.whatsapp.net","focada":false}"#);
}

#[test]
fn corpos_das_acoes_sobre_a_mensagem() {
    ida_e_volta_literal::<CorpoReagir>(r#"{"emoji":"👍"}"#);
    ida_e_volta_literal::<CorpoEditar>(r#"{"texto":"corrigido"}"#);
    ida_e_volta_literal::<CorpoApagar>(r#"{"paraMim":true}"#);
    ida_e_volta_literal::<CorpoEncaminhar>(r#"{"destinos":["1@g.us","5511@s.whatsapp.net"]}"#);
    ida_e_volta_literal::<CorpoVotar>(r#"{"opcoes":["Livro A"]}"#);
    ida_e_volta_literal::<CorpoInteracao>(r#"{"opcao":"op1"}"#);
}

#[test]
fn corpos_de_grupo_perfil_e_privacidade() {
    ida_e_volta_literal::<CorpoMembros>(
        r#"{"acao":"adicionar","membros":["5511@s.whatsapp.net"]}"#,
    );
    ida_e_volta_literal::<CorpoNomeGrupo>(r#"{"nome":"Grupo"}"#);
    ida_e_volta_literal::<CorpoDescricaoGrupo>(r#"{"descricao":"Sobre o grupo"}"#);
    ida_e_volta_literal::<CorpoCriarGrupo>(r#"{"nome":"Novo","membros":["5511@s.whatsapp.net"]}"#);
    ida_e_volta_literal::<ConfigGrupo>(
        r#"{"soAdminsEnviam":true,"soAdminsEditam":null,"aprovacao":false}"#,
    );
    ida_e_volta_literal::<CorpoBloquear>(r#"{"jid":"5511@s.whatsapp.net","bloquear":true}"#);
    ida_e_volta_literal::<CorpoPerfil>(r#"{"nome":"Conta","recado":null}"#);
    ida_e_volta_literal::<CorpoPrivacidade>(r#"{"nome":"vistoPorUltimo","valor":"contacts"}"#);
}

#[test]
fn corpos_das_rotas_do_socket() {
    ida_e_volta_literal::<CorpoConversa>(r#"{"conversa":"5511@s.whatsapp.net"}"#);
    ida_e_volta_literal::<DefinirAnonimo>(r#"{"ligado":true}"#);
}

/// `POST /anonimo` responde "informe ligado" quando o campo falta: sem ele, `ligado` fica
/// sem valor.
#[test]
fn corpos_anonimo_sem_ligado_fica_sem_valor() {
    let corpo: DefinirAnonimo = serde_json::from_str("{}").expect("corpo vazio é válido");
    assert_eq!(corpo.ligado, None);
}

#[test]
fn corpos_da_ponte_de_agente() {
    ida_e_volta_literal::<CorpoAssumir>(r#"{"seq":18,"gateway":"gw-1"}"#);
    ida_e_volta_literal::<CorpoConcluir>(
        r#"{"seq":18,"gateway":"gw-1","estado":"falha","erro":"motivo"}"#,
    );
    ida_e_volta_literal::<CorpoIniciar>(r#"{"gateway":"gw-1","nome":"Hermes"}"#);
    ida_e_volta_literal::<Erro>(r#"{"erro":"gateway caiu"}"#);
    ida_e_volta_literal::<CorpoEnviarAgente>(
        r#"{"chave":"k1","para":"5511@s.whatsapp.net","texto":"resposta"}"#,
    );
}

/// O `POST /conta` recusa campo fora da configuração: o tipo da conta não muda por ele.
#[test]
fn configuracao_do_agente_recusa_campo_desconhecido() {
    let erro = serde_json::from_str::<ConfiguracaoAgente>(
        r#"{"tipo":"comum","dono":"5511999990002@s.whatsapp.net"}"#,
    );
    assert!(erro.is_err(), "o tipo da conta foi aceito no corpo");
}

/// `POST /agente/aprovacoes` embute o `MenuAprovacao` no mesmo objeto da chave.
#[test]
fn corpos_aprovacao_do_agente_traz_o_menu_no_mesmo_nivel() {
    let menu = &fixture("sock-pedido-envio-aprovacao.json")["menu"];
    let corpo = json!({
        "chave": "k2",
        "para": "5511999990002@s.whatsapp.net",
        "texto": "Aprovar?",
        "titulo": menu["titulo"],
        "botao": menu["botao"],
        "opcoes": menu["opcoes"],
    });
    ida_e_volta_literal::<CorpoAprovacao>(&corpo.to_string());
}

/// O corpo da interação recusa campo desconhecido.
#[test]
fn corpos_interacao_recusa_campo_desconhecido() {
    let erro = serde_json::from_str::<CorpoInteracao>(r#"{"opcao":"op1","extra":1}"#);
    assert!(erro.is_err(), "campo desconhecido foi aceito");
}
