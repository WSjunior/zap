//! Datas como o WhatsApp Web mostra na lista e nos separadores da conversa.

use jiff::{Timestamp, tz::TimeZone};

/// Rótulo da hora da última mensagem na lista de conversas: hora de hoje, "Ontem",
/// dia da semana nos últimos 7 dias, ou a data.
pub(crate) fn rotulo_da_lista(em: i64, agora: Timestamp, fuso: &TimeZone) -> String {
    let Ok(quando) = Timestamp::from_second(em) else {
        return String::new();
    };
    let quando = quando.to_zoned_datetime(fuso.clone());
    let hoje = agora.to_zoned_datetime(fuso.clone()).date();
    let dia = quando.date();
    let dias = (hoje - dia).get_days();
    match dias {
        0 => format!("{:02}:{:02}", quando.hour(), quando.minute()),
        1 => "Ontem".into(),
        2..=6 => DIAS_DA_SEMANA[dia.weekday().to_monday_zero_offset() as usize].into(),
        _ => format!("{:02}/{:02}/{}", dia.day(), dia.month(), dia.year()),
    }
}

/// Hora "HH:MM" no fuso.
pub(crate) fn hora(em: i64, fuso: &TimeZone) -> String {
    Timestamp::from_second(em)
        .map(|t| {
            let z = t.to_zoned_datetime(fuso.clone());
            format!("{:02}:{:02}", z.hour(), z.minute())
        })
        .unwrap_or_default()
}

/// Dias corridos entre a data de `em` e a de `agora` no fuso (0 = hoje).
pub(crate) fn dias_atras(em: i64, agora: Timestamp, fuso: &TimeZone) -> i64 {
    let Ok(quando) = Timestamp::from_second(em) else {
        return 0;
    };
    let hoje = agora.to_zoned_datetime(fuso.clone()).date();
    let dia = quando.to_zoned_datetime(fuso.clone()).date();
    i64::from((hoje - dia).get_days())
}

/// Chave do dia (aaaammdd) para agrupar mensagens.
pub(crate) fn chave_dia(em: i64, fuso: &TimeZone) -> i32 {
    Timestamp::from_second(em)
        .map(|t| {
            let d = t.to_zoned_datetime(fuso.clone()).date();
            i32::from(d.year()) * 10000 + i32::from(d.month()) * 100 + i32::from(d.day())
        })
        .unwrap_or_default()
}

/// O texto com a primeira letra maiúscula.
pub(crate) fn maiuscula(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|p| p.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// Nome do dia da semana de `em` no fuso: "segunda-feira".
pub(crate) fn dia_da_semana(em: i64, fuso: &TimeZone) -> &'static str {
    Timestamp::from_second(em)
        .map(|t| {
            let w = t.to_zoned_datetime(fuso.clone()).date().weekday();
            DIAS_DA_SEMANA[w.to_monday_zero_offset() as usize]
        })
        .unwrap_or_default()
}

pub(crate) fn data_curta(em: i64, fuso: &TimeZone) -> String {
    Timestamp::from_second(em)
        .map(|t| {
            let d = t.to_zoned_datetime(fuso.clone()).date();
            format!("{:02}/{:02}/{}", d.day(), d.month(), d.year())
        })
        .unwrap_or_default()
}

/// Separador de dia dentro da conversa: "Hoje", "Ontem", dia da semana, data.
pub(crate) fn rotulo_dia(em: i64, agora: Timestamp, fuso: &TimeZone) -> String {
    match dias_atras(em, agora, fuso) {
        ..=0 => "Hoje".into(),
        1 => "Ontem".into(),
        2..=6 => maiuscula(dia_da_semana(em, fuso)),
        _ => data_curta(em, fuso),
    }
}

/// "visto por último hoje às 14:07" (subtítulo do cabeçalho da conversa).
pub(crate) fn visto_por_ultimo(em: i64, agora: Timestamp, fuso: &TimeZone) -> String {
    let h = hora(em, fuso);
    match dias_atras(em, agora, fuso) {
        ..=0 => format!("visto por último hoje às {h}"),
        1 => format!("visto por último ontem às {h}"),
        _ => format!("visto por último em {} às {h}", data_curta(em, fuso)),
    }
}

/// "Hoje às 13:01" (topo do visualizador de mídia, dados da mensagem).
pub(crate) fn dia_e_hora(em: i64, agora: Timestamp, fuso: &TimeZone) -> String {
    format!("{} às {}", rotulo_dia(em, agora, fuso), hora(em, fuso))
}

const DIAS_DA_SEMANA: [&str; 7] = [
    "segunda-feira",
    "terça-feira",
    "quarta-feira",
    "quinta-feira",
    "sexta-feira",
    "sábado",
    "domingo",
];

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn separador_de_dia_e_visto_por_ultimo() {
        let f = fuso();
        assert_eq!(
            rotulo_dia(
                instante("2026-12-13T08:00:00-03:00[America/Sao_Paulo]"),
                agora(),
                &f
            ),
            "Hoje"
        );
        assert_eq!(
            rotulo_dia(
                instante("2026-12-12T23:59:00-03:00[America/Sao_Paulo]"),
                agora(),
                &f
            ),
            "Ontem"
        );
        assert_eq!(
            rotulo_dia(
                instante("2026-12-10T10:00:00-03:00[America/Sao_Paulo]"),
                agora(),
                &f
            ),
            "Quinta-feira"
        );
        assert_eq!(
            rotulo_dia(
                instante("2026-11-01T10:00:00-03:00[America/Sao_Paulo]"),
                agora(),
                &f
            ),
            "01/11/2026"
        );
        assert_eq!(
            visto_por_ultimo(
                instante("2026-12-12T21:05:00-03:00[America/Sao_Paulo]"),
                agora(),
                &f
            ),
            "visto por último ontem às 21:05"
        );
    }

    fn fuso() -> TimeZone {
        TimeZone::get("America/Sao_Paulo").unwrap()
    }

    fn instante(texto: &str) -> i64 {
        texto
            .parse::<jiff::ZonedDateTime>()
            .unwrap()
            .timestamp()
            .as_second()
    }

    fn agora() -> Timestamp {
        "2026-12-13T15:00:00-03:00[America/Sao_Paulo]"
            .parse::<jiff::ZonedDateTime>()
            .unwrap()
            .timestamp()
    }

    #[test]
    fn hoje_mostra_a_hora() {
        assert_eq!(
            rotulo_da_lista(
                instante("2026-12-13T08:05:00-03:00[America/Sao_Paulo]"),
                agora(),
                &fuso()
            ),
            "08:05"
        );
    }

    #[test]
    fn ontem_e_semana_e_data() {
        assert_eq!(
            rotulo_da_lista(
                instante("2026-12-12T23:59:00-03:00[America/Sao_Paulo]"),
                agora(),
                &fuso()
            ),
            "Ontem"
        );
        assert_eq!(
            rotulo_da_lista(
                instante("2026-12-09T10:00:00-03:00[America/Sao_Paulo]"),
                agora(),
                &fuso()
            ),
            "quarta-feira"
        );
        assert_eq!(
            rotulo_da_lista(
                instante("2026-12-01T10:00:00-03:00[America/Sao_Paulo]"),
                agora(),
                &fuso()
            ),
            "01/12/2026"
        );
    }
}
