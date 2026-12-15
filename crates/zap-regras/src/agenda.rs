//! Cálculo da agenda: o próximo envio de um agendamento único ou semanal, a validação do
//! agendamento vindo do cliente e a decisão de cada execução (envio, envio perdido depois de
//! [`ATRASO_MAXIMO`] e nova tentativa em [`NOVA_TENTATIVA`]). Aqui fica só a parte pura; quem
//! grava no histórico e envia é o serviço.
//!
//! O fuso entra como parâmetro: o da configuração ou o do sistema.

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp, ToSpan};
use thiserror::Error;

use zap_api::Agendamento;

use crate::contas;
use crate::jid::Jid;
use crate::midia::{self, ErroEnquete};

/// Envio atrasado (serviço desligado) só sai dentro deste prazo depois do horário previsto.
pub const ATRASO_MAXIMO: SignedDuration = SignedDuration::from_hours(6);
/// Depois de uma falha (WhatsApp desconectado), tenta de novo neste prazo.
pub const NOVA_TENTATIVA: SignedDuration = SignedDuration::from_mins(5);
/// De quanto em quanto tempo o serviço olha a agenda.
pub const INTERVALO_AGENDA: SignedDuration = SignedDuration::from_secs(20);

/// Agendamento recusado pela validação; o texto é o que o cliente mostra.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ErroAgenda {
    #[error("conta remetente desconhecida")]
    ContaDesconhecida,
    #[error("escolha a conversa")]
    SemConversa,
    #[error("a mensagem (ou a pergunta da enquete) está vazia")]
    TextoVazio,
    #[error(transparent)]
    Enquete(#[from] ErroEnquete),
    #[error("tipo de mensagem desconhecido")]
    TipoDesconhecido,
    #[error("escolha pelo menos um dia da semana")]
    SemDias,
    #[error("hora inválida (use HH:MM)")]
    HoraInvalida,
    #[error("repetição desconhecida")]
    RepeticaoDesconhecida,
    #[error("a data do envio já passou")]
    DataPassada,
}

/// O que fazer com um agendamento vencido.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Execucao {
    /// Passou de [`ATRASO_MAXIMO`]: não envia, reserva o próximo horário e grava o erro.
    Perdido {
        /// Próximo horário regular (`None` = o agendamento se desativa).
        proxima: Option<Timestamp>,
        /// Texto do erro a gravar.
        erro: String,
    },
    /// Reserva o próximo horário regular antes de enviar (reinício no meio não duplica). Se o
    /// envio falhar, a nova tentativa sai em [`nova_tentativa`] e guarda `previsto`.
    Enviar {
        /// Próximo horário regular (`None` = o agendamento se desativa).
        proxima: Option<Timestamp>,
        /// Horário original do envio, em segundos Unix.
        previsto: i64,
    },
}

/// O próximo envio estritamente depois de `depois`, ou `None` quando não há (único no passado,
/// semanal sem dias ou com hora inválida, repetição desconhecida).
pub fn proxima_execucao(
    agendamento: &Agendamento,
    depois: Timestamp,
    fuso: &TimeZone,
) -> Option<Timestamp> {
    match agendamento.repeticao.as_str() {
        "unico" => {
            let t = Timestamp::from_second(agendamento.data).ok()?;
            (agendamento.data > 0 && t > depois).then_some(t)
        }
        "semanal" => {
            let (hora, minuto) = ler_hora(&agendamento.hora)?;
            if agendamento.dias.is_empty() {
                return None;
            }
            let base = depois.to_zoned_datetime(fuso.clone()).date();
            for i in 0..=7_i64 {
                let dia = base.checked_add(i.days()).ok()?;
                let t = dia
                    .at(hora, minuto, 0, 0)
                    .to_zoned_datetime(fuso.clone())
                    .ok()?;
                let dia_da_semana = i64::from(t.weekday().to_sunday_zero_offset());
                if agendamento.dias.contains(&dia_da_semana) && t.timestamp() > depois {
                    return Some(t.timestamp());
                }
            }
            None
        }
        _ => None,
    }
}

