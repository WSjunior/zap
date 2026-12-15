//! Conexão da conta: o que a tela mostra a partir do estado do pareamento.

use qrcode::{Color, EcLevel, QrCode};

use zap_api::{CodigoPareamento, EstadoPareamento};

/// Como a pessoa escolheu conectar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Modo {
    Qr,
    Codigo,
}

/// O que ocupa a direita da tela.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Passo {
    /// O QR code foi pedido e ainda não chegou.
    EsperandoQr,
    Qr(String),
    QrVencido,
    Numero,
    /// Código na tela, com os segundos que faltam para vencer.
    Codigo(CodigoPareamento, i64),
    CodigoVencido(CodigoPareamento),
    /// O celular aceitou.
    Conectando,
}

/// O passo da tela em `agora` (segundos Unix). `trocando` volta ao campo do número com um código
/// ainda na tela.
pub(crate) fn passo(estado: &EstadoPareamento, modo: Modo, trocando: bool, agora: i64) -> Passo {
    if estado.confirmado {
        return Passo::Conectando;
    }
    match (modo, &estado.codigo) {
        (Modo::Qr, _) if estado.qr_vencido => Passo::QrVencido,
        (Modo::Qr, _) if estado.qr.is_empty() => Passo::EsperandoQr,
        (Modo::Qr, _) => Passo::Qr(estado.qr.clone()),
        (Modo::Codigo, Some(codigo)) if !trocando => {
            let resta = codigo.valido_ate - agora;
            if resta > 0 {
                Passo::Codigo(codigo.clone(), resta)
            } else {
                Passo::CodigoVencido(codigo.clone())
            }
        }
        (Modo::Codigo, _) => Passo::Numero,
    }
}

/// Número digitado, só com os dígitos; `None` enquanto falta parte dele.
pub(crate) fn numero_completo(digitado: &str) -> Option<String> {
    let digitos: String = digitado.chars().filter(char::is_ascii_digit).collect();
    // No Brasil, o país, o DDD e os oito ou nove dígitos; fora dele, o menor número que o
    // serviço aceita.
    let minimo = if digitos.starts_with("55") { 12 } else { 10 };
    (minimo..=15).contains(&digitos.len()).then_some(digitos)
}

/// "m:ss" de uma contagem em segundos.
pub(crate) fn minutos(segundos: i64) -> String {
    format!("{}:{:02}", segundos / 60, segundos % 60)
}

pub(crate) use crate::modelo::automacao::numero_legivel;

/// QR code em módulos: cada linha é a lista de faixas escuras (começo, tamanho).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Modulos {
    pub lado: usize,
    pub linhas: Vec<Vec<(usize, usize)>>,
}

/// Módulos do QR code de `texto`; `None` quando o texto não cabe num QR code.
pub(crate) fn modulos(texto: &str) -> Option<Modulos> {
    // O mesmo nível do WhatsApp Web: módulos maiores leem melhor na tela do que a correção alta.
    let codigo = QrCode::with_error_correction_level(texto, EcLevel::L).ok()?;
    let lado = codigo.width();
    let linhas = codigo.to_colors().chunks(lado).map(faixas).collect();
    Some(Modulos { lado, linhas })
}

/// Faixas escuras de uma linha: (começo, tamanho).
fn faixas(linha: &[Color]) -> Vec<(usize, usize)> {
    let mut inicio = 0;
    let mut faixas = Vec::new();
    for trecho in linha.chunk_by(PartialEq::eq) {
        if trecho[0] == Color::Dark {
            faixas.push((inicio, trecho.len()));
        }
        inicio += trecho.len();
    }
    faixas
}

#[cfg(test)]
mod testes {
    use super::*;

    const AGORA: i64 = 1_000;

    fn codigo() -> CodigoPareamento {
        CodigoPareamento {
            codigo: "ABCD-1234".to_owned(),
            telefone: "5511900000000".to_owned(),
            valido_ate: AGORA + 90,
        }
    }

