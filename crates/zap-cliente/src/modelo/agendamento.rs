//! Formulário de agendamento (criar e editar na mesma tela), com o resumo do "Quando" e a
//! conversão de data e hora para o `Agendamento` da rota.

use std::collections::BTreeSet;

use jiff::civil::{Date, Time};
use jiff::tz::TimeZone;

use zap_api::Agendamento;

use zap_regras::contas::PESSOAL;

use crate::datas::{data_curta, dia_da_semana, dias_atras, hora, maiuscula};

/// Letras dos dias na fileira de círculos, de domingo (0) a sábado (6).
pub(crate) const LETRAS_DIAS: [&str; 7] = ["D", "S", "T", "Q", "Q", "S", "S"];

const NOMES_DIAS: [&str; 7] = [
    "domingo", "segunda", "terça", "quarta", "quinta", "sexta", "sábado",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tipo {
    Mensagem,
    Enquete,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repeticao {
    Semanal,
    Unico,
}

/// Dados do formulário; os textos (mensagem, opções, hora e data) ficam nos campos da tela e
/// entram aqui ao salvar.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Formulario {
    /// 0 cria; o id de um existente o edita.
    pub id: i64,
    /// A conta que envia: a principal (`pessoal`) ou uma conta de agente, pelo nome.
    pub conta: String,
    pub conversa: String,
    pub conversa_nome: String,
    pub tipo: Tipo,
    pub multipla: bool,
    pub repeticao: Repeticao,
    pub dias: BTreeSet<i64>,
    pub ativo: bool,
}

/// Textos digitados no formulário.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Textos {
    pub texto: String,
    pub opcoes: Vec<String>,
    /// "HH:MM".
    pub hora: String,
    /// "DD/MM/AAAA" (só no envio único).
    pub data: String,
}

impl Formulario {
    /// Formulário novo com os padrões: conta principal, toda segunda às 09:00.
    pub(crate) fn novo(conversa: &str, conversa_nome: &str) -> (Self, Textos) {
        (
            Formulario {
                id: 0,
                conta: PESSOAL.to_owned(),
                conversa: conversa.to_owned(),
                conversa_nome: conversa_nome.to_owned(),
                tipo: Tipo::Mensagem,
                multipla: false,
                repeticao: Repeticao::Semanal,
                dias: BTreeSet::from([1]),
                ativo: true,
            },
            Textos {
                hora: "09:00".into(),
                ..Textos::default()
            },
        )
    }

    /// Formulário de um agendamento existente.
    pub(crate) fn de(a: &Agendamento, fuso: &TimeZone) -> (Self, Textos) {
        let unico = a.repeticao == "unico";
        let f = Formulario {
            id: a.id,
            conta: if a.conta.is_empty() {
                PESSOAL.to_owned()
            } else {
                a.conta.clone()
            },
            conversa: a.conversa.clone(),
            conversa_nome: a.conversa_nome.clone(),
            tipo: if a.tipo == "enquete" {
                Tipo::Enquete
            } else {
                Tipo::Mensagem
            },
            multipla: a.multipla,
            repeticao: if unico {
                Repeticao::Unico
            } else {
                Repeticao::Semanal
            },
            dias: a.dias.iter().copied().collect(),
            ativo: a.ativo,
        };
        let (data, hora) = if unico && a.data > 0 {
            (data_curta(a.data, fuso), hora(a.data, fuso))
        } else {
            (String::new(), a.hora.clone())
        };
        let t = Textos {
            texto: a.texto.clone(),
            opcoes: a.opcoes.clone(),
            hora,
            data,
        };
        (f, t)
    }

    pub(crate) fn alternar_dia(&mut self, dia: i64) {
        if !self.dias.remove(&dia) {
            self.dias.insert(dia);
        }
    }