/// Confere o agendamento vindo do cliente, limpa os campos que a repetição e o tipo não usam
/// e calcula o próximo envio (zero quando inativo). A conta é a `pessoal` (a vazia vira ela) ou
/// uma das contas de agente em `agentes`.
///
/// # Errors
///
/// Uma variante de [`ErroAgenda`] para cada campo recusado, na ordem: conta, conversa, texto,
/// tipo (e opções da enquete), repetição (dias e hora) e data já passada.
pub fn validar_agendamento(
    agendamento: &mut Agendamento,
    agentes: &[String],
    agora: Timestamp,
    fuso: &TimeZone,
) -> Result<(), ErroAgenda> {
    let a = agendamento;
    if contas::e_principal(&a.conta) {
        a.conta = contas::PESSOAL.to_owned();
    } else if !agentes.contains(&a.conta) {
        return Err(ErroAgenda::ContaDesconhecida);
    }
    if Jid::ler_com_servidor(&a.conversa).is_none() {
        return Err(ErroAgenda::SemConversa);
    }
    a.texto = a.texto.trim().to_owned();
    if a.texto.is_empty() {
        return Err(ErroAgenda::TextoVazio);
    }
    match a.tipo.as_str() {
        "texto" => a.opcoes = Vec::new(),
        "enquete" => a.opcoes = midia::validar_opcoes(&a.opcoes)?,
        _ => return Err(ErroAgenda::TipoDesconhecido),
    }
    match a.repeticao.as_str() {
        "unico" => {
            a.dias = Vec::new();
            a.hora = String::new();
        }
        "semanal" => {
            a.data = 0;
            if a.dias.is_empty() {
                return Err(ErroAgenda::SemDias);
            }
            if ler_hora(&a.hora).is_none() {
                return Err(ErroAgenda::HoraInvalida);
            }
        }
        _ => return Err(ErroAgenda::RepeticaoDesconhecida),
    }
    a.proxima = 0;
    if a.ativo {
        let proxima = proxima_execucao(a, agora, fuso).ok_or(ErroAgenda::DataPassada)?;
        a.proxima = proxima.as_second();
    }
    Ok(())
}

/// Decide a execução de um agendamento vencido. `previsto` é o horário original guardado
/// numa nova tentativa (zero quando não há); sem ele, vale o `proxima` do agendamento.
pub fn decidir_execucao(
    agendamento: &Agendamento,
    previsto: i64,
    agora: Timestamp,
    fuso: &TimeZone,
) -> Execucao {
    let previsto = if previsto == 0 {
        agendamento.proxima
    } else {
        previsto
    };
    let proxima = proxima_execucao(agendamento, agora, fuso);
    if atrasado_alem(previsto, agora, ATRASO_MAXIMO) {
        let quando = Timestamp::from_second(previsto).map_or_else(
            |_| previsto.to_string(),
            |t| {
                t.to_zoned_datetime(fuso.clone())
                    .strftime("%d/%m/%Y %H:%M")
                    .to_string()
            },
        );
        Execucao::Perdido {
            proxima,
            erro: format!("perdido: não foi possível enviar em {quando}"),
        }
    } else {
        Execucao::Enviar { proxima, previsto }
    }
}

/// Horário da nova tentativa depois de uma falha de envio (o maior instante possível, se a
/// soma passar dele).
pub fn nova_tentativa(agora: Timestamp) -> Timestamp {
    agora.checked_add(NOVA_TENTATIVA).unwrap_or(Timestamp::MAX)
}

/// `HH:MM` com hora de 0 a 23 e minuto de 0 a 59 (aceita parte com um dígito só, como `9:5`).
fn ler_hora(texto: &str) -> Option<(i8, i8)> {
    let (h, m) = texto.split_once(':')?;
    let hora: i64 = h.parse().ok()?;
    let minuto: i64 = m.parse().ok()?;
    let hora = i8::try_from(hora).ok().filter(|h| (0..=23).contains(h))?;
    let minuto = i8::try_from(minuto).ok().filter(|m| (0..=59).contains(m))?;
    Some((hora, minuto))
}

/// Se `agora` passou mais de `limite` do instante `em` (segundos Unix). Só transborda com `em`
/// nos extremos: muito no passado é atraso, muito no futuro não.
pub(crate) fn atrasado_alem(em: i64, agora: Timestamp, limite: SignedDuration) -> bool {
    match agora
        .as_duration()
        .checked_sub(SignedDuration::from_secs(em))
    {
        Some(atraso) => atraso > limite,
        None => em < 0,
    }
}

