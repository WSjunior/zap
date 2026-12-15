//! Conta dos agendamentos e registro e estatísticas dos envios, com o instante fixo. O
//! agendamento de antes da v9 é de unidade, em `src/esquema.rs`, porque monta o banco com as DDL
//! antigas, que são internas.

use jiff::ZonedDateTime;
use jiff::civil::date;
use jiff::tz::TimeZone;

use zap_api::{Agendamento, ContagemEnvios};
use zap_historico::Historico;

use crate::apoio::{CHAVE, abrir_teste, linha};

#[test]
fn agendamento_preserva_conta() {
    let b = abrir_teste();
    let ag: Agendamento = serde_json::from_str(
        r#"{"conta":"agentes","conversa":"5511999999999@s.whatsapp.net","tipo":"texto","texto":"Aviso","repeticao":"unico","data":1000}"#,
    )
    .expect("json");
    let id = b.db.salvar_agendamento(&ag).expect("salvar");
    for texto in ["Aviso", "Aviso editado"] {
        let mut ag = b.db.agendamento_por_id(id).expect("por ID").agendamento;
        let dados = serde_json::to_value(&ag).expect("json");
        assert_eq!(
            dados["conta"], "agentes",
            "a conta remetente não foi preservada: {dados}"
        );
        ag.texto = texto.to_owned();
        b.db.salvar_agendamento(&ag).expect("salvar");
    }
}

#[test]
fn registro_envios_persiste_sem_conteudo() {
    let b = abrir_teste();
    b.db.registrar_envio("aviso", "teste", "texto", "id1", "", 1000)
        .expect("envio");
    b.db.registrar_envio("agendamento", "", "enquete", "", "sem conexão", 2000)
        .expect("falha");
    drop(b.db);
    let leitura = Historico::abrir_leitura(&b.caminho, &CHAVE).expect("leitura");
    assert_eq!(
        linha(
            &leitura,
            "SELECT count(*), sum(id_mensagem <> ''), sum(erro <> '') FROM envios"
        ),
        ["2", "1", "1"],
        "contagens persistidas incorretas"
    );
    assert_eq!(
        linha(
            &leitura,
            "SELECT count(*) FROM pragma_table_info('envios') WHERE name IN ('texto','conteudo')"
        ),
        ["0"],
        "o registro estatístico armazena conteúdo"
    );
}

#[test]
fn estatisticas_envios_separa_o_dia_do_fuso() {
    let b = abrir_teste();
    let fuso = TimeZone::get("America/Sao_Paulo").expect("fuso");
    let agora: ZonedDateTime = date(2026, 12, 13)
        .at(15, 0, 0, 0)
        .to_zoned_datetime(fuso.clone())
        .expect("agora");
    let em = |h: i8| {
        date(2026, 12, 13)
            .at(h, 0, 0, 0)
            .to_zoned_datetime(fuso.clone())
            .expect("hora")
            .timestamp()
            .as_second()
    };
    let ontem = date(2026, 12, 12)
        .at(23, 59, 0, 0)
        .to_zoned_datetime(fuso.clone())
        .expect("ontem")
        .timestamp()
        .as_second();
    b.db.registrar_envio("aviso", "a", "texto", "id1", "", ontem)
        .expect("envio");
    b.db.registrar_envio("manual", "a", "texto", "id2", "", em(1))
        .expect("envio");
    b.db.registrar_envio("agendamento", "a", "texto", "", "sem conexão", em(2))
        .expect("falha");
    b.db.registrar_envio("agendamento", "a", "texto", "id3", "", em(3))
        .expect("envio");
    let r = b.db.estatisticas_envios(&agora).expect("estatísticas");
    let contagem = |enviados, avisos, agendamentos, manuais, falhas| ContagemEnvios {
        enviados,
        avisos,
        agendamentos,
        manuais,
        falhas,
    };
    assert_eq!(r.total, contagem(3, 1, 1, 1, 1), "total");
    assert_eq!(r.hoje, contagem(2, 0, 1, 1, 1), "hoje, no fuso de agora");
    assert_eq!(
        (r.ultimo_envio, r.ultima_falha, r.ultimo_erro.as_str()),
        (em(3), em(2), "sem conexão")
    );
}
