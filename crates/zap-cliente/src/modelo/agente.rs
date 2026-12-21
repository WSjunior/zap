//! Configurações > Agente, na janela de uma conta de agente: a conexão do agente e a fila, quem
//! pode pedir (dono, autorizados e grupos, no `conta.toml` da conta) e as estatísticas de envio.

use jiff::tz::TimeZone;

use zap_api::{ConfiguracaoAgente, Contato, EstadoAgente, OcorrenciaAgente, ResumoEnvios};

use crate::datas::{data_curta, hora};
use crate::modelo::automacao::numero_legivel;
use crate::modelo::carga::Tom;

/// Prazo em que o último sinal do agente ainda conta como conectado (segundos).
const AGENTE_VIVO: i64 = 45;

/// O que a tela lê ao abrir, tudo do socket da própria conta.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PainelAgente {
    /// `GET /conta` ao abrir: o dono, os autorizados (com o dono) e os grupos. O que se salva
    /// depois fica só na edição.
    pub config: ConfiguracaoAgente,
    /// O estado da fila que o `GET /automacao` traz numa conta de agente.
    pub estado: EstadoAgente,
    pub estatisticas: Estatisticas,
    /// Os contatos da conta, para os nomes das listas e a busca.
    pub contatos: Vec<Contato>,
}

/// O que a seção "Envios" mostra.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Estatisticas {
    Tabela(ResumoEnvios),
    /// O `GET /estatisticas` falhou; o resto da tela continua.
    Falha(String),
}

/// Edição em andamento de quem pode pedir; o dono fica no campo da tela, e tudo só vai ao
/// serviço ao salvar.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct EdicaoAgente {
    /// Os autorizados além do dono.
    pub autorizados: Vec<String>,
    pub grupos: Vec<String>,
}

impl EdicaoAgente {
    /// A edição do que o `GET /conta` devolveu: os autorizados sem o dono, que tem campo próprio.
    pub(crate) fn de(config: &ConfiguracaoAgente) -> Self {
        EdicaoAgente {
            autorizados: config
                .autorizados
                .iter()
                .filter(|a| **a != config.dono)
                .cloned()
                .collect(),
            grupos: config.grupos.clone(),
        }
    }

    /// Corpo de `POST /conta` com o `dono` digitado (número com DDI e DDD).
    pub(crate) fn corpo(&self, dono: &str) -> ConfiguracaoAgente {
        ConfiguracaoAgente {
            dono: dono.trim().to_owned(),
            autorizados: self.autorizados.clone(),
            grupos: self.grupos.clone(),
        }
    }
}

/// Número do dono para o campo, sem o sufixo do JID.
pub(crate) fn numero_editavel(jid: &str) -> String {
    jid.split('@').next().unwrap_or_default().to_owned()
}

/// Segunda linha de uma pessoa ou grupo das listas, na fonte mono: o número legível da pessoa e o
/// JID do grupo.
pub(crate) fn detalhe_mono(jid: &str) -> String {
    if jid.ends_with("@g.us") {
        jid.to_owned()
    } else {
        numero_legivel(jid.split('@').next().unwrap_or_default())
    }
}

/// Texto da conexão e se o agente está conectado: "<nome> conectado" quando ele deu sinal
/// (`agente_visto`, segundos Unix em texto) há menos de 45 s, senão "<nome> sem conexão". O nome é
/// o que o agente informou ao iniciar; sem nome, "Agente".
pub(crate) fn conexao(nome: &str, visto: &str, agora: i64) -> (String, bool) {
    let nome = match nome.trim() {
        "" => "Agente",
        nome => nome,
    };
    let conectado = visto
        .parse::<i64>()
        .is_ok_and(|v| v > 0 && agora - v < AGENTE_VIVO);
    let estado = if conectado {
        "conectado"
    } else {
        "sem conexão"
    };
    (format!("{nome} {estado}"), conectado)
}