    #[test]
    fn qr_code_espera_aparece_e_vence() {
        let mut e = EstadoPareamento::default();
        assert_eq!(passo(&e, Modo::Qr, false, AGORA), Passo::EsperandoQr);
        e.qr = "2@um".to_owned();
        assert_eq!(
            passo(&e, Modo::Qr, false, AGORA),
            Passo::Qr("2@um".to_owned())
        );
        e.qr.clear();
        e.qr_vencido = true;
        assert_eq!(passo(&e, Modo::Qr, false, AGORA), Passo::QrVencido);
    }

    #[test]
    fn codigo_conta_o_tempo_vence_e_deixa_trocar_o_numero() {
        let mut e = EstadoPareamento::default();
        assert_eq!(passo(&e, Modo::Codigo, false, AGORA), Passo::Numero);
        e.codigo = Some(codigo());
        assert_eq!(
            passo(&e, Modo::Codigo, false, AGORA),
            Passo::Codigo(codigo(), 90)
        );
        assert_eq!(
            passo(&e, Modo::Codigo, false, AGORA + 90),
            Passo::CodigoVencido(codigo())
        );
        assert_eq!(passo(&e, Modo::Codigo, true, AGORA), Passo::Numero);
    }

    #[test]
    fn celular_confirmado_vence_qualquer_modo() {
        let e = EstadoPareamento {
            confirmado: true,
            codigo: Some(codigo()),
            ..EstadoPareamento::default()
        };
        assert_eq!(passo(&e, Modo::Qr, false, AGORA), Passo::Conectando);
        assert_eq!(passo(&e, Modo::Codigo, true, AGORA), Passo::Conectando);
    }

    #[test]
    fn numero_pede_o_pais_e_o_ddd() {
        assert_eq!(
            numero_completo("+55 (11) 90000-0000"),
            Some("5511900000000".to_owned())
        );
        // Fixo, com oito dígitos depois do DDD.
        assert_eq!(
            numero_completo("+55 11 3000-0000"),
            Some("551130000000".to_owned())
        );
        // Brasil sem o DDD.
        assert_eq!(numero_completo("+55 90000-0000"), None);
        assert_eq!(numero_completo("+55 "), None);
        // Estados Unidos.
        assert_eq!(
            numero_completo("+1 212 555 0100"),
            Some("12125550100".to_owned())
        );
        assert_eq!(numero_completo("1234567890123456"), None);
    }

    #[test]
    fn contagem_em_minutos_e_segundos() {
        assert_eq!(minutos(180), "3:00");
        assert_eq!(minutos(65), "1:05");
        assert_eq!(minutos(9), "0:09");
    }

    #[test]
    fn numero_do_brasil_fica_separado() {
        assert_eq!(numero_legivel("5511900000000"), "+55 11 90000-0000");
        assert_eq!(numero_legivel("551130000000"), "+55 11 3000-0000");
        assert_eq!(numero_legivel("12125550100"), "+12125550100");
    }

    #[test]
    fn qr_code_tem_os_tres_cantos_e_margem_nenhuma() {
        // Versão 1 (21 módulos): o canto de cada localizador é uma faixa de 7.
        let m = modulos("ZAP").expect("cabe");
        assert_eq!(m.lado, 21);
        assert_eq!(m.linhas.len(), 21);
        assert_eq!(m.linhas[0].first(), Some(&(0, 7)));
        assert_eq!(m.linhas[0].last(), Some(&(14, 7)));
        assert_eq!(m.linhas[20].first(), Some(&(0, 7)));
        // Segunda linha: a borda, o vão e a borda do localizador.
        assert_eq!(m.linhas[1][..2], [(0, 1), (6, 1)]);
    }

    #[test]
    fn texto_grande_demais_nao_vira_qr_code() {
        assert_eq!(modulos(&"x".repeat(4_000)), None);
    }
}