    /// Corpo de `POST /api/agendamentos`; `Err` com o motivo quando a data não se lê. As demais
    /// regras (dia, hora, data passada, conversa) ficam com a rota, que devolve o motivo.
    pub(crate) fn agendamento(&self, t: &Textos, fuso: &TimeZone) -> Result<Agendamento, String> {
        let hora = t.hora.trim().to_owned();
        let (repeticao, dias, data) = match self.repeticao {
            Repeticao::Semanal => ("semanal", self.dias.iter().copied().collect(), 0),
            Repeticao::Unico => ("unico", Vec::new(), instante(&t.data, &hora, fuso)?),
        };
        let (tipo, opcoes) = match self.tipo {
            Tipo::Mensagem => ("texto", Vec::new()),
            Tipo::Enquete => (
                "enquete",
                t.opcoes
                    .iter()
                    .map(|o| o.trim().to_owned())
                    .filter(|o| !o.is_empty())
                    .collect(),
            ),
        };
        Ok(Agendamento {
            conta: self.conta.clone(),
            id: self.id,
            conversa: self.conversa.clone(),
            conversa_nome: self.conversa_nome.clone(),
            tipo: tipo.into(),
            texto: t.texto.trim().to_owned(),
            opcoes,
            multipla: self.tipo == Tipo::Enquete && self.multipla,
            repeticao: repeticao.into(),
            dias,
            hora,
            data,
            ativo: self.ativo,
            ..Agendamento::default()
        })
    }

    /// Resumo abaixo do "Quando": "Toda segunda, quarta e sexta às 08:30" ou "Em 20/12/2026 às
    /// 19:00".
    pub(crate) fn resumo(&self, t: &Textos) -> String {
        let hora = t.hora.trim();
        match self.repeticao {
            Repeticao::Unico => format!("Em {} às {hora}", t.data.trim()),
            Repeticao::Semanal => {
                let nomes: Vec<&str> = self
                    .dias
                    .iter()
                    .filter_map(|d| NOMES_DIAS.get(usize::try_from(*d).ok()?).copied())
                    .collect();
                match nomes.as_slice() {
                    [] => "Escolha pelo menos um dia da semana".into(),
                    _ if nomes.len() == 7 => format!("Todos os dias às {hora}"),
                    [primeiro, ..] => {
                        let todo = if matches!(*primeiro, "domingo" | "sábado") {
                            "Todo"
                        } else {
                            "Toda"
                        };
                        format!("{todo} {} às {hora}", juntar(&nomes))
                    }
                }
            }
        }
    }
}

/// Como a conta aparece no seletor "Enviar pela conta": "Pessoal" para a principal e o nome da
/// conta de agente com a inicial maiúscula.
pub(crate) fn rotulo_da_conta(nome: &str) -> String {
    maiuscula(nome)
}

/// As contas do seletor: a principal, as contas de agente na ordem dada e, por último, a do
/// agendamento editado quando ela não está entre essas (uma conta desmarcada depois).
pub(crate) fn contas_do_seletor(atual: &str, agentes: &[String]) -> Vec<String> {
    let mut contas = vec![PESSOAL.to_owned()];
    contas.extend(agentes.iter().filter(|a| *a != PESSOAL).cloned());
    if !contas.iter().any(|c| c == atual) {
        contas.push(atual.to_owned());
    }
    contas
}

/// Quando sai o próximo envio, na lista: "hoje 09:00", "terça-feira 09:00" nos próximos seis dias,
/// "21/12/2026 09:00" depois; "Pausado" se desligado e "Concluída" se não há próximo envio.
pub(crate) fn quando(a: &Agendamento, agora: jiff::Timestamp, fuso: &TimeZone) -> String {
    if !a.ativo {
        return "Pausado".into();
    }
    if a.proxima <= 0 {
        return "Concluída".into();
    }
    let h = hora(a.proxima, fuso);
    match -dias_atras(a.proxima, agora, fuso) {
        ..=0 => format!("hoje {h}"),
        1..=6 => format!("{} {h}", dia_da_semana(a.proxima, fuso)),
        _ => format!("{} {h}", data_curta(a.proxima, fuso)),
    }
}

/// "segunda, quarta e sexta".
fn juntar(nomes: &[&str]) -> String {
    match nomes {
        [] => String::new(),
        [um] => (*um).to_owned(),
        [inicio @ .., ultimo] => format!("{} e {ultimo}", inicio.join(", ")),
    }
}