/// Linha abaixo da conexão: "2 pedidos na fila · último sinal há 12 s". Na fila contam os pedidos
/// aguardando e os em processamento.
pub(crate) fn resumo_da_fila(e: &EstadoAgente, agora: i64) -> String {
    let n = |chave: &str| e.contagens.get(chave).copied().unwrap_or(0);
    let fila = match n("pendente") + n("executando") {
        0 => "Nenhum pedido na fila".to_owned(),
        1 => "1 pedido na fila".to_owned(),
        n => format!("{n} pedidos na fila"),
    };
    let sinal = match e.agente_visto.parse::<i64>() {
        Ok(visto) if visto > 0 => format!("último sinal há {}", ha_quanto(agora - visto)),
        _ => "sem sinal do agente".to_owned(),
    };
    format!("{fila} · {sinal}")
}

/// Quanto tempo passou, na maior unidade inteira: "12 s", "3 min", "5 h", "1 dia", "3 dias".
fn ha_quanto(segundos: i64) -> String {
    let s = segundos.max(0);
    match s {
        ..60 => format!("{s} s"),
        60..3600 => format!("{} min", s / 60),
        3600..86_400 => format!("{} h", s / 3600),
        _ if s < 2 * 86_400 => "1 dia".to_owned(),
        _ => format!("{} dias", s / 86_400),
    }
}

/// Contagens da fila que a tela mostra (só as que não são zero), com o tom de cada uma.
pub(crate) fn contagens(e: &EstadoAgente) -> Vec<(&'static str, i64, Tom)> {
    let n = |chave: &str| e.contagens.get(chave).copied().unwrap_or(0);
    [
        ("Aguardando", n("pendente"), Tom::Normal),
        ("Em processamento", n("executando"), Tom::Normal),
        ("Pedidos incertos", n("incerto"), Tom::Perigo),
        ("Respostas incertas", e.respostas_incertas, Tom::Perigo),
        ("Falhas", n("falha"), Tom::Perigo),
    ]
    .into_iter()
    .filter(|(_, n, _)| *n != 0)
    .collect()
}

/// Título do botão de uma ocorrência.
pub(crate) fn titulo_ocorrencia(o: &OcorrenciaAgente) -> String {
    format!("Conferir ocorrência: {} {}", o.origem, o.identidade)
}

/// Linhas do detalhe de uma ocorrência: conversa e descrição.
pub(crate) fn detalhe_ocorrencia(o: &OcorrenciaAgente) -> (String, String) {
    let id = o.destino.split('@').next().unwrap_or_default();
    let conversa = if o.destino.ends_with("@g.us") {
        format!("Conversa: {id}")
    } else {
        format!("Conversa: {}", numero_legivel(id))
    };
    let descricao = if o.descricao.is_empty() {
        "Mensagem com anexo".to_owned()
    } else {
        o.descricao.clone()
    };
    (conversa, descricao)
}

