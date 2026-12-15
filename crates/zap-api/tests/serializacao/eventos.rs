//! Eventos SSE: nome e payload de cada evento, e o fluxo bruto de `GET /eventos`.

use serde_json::Value;

use zap_api::{Evento, nome_evento};

use crate::apoio::{fixture, texto_da_fixture};

/// Lê o payload da fixture como o evento `nome` e confere nome e payload na volta.
fn evento_ida_e_volta(nome: &str, arquivo: &str) {
    let evento = Evento::ler(nome, &texto_da_fixture(arquivo))
        .unwrap_or_else(|e| panic!("{arquivo}: não lê como evento {nome}: {e}"));
    assert_eq!(evento.nome(), nome, "{arquivo}: nome do evento");
    let dados: Value =
        serde_json::from_str(&evento.dados().expect("payload serializa")).expect("payload é JSON");
    assert_eq!(
        dados,
        fixture(arquivo),
        "{arquivo}: payload difere da fixture"
    );
}

#[test]
fn eventos_mensagem() {
    evento_ida_e_volta(nome_evento::MENSAGEM, "sse-mensagem.json");
}

#[test]
fn eventos_conversa() {
    evento_ida_e_volta(nome_evento::CONVERSA, "sse-conversa.json");
    evento_ida_e_volta(nome_evento::CONVERSA, "sse-conversa-todas.json");
}

#[test]
fn eventos_recibo() {
    evento_ida_e_volta(nome_evento::RECIBO, "sse-recibo.json");
}

#[test]
fn eventos_presenca() {
    evento_ida_e_volta(nome_evento::PRESENCA, "sse-presenca-digitando.json");
    evento_ida_e_volta(nome_evento::PRESENCA, "sse-presenca-offline.json");
}

#[test]
fn eventos_recarregar() {
    evento_ida_e_volta(nome_evento::RECARREGAR, "sse-recarregar.json");
}

#[test]
fn eventos_antigas() {
    evento_ida_e_volta(nome_evento::ANTIGAS, "sse-antigas.json");
}

#[test]
fn eventos_automacao_e_politica_sem_payload() {
    evento_ida_e_volta(nome_evento::AUTOMACAO, "sse-automacao.json");
    evento_ida_e_volta(nome_evento::POLITICA, "sse-politica.json");
}

#[test]
fn eventos_anonimo() {
    evento_ida_e_volta(nome_evento::ANONIMO, "sse-anonimo.json");
}

#[test]
fn eventos_abrir() {
    evento_ida_e_volta(nome_evento::ABRIR, "sse-abrir.json");
}

#[test]
fn eventos_foco() {
    evento_ida_e_volta(nome_evento::FOCO, "sse-foco.json");
}

#[test]
fn eventos_chamada() {
    evento_ida_e_volta(nome_evento::CHAMADA, "sse-chamada.json");
}

#[test]
fn eventos_nome_desconhecido_e_recusado() {
    assert!(Evento::ler("reconectou", "{}").is_err());
}

/// Cada bloco `event:`/`data:` do fluxo gravado na fixture lê como o evento do nome e volta
/// igual; o fluxo traz os onze eventos.
#[test]
fn eventos_do_fluxo_bruto_do_go() {
    let fluxo = texto_da_fixture("sse-fluxo.txt");
    let mut nomes = Vec::new();
    for bloco in fluxo.split("\n\n") {
        let nome = bloco.lines().find_map(|l| l.strip_prefix("event: "));
        let dados = bloco.lines().find_map(|l| l.strip_prefix("data: "));
        let (Some(nome), Some(dados)) = (nome, dados) else {
            continue;
        };
        let evento = Evento::ler(nome, dados)
            .unwrap_or_else(|e| panic!("evento {nome} do fluxo não lê: {e}"));
        assert_eq!(evento.nome(), nome);
        let volta: Value = serde_json::from_str(&evento.dados().expect("payload serializa"))
            .expect("payload é JSON");
        let original: Value = serde_json::from_str(dados).expect("data do fluxo é JSON");
        assert_eq!(volta, original, "evento {nome} do fluxo");
        nomes.push(nome.to_owned());
    }
    nomes.sort();
    nomes.dedup();
    assert_eq!(nomes.len(), 11, "eventos no fluxo: {nomes:?}");
}