/// Segundos Unix de "DD/MM/AAAA" e "HH:MM" no fuso.
fn instante(data: &str, hora: &str, fuso: &TimeZone) -> Result<i64, String> {
    let invalida = || "data inválida (use DD/MM/AAAA)".to_owned();
    let partes: Vec<&str> = data.trim().split('/').collect();
    let [d, m, a] = partes.as_slice() else {
        return Err(invalida());
    };
    let (d, m, a) = (
        d.parse::<i8>().map_err(|_| invalida())?,
        m.parse::<i8>().map_err(|_| invalida())?,
        a.parse::<i16>().map_err(|_| invalida())?,
    );
    let dia = Date::new(a, m, d).map_err(|_| invalida())?;
    let (h, min) = hora
        .split_once(':')
        .and_then(|(h, m)| Some((h.parse::<i8>().ok()?, m.parse::<i8>().ok()?)))
        .ok_or_else(|| "hora inválida (use HH:MM)".to_owned())?;
    let hora_invalida = |_| "hora inválida (use HH:MM)".to_owned();
    let momento = fuso
        .to_timestamp(dia.to_datetime(Time::new(h, min, 0, 0).map_err(hora_invalida)?))
        .map_err(hora_invalida)?;
    Ok(momento.as_second())
}

#[cfg(test)]
mod testes {
    use super::*;

    fn fuso() -> TimeZone {
        TimeZone::get("America/Sao_Paulo").unwrap()
    }

    #[test]
    fn novo_com_os_padroes_da_pagina_go() {
        let (f, t) = Formulario::novo("1@g.us", "Família Lima");
        assert_eq!(f.id, 0);
        assert_eq!(f.conta, "pessoal");
        assert_eq!(
            (f.conversa.as_str(), f.conversa_nome.as_str()),
            ("1@g.us", "Família Lima")
        );
        assert_eq!(f.tipo, Tipo::Mensagem);
        assert_eq!(f.repeticao, Repeticao::Semanal);
        assert_eq!(f.dias, BTreeSet::from([1]));
        assert!(f.ativo);
        assert_eq!(t.hora, "09:00");
    }

    #[test]
    fn resumo_semanal_e_unico() {
        let (mut f, mut t) = Formulario::novo("", "");
        f.dias = BTreeSet::from([1, 3, 5]);
        t.hora = "08:30".into();
        assert_eq!(f.resumo(&t), "Toda segunda, quarta e sexta às 08:30");
        f.dias = BTreeSet::from([0]);
        assert_eq!(f.resumo(&t), "Todo domingo às 08:30");
        f.dias = BTreeSet::from([2, 6]);
        assert_eq!(f.resumo(&t), "Toda terça e sábado às 08:30");
        f.dias = (0..7).collect();
        assert_eq!(f.resumo(&t), "Todos os dias às 08:30");
        f.dias.clear();
        assert_eq!(f.resumo(&t), "Escolha pelo menos um dia da semana");
        f.repeticao = Repeticao::Unico;
        t.data = "20/12/2026".into();
        t.hora = "19:00".into();
        assert_eq!(f.resumo(&t), "Em 20/12/2026 às 19:00");
    }

    #[test]
    fn alternar_dia_liga_e_desliga() {
        let (mut f, _) = Formulario::novo("", "");
        f.alternar_dia(3);
        assert_eq!(f.dias, BTreeSet::from([1, 3]));
        f.alternar_dia(1);
        assert_eq!(f.dias, BTreeSet::from([3]));
    }

    #[test]
    fn semanal_vira_corpo_da_rota() {
        let (mut f, mut t) = Formulario::novo("1@g.us", "Família Lima");
        f.conta = "loja".into();
        f.dias = BTreeSet::from([5, 1]);
        t.texto = "Bom dia!".into();
        t.hora = "08:30".into();
        let a = f.agendamento(&t, &fuso()).unwrap();
        assert_eq!(a.conta, "loja");
        assert_eq!(a.conversa, "1@g.us");
        assert_eq!(a.tipo, "texto");
        assert_eq!(a.texto, "Bom dia!");
        assert_eq!(a.repeticao, "semanal");
        assert_eq!(a.dias, [1, 5]);
        assert_eq!(a.hora, "08:30");
        assert!(a.ativo);
    }