#[cfg(test)]
mod tests {
    use jiff::civil::DateTime;
    use jiff::tz::Offset;

    use super::*;

    /// O fuso dos testes, UTC-3 (o de Brasília), fixado no próprio valor.
    fn fuso() -> TimeZone {
        TimeZone::fixed(Offset::constant(-3))
    }

    fn quando(texto: &str) -> Timestamp {
        let civil: DateTime = format!("{texto}:00").parse().expect("data do teste");
        civil
            .to_zoned_datetime(fuso())
            .expect("no fuso")
            .timestamp()
    }

    fn semanal(dias: &[i64], hora: &str) -> Agendamento {
        Agendamento {
            repeticao: "semanal".to_owned(),
            dias: dias.to_vec(),
            hora: hora.to_owned(),
            ..Agendamento::default()
        }
    }

    fn unico(data: &str) -> Agendamento {
        Agendamento {
            repeticao: "unico".to_owned(),
            data: quando(data).as_second(),
            ..Agendamento::default()
        }
    }

    fn em_g(mut a: Agendamento, tipo: &str, texto: &str) -> Agendamento {
        a.conversa = "g@g.us".to_owned();
        a.tipo = tipo.to_owned();
        a.texto = texto.to_owned();
        a.ativo = true;
        a
    }

    #[test]
    fn proxima_execucao_casos() {
        // 2026-09-28 é segunda-feira.
        let toda_seg_e_qua = semanal(&[1, 3], "09:00");
        let casos = [
            (
                "mesmo dia antes da hora",
                toda_seg_e_qua.clone(),
                "2026-09-28 08:00",
                "2026-09-28 09:00",
            ),
            (
                "mesmo dia depois da hora vai para quarta",
                toda_seg_e_qua.clone(),
                "2026-09-28 09:00",
                "2026-09-30 09:00",
            ),
            (
                "quarta depois vai para a segunda seguinte",
                toda_seg_e_qua,
                "2026-09-30 10:00",
                "2026-10-05 09:00",
            ),
            (
                "único no futuro",
                unico("2026-10-01 14:30"),
                "2026-09-28 08:00",
                "2026-10-01 14:30",
            ),
        ];
        for (nome, a, depois, quer) in casos {
            assert_eq!(
                proxima_execucao(&a, quando(depois), &fuso()),
                Some(quando(quer)),
                "{nome}"
            );
        }
        assert_eq!(
            proxima_execucao(
                &unico("2026-09-01 10:00"),
                quando("2026-09-28 08:00"),
                &fuso()
            ),
            None,
            "único no passado não tem próxima"
        );
        assert_eq!(
            proxima_execucao(&semanal(&[], "09:00"), quando("2026-09-28 08:00"), &fuso()),
            None,
            "semanal sem dias não tem próxima"
        );
    }

    #[test]
    fn validar_agendamento_casos() {
        let agora = quando("2026-09-28 08:00");
        let mut ok = em_g(semanal(&[1], "09:00"), "enquete", " Vai? ");
        ok.opcoes = vec!["Sim".to_owned(), "Não".to_owned()];
        assert_eq!(
            validar_agendamento(&mut ok, &[], agora, &fuso()),
            Ok(()),
            "válido"
        );
        assert_eq!(ok.proxima, quando("2026-09-28 09:00").as_second());
        assert_eq!(ok.texto, "Vai?");

        let mut sem_conversa = em_g(unico("2026-10-01 10:00"), "texto", "x");
        sem_conversa.conversa = String::new();
        let mut enquete_de_uma = em_g(unico("2026-10-01 10:00"), "enquete", "x");
        enquete_de_uma.opcoes = vec!["a".to_owned()];
        let ruins = [
            ("sem conversa", sem_conversa),
            ("texto vazio", em_g(unico("2026-10-01 10:00"), "texto", " ")),
            ("enquete de 1 opção", enquete_de_uma),
            (
                "semanal sem dias",
                em_g(semanal(&[], "09:00"), "texto", "x"),
            ),
            ("hora inválida", em_g(semanal(&[1], "25:00"), "texto", "x")),
            (
                "único no passado",
                em_g(unico("2026-09-01 10:00"), "texto", "x"),
            ),
        ];
        for (nome, mut a) in ruins {
            assert!(
                validar_agendamento(&mut a, &[], agora, &fuso()).is_err(),
                "{nome}: deveria recusar"
            );
        }

        let mut pausado = em_g(unico("2026-09-01 10:00"), "texto", "x");
        pausado.ativo = false;
        assert_eq!(
            validar_agendamento(&mut pausado, &[], agora, &fuso()),
            Ok(()),
            "pausado não calcula envio"
        );
        assert_eq!(pausado.proxima, 0);
    }