/// Linhas da tabela de envios: rótulo, hoje e total.
pub(crate) fn linhas(r: &ResumoEnvios) -> [(&'static str, i64, i64); 5] {
    let (h, t) = (&r.hoje, &r.total);
    [
        ("Aceitos pelo WhatsApp", h.enviados, t.enviados),
        ("Avisos dos agentes", h.avisos, t.avisos),
        ("Agendamentos", h.agendamentos, t.agendamentos),
        ("Envios manuais", h.manuais, t.manuais),
        ("Tentativas com falha", h.falhas, t.falhas),
    ]
}

/// Número com ponto de milhar ("1.873").
pub(crate) fn milhar(n: i64) -> String {
    let digitos = n.unsigned_abs().to_string();
    let mut s = String::new();
    for (i, c) in digitos.chars().enumerate() {
        if i > 0 && (digitos.len() - i).is_multiple_of(3) {
            s.push('.');
        }
        s.push(c);
    }
    if n < 0 { format!("-{s}") } else { s }
}

/// "Último envio: 13/12/2026 às 21:40"; vazio sem envio.
pub(crate) fn ultimo_envio(r: &ResumoEnvios, fuso: &TimeZone) -> Option<String> {
    (r.ultimo_envio > 0).then(|| format!("Último envio: {}", quando(r.ultimo_envio, fuso)))
}

/// "Última falha: 12/12/2026 às 08:02 — motivo"; vazio sem falha.
pub(crate) fn ultima_falha(r: &ResumoEnvios, fuso: &TimeZone) -> Option<String> {
    (r.ultima_falha > 0).then(|| {
        let mut s = format!("Última falha: {}", quando(r.ultima_falha, fuso));
        if !r.ultimo_erro.is_empty() {
            s.push_str(" — ");
            s.push_str(&r.ultimo_erro);
        }
        s
    })
}

fn quando(em: i64, fuso: &TimeZone) -> String {
    format!("{} às {}", data_curta(em, fuso), hora(em, fuso))
}

#[cfg(test)]
mod testes {
    use std::collections::BTreeMap;

    use zap_api::ContagemEnvios;

    use super::*;

    const DONO: &str = "5511900000001@s.whatsapp.net";
    const OUTRO: &str = "5511900000002@s.whatsapp.net";
    const GRUPO: &str = "120363000000000001@g.us";

    fn resumo() -> ResumoEnvios {
        ResumoEnvios {
            hoje: ContagemEnvios {
                enviados: 14,
                avisos: 9,
                agendamentos: 3,
                manuais: 2,
                falhas: 0,
            },
            total: ContagemEnvios {
                enviados: 1873,
                avisos: 1204,
                agendamentos: 412,
                manuais: 257,
                falhas: 11,
            },
            // 13/12/2026 21:40 e 12/12/2026 08:02 em São Paulo.
            ultimo_envio: 1_797_208_800,
            ultima_falha: 1_797_073_320,
            ultimo_erro: "tempo esgotado ao aguardar o servidor".into(),
        }
    }

    #[test]
    fn edicao_tira_o_dono_dos_autorizados_e_o_corpo_leva_o_dono_digitado() {
        let lida = ConfiguracaoAgente {
            dono: DONO.into(),
            autorizados: vec![DONO.into(), OUTRO.into()],
            grupos: vec![GRUPO.into()],
        };
        let mut e = EdicaoAgente::de(&lida);
        assert_eq!(
            e,
            EdicaoAgente {
                autorizados: vec![OUTRO.into()],
                grupos: vec![GRUPO.into()],
            },
            "o dono tem campo próprio"
        );
        e.grupos.clear();
        assert_eq!(
            e.corpo(" 5511900000003 "),
            ConfiguracaoAgente {
                dono: "5511900000003".into(),
                autorizados: vec![OUTRO.into()],
                grupos: vec![],
            },
            "o dono antigo não fica autorizado sem estar na lista"
        );
    }

    #[test]
    fn numero_do_dono_sem_sufixo() {
        assert_eq!(numero_editavel(DONO), "5511900000001");
        assert_eq!(numero_editavel("5511900000001"), "5511900000001");
        assert_eq!(numero_editavel(""), "");
    }

    #[test]
    fn detalhe_mono_mostra_o_numero_da_pessoa_e_o_jid_do_grupo() {
        assert_eq!(detalhe_mono(OUTRO), "+55 11 90000-0002");
        assert_eq!(detalhe_mono(GRUPO), GRUPO);
    }

    #[test]
    fn conexao_com_o_nome_do_agente_ate_45_segundos() {
        assert_eq!(
            conexao("Hermes", "1000", 1044),
            ("Hermes conectado".into(), true)
        );
        assert_eq!(
            conexao("Hermes", "1000", 1045),
            ("Hermes sem conexão".into(), false)
        );
        assert_eq!(conexao("", "", 1000), ("Agente sem conexão".into(), false));
        assert_eq!(
            conexao("  ", "990", 1000),
            ("Agente conectado".into(), true)
        );
    }

    #[test]
    fn resumo_da_fila_com_os_pedidos_e_o_ultimo_sinal() {
        let estado = |pendente: i64, executando: i64, visto: &str| EstadoAgente {
            agente_visto: visto.into(),
            contagens: BTreeMap::from([
                ("pendente".to_owned(), pendente),
                ("executando".to_owned(), executando),
                ("concluida".to_owned(), 40),
            ]),
            ..Default::default()
        };
        assert_eq!(
            resumo_da_fila(&estado(1, 1, "1000"), 1012),
            "2 pedidos na fila · último sinal há 12 s"
        );
        assert_eq!(
            resumo_da_fila(&estado(1, 0, "1000"), 1000 + 3 * 60 + 59),
            "1 pedido na fila · último sinal há 3 min"
        );
        assert_eq!(
            resumo_da_fila(&estado(0, 0, "1000"), 1000 + 5 * 3600),
            "Nenhum pedido na fila · último sinal há 5 h"
        );
        assert_eq!(
            resumo_da_fila(&estado(0, 0, "1000"), 1000 + 86_400),
            "Nenhum pedido na fila · último sinal há 1 dia"
        );
        assert_eq!(
            resumo_da_fila(&estado(0, 0, "1000"), 1000 + 3 * 86_400),
            "Nenhum pedido na fila · último sinal há 3 dias"
        );
        assert_eq!(
            resumo_da_fila(&estado(3, 0, ""), 1000),
            "3 pedidos na fila · sem sinal do agente"
        );
    }

    #[test]
    fn contagens_nao_zeradas_com_perigo_nos_incertos_e_falhas() {
        let e = EstadoAgente {
            respostas_incertas: 0,
            contagens: BTreeMap::from([
                ("pendente".to_owned(), 2),
                ("executando".to_owned(), 1),
                ("incerto".to_owned(), 1),
                ("falha".to_owned(), 1),
                ("concluida".to_owned(), 40),
            ]),
            ..Default::default()
        };
        assert_eq!(
            contagens(&e),
            [
                ("Aguardando", 2, Tom::Normal),
                ("Em processamento", 1, Tom::Normal),
                ("Pedidos incertos", 1, Tom::Perigo),
                ("Falhas", 1, Tom::Perigo),
            ]
        );
        let so_respostas = EstadoAgente {
            respostas_incertas: 3,
            ..Default::default()
        };
        assert_eq!(
            contagens(&so_respostas),
            [("Respostas incertas", 3, Tom::Perigo)]
        );
    }

    #[test]
    fn ocorrencia_com_titulo_e_detalhe() {
        let o = OcorrenciaAgente {
            origem: "Pedido".into(),
            identidade: "7f3c9a".into(),
            destino: "5511900001202@s.whatsapp.net".into(),
            descricao: String::new(),
            erro: "tempo esgotado".into(),
            em: 0,
            estado: "falha".into(),
        };
        assert_eq!(titulo_ocorrencia(&o), "Conferir ocorrência: Pedido 7f3c9a");
        assert_eq!(
            detalhe_ocorrencia(&o),
            (
                "Conversa: +55 11 90000-1202".into(),
                "Mensagem com anexo".into()
            )
        );
    }

    #[test]
    fn linhas_da_tabela_de_envios() {
        assert_eq!(
            linhas(&resumo()),
            [
                ("Aceitos pelo WhatsApp", 14, 1873),
                ("Avisos dos agentes", 9, 1204),
                ("Agendamentos", 3, 412),
                ("Envios manuais", 2, 257),
                ("Tentativas com falha", 0, 11),
            ]
        );
    }

    #[test]
    fn milhar_com_ponto() {
        assert_eq!(milhar(0), "0");
        assert_eq!(milhar(412), "412");
        assert_eq!(milhar(1873), "1.873");
        assert_eq!(milhar(1_234_567), "1.234.567");
    }

    #[test]
    fn ultimo_envio_e_ultima_falha_com_data_e_hora() {
        let f = TimeZone::get("America/Sao_Paulo").unwrap();
        assert_eq!(
            ultimo_envio(&resumo(), &f).as_deref(),
            Some("Último envio: 13/12/2026 às 21:40")
        );
        assert_eq!(
            ultima_falha(&resumo(), &f).as_deref(),
            Some("Última falha: 12/12/2026 às 08:02 — tempo esgotado ao aguardar o servidor")
        );
        assert_eq!(ultimo_envio(&ResumoEnvios::default(), &f), None);
        assert_eq!(ultima_falha(&ResumoEnvios::default(), &f), None);
    }
}