    #[test]
    fn enquete_unica_com_data_no_fuso() {
        let (mut f, mut t) = Formulario::novo("2@g.us", "Clube de Leitura");
        f.tipo = Tipo::Enquete;
        f.multipla = true;
        f.repeticao = Repeticao::Unico;
        t.texto = "O que vamos ler?".into();
        t.opcoes = vec!["Duna".into(), "  ".into(), "Torto arado".into()];
        t.data = "20/12/2026".into();
        t.hora = "19:00".into();
        let a = f.agendamento(&t, &fuso()).unwrap();
        assert_eq!(a.tipo, "enquete");
        assert_eq!(a.opcoes, ["Duna", "Torto arado"]);
        assert!(a.multipla);
        assert_eq!(a.repeticao, "unico");
        // 20/12/2026 19:00 em São Paulo (UTC-3) = 22:00 UTC.
        assert_eq!(a.data, 1_797_804_000);
        assert_eq!(a.hora, "19:00");
    }

    #[test]
    fn data_ilegivel_recusada_antes_da_rota() {
        let (mut f, mut t) = Formulario::novo("2@g.us", "");
        f.repeticao = Repeticao::Unico;
        t.data = "31/02/2026".into();
        t.hora = "19:00".into();
        assert_eq!(
            f.agendamento(&t, &fuso()),
            Err("data inválida (use DD/MM/AAAA)".into())
        );
    }

    #[test]
    fn editar_carrega_o_existente() {
        let a = Agendamento {
            conta: "pessoal".into(),
            id: 7,
            conversa: "2@g.us".into(),
            conversa_nome: "Clube de Leitura".into(),
            tipo: "texto".into(),
            texto: "Oi".into(),
            repeticao: "unico".into(),
            data: 1_797_804_000,
            ativo: false,
            ..Default::default()
        };
        let (f, t) = Formulario::de(&a, &fuso());
        assert_eq!(f.id, 7);
        assert_eq!(f.repeticao, Repeticao::Unico);
        assert!(!f.ativo);
        assert_eq!(
            (t.data.as_str(), t.hora.as_str(), t.texto.as_str()),
            ("20/12/2026", "19:00", "Oi")
        );
    }

    #[test]
    fn seletor_com_a_principal_e_as_contas_de_agente() {
        let agentes = ["agentes".to_owned(), "loja".to_owned()];
        assert_eq!(
            contas_do_seletor("pessoal", &agentes),
            ["pessoal", "agentes", "loja"]
        );
        assert_eq!(
            contas_do_seletor("loja", &agentes),
            ["pessoal", "agentes", "loja"]
        );
        assert_eq!(
            contas_do_seletor("antiga", &agentes),
            ["pessoal", "agentes", "loja", "antiga"],
            "o agendamento de uma conta desmarcada mostra a conta dele"
        );
        assert_eq!(contas_do_seletor("pessoal", &[]), ["pessoal"]);
        assert_eq!(rotulo_da_conta("pessoal"), "Pessoal");
        assert_eq!(rotulo_da_conta("loja"), "Loja");
        assert_eq!(rotulo_da_conta("conta-2"), "Conta-2");
    }

    #[test]
    fn editar_agendamento_de_conta_de_agente_e_sem_conta() {
        let a = Agendamento {
            conta: "loja".into(),
            ..Default::default()
        };
        assert_eq!(Formulario::de(&a, &fuso()).0.conta, "loja");
        let sem_conta = Agendamento::default();
        assert_eq!(Formulario::de(&sem_conta, &fuso()).0.conta, "pessoal");
    }

    #[test]
    fn quando_na_lista_pelo_dia_do_envio() {
        let agora = jiff::Timestamp::from_second(1_797_219_480).unwrap(); // seg 14/12/2026 00:38
        let em = |proxima| Agendamento {
            proxima,
            ativo: true,
            ..Default::default()
        };
        let f = fuso();
        assert_eq!(quando(&em(1_797_249_600), agora, &f), "hoje 09:00");
        assert_eq!(quando(&em(1_797_336_000), agora, &f), "terça-feira 09:00");
        assert_eq!(quando(&em(1_797_804_000), agora, &f), "domingo 19:00");
        assert_eq!(quando(&em(1_797_854_400), agora, &f), "21/12/2026 09:00");
        assert_eq!(quando(&em(0), agora, &f), "Concluída");
        let pausado = Agendamento {
            ativo: false,
            ..em(0)
        };
        assert_eq!(quando(&pausado, agora, &f), "Pausado");
    }
}