    #[test]
    fn agendamento_aceita_so_a_principal_e_as_contas_de_agente() {
        let com_conta = |conta: &str| -> Agendamento {
            serde_json::from_str(&format!(
                r#"{{"conta":"{conta}","conversa":"5511999999999@s.whatsapp.net","tipo":"texto","texto":"Aviso","repeticao":"unico","ativo":false}}"#
            ))
            .expect("JSON do teste")
        };
        let agentes = ["bot".to_owned(), "suporte".to_owned()];
        let agora = quando("2026-10-07 10:00");
        for conta in ["pessoal", "bot", "suporte"] {
            assert_eq!(
                validar_agendamento(&mut com_conta(conta), &agentes, agora, &fuso()),
                Ok(()),
                "{conta} recusada"
            );
        }
        for conta in ["inexistente", "agentes"] {
            assert_eq!(
                validar_agendamento(&mut com_conta(conta), &agentes, agora, &fuso()),
                Err(ErroAgenda::ContaDesconhecida),
                "{conta} aceita pelo agendador"
            );
        }
    }

    /// Envio atrasado demais sai como perdido, a falha tenta de novo e a nova tentativa respeita
    /// o horário original (o agendador com histórico é da Tarefa 5.2).
    #[test]
    fn execucao_atrasada_falha_e_horario_original() {
        let segunda_9h = em_g(semanal(&[1], "09:00"), "texto", "x");

        let mut perdido = segunda_9h.clone();
        perdido.proxima = quando("2026-09-28 01:00").as_second();
        match decidir_execucao(&perdido, 0, quando("2026-09-28 09:00"), &fuso()) {
            Execucao::Perdido { proxima, erro } => {
                assert_eq!(proxima, Some(quando("2026-10-05 09:00")));
                assert_eq!(erro, "perdido: não foi possível enviar em 28/09/2026 01:00");
            }
            outra => panic!("atrasado demais não sai: {outra:?}"),
        }

        let mut no_horario = segunda_9h.clone();
        no_horario.proxima = quando("2026-09-28 09:00").as_second();
        assert_eq!(
            decidir_execucao(&no_horario, 0, quando("2026-09-28 09:00"), &fuso()),
            Execucao::Enviar {
                proxima: Some(quando("2026-10-05 09:00")),
                previsto: quando("2026-09-28 09:00").as_second(),
            }
        );
        assert_eq!(
            nova_tentativa(quando("2026-09-28 09:00")),
            quando("2026-09-28 09:05"),
            "falha tenta de novo em 5 minutos"
        );

        // Na nova tentativa das 09:05, o horário original (09:00) continua valendo.
        let mut tentando = segunda_9h.clone();
        tentando.proxima = quando("2026-09-28 09:05").as_second();
        let original = quando("2026-09-28 09:00").as_second();
        assert_eq!(
            decidir_execucao(&tentando, original, quando("2026-09-28 09:05"), &fuso()),
            Execucao::Enviar {
                proxima: Some(quando("2026-10-05 09:00")),
                previsto: original,
            }
        );
        // Mais de 6 h depois do original: desiste e volta ao ciclo.
        assert!(matches!(
            decidir_execucao(&tentando, original, quando("2026-09-28 15:01"), &fuso()),
            Execucao::Perdido { proxima: Some(p), ref erro }
                if p == quando("2026-10-05 09:00") && erro.contains("perdido")
        ));

        // Envio único: depois de sair, não há próximo.
        let mut unico_vencido = em_g(unico("2026-09-28 08:59"), "texto", "x");
        unico_vencido.proxima = unico_vencido.data;
        assert_eq!(
            decidir_execucao(&unico_vencido, 0, quando("2026-09-28 09:00"), &fuso()),
            Execucao::Enviar {
                proxima: None,
                previsto: quando("2026-09-28 08:59").as_second(),
            }
        );
    }
}
