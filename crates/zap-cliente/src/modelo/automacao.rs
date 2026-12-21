//! Listas de conversas das Configurações (as permitidas, os autorizados e os grupos da conta de
//! agente): a busca de quem incluir, o nome e a segunda linha de cada uma.

use std::collections::HashMap;

use zap_api::Contato;

use crate::modelo::lista::{contato_digitado, normalizar};

/// Até quantas conversas a busca oferece.
const MAX_CANDIDATOS: usize = 30;

/// O que uma lista aceita.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Alvo {
    /// Pessoas e grupos (as conversas permitidas).
    Conversas,
    /// Só pessoas (quem pode pedir ao agente).
    Pessoas,
    /// Só grupos (onde a menção vale como pedido).
    Grupos,
}

/// Conversas que a busca oferece para uma lista: as encontradas que casam com o termo, são do
/// `alvo` e ainda não estão na lista e, antes delas, o número digitado com DDI e DDD (que não vale
/// na lista de grupos).
pub(crate) fn candidatos(
    termo: &str,
    encontrados: &[Contato],
    escolhidos: &[String],
    alvo: Alvo,
) -> Vec<Contato> {
    let t = normalizar(termo.trim());
    if t.is_empty() {
        return Vec::new();
    }
    let livre = |jid: &str| !escolhidos.iter().any(|e| e == jid);
    let do_alvo = |jid: &str| match alvo {
        Alvo::Conversas => true,
        Alvo::Pessoas => jid.ends_with("@s.whatsapp.net"),
        Alvo::Grupos => jid.ends_with("@g.us"),
    };
    let mut saida = Vec::new();
    if alvo != Alvo::Grupos {
        saida.extend(contato_digitado(termo).filter(|c| livre(&c.jid)));
    }
    let digitos: String = t.chars().filter(char::is_ascii_digit).collect();
    let casam: Vec<Contato> = encontrados
        .iter()
        .filter(|c| {
            do_alvo(&c.jid)
                && livre(&c.jid)
                && !saida.iter().any(|s| s.jid == c.jid)
                && (normalizar(&c.nome).contains(&t)
                    || (!digitos.is_empty() && c.numero.contains(&digitos)))
        })
        .cloned()
        .collect();
    saida.extend(casam);
    saida.truncate(MAX_CANDIDATOS);
    saida
}

/// Nome de uma conversa das listas: o dos contatos conhecidos ou o número.
pub(crate) fn nome_de(jid: &str, conhecidos: &HashMap<String, Contato>) -> String {
    match conhecidos.get(jid) {
        Some(c) if !c.nome.is_empty() => c.nome.clone(),
        _ => jid.split('@').next().unwrap_or_default().to_owned(),
    }
}

/// Segunda linha de uma conversa das listas: "Grupo" ou o número com `+`.
pub(crate) fn detalhe_de(jid: &str) -> String {
    if jid.ends_with("@g.us") {
        "Grupo".into()
    } else {
        numero_legivel(jid.split('@').next().unwrap_or_default())
    }
}

/// Número com DDI no formato do mock: "+55 11 90000-1202" no Brasil, "+<dígitos>" fora dele.
pub(crate) fn numero_legivel(digitos: &str) -> String {
    let brasil = digitos.starts_with("55")
        && matches!(digitos.len(), 12 | 13)
        && digitos.chars().all(|c| c.is_ascii_digit());
    if !brasil {
        return format!("+{digitos}");
    }
    let (ddd, resto) = digitos[2..].split_at(2);
    let (inicio, fim) = resto.split_at(resto.len() - 4);
    format!("+55 {ddd} {inicio}-{fim}")
}

#[cfg(test)]
mod testes {
    use super::*;

    fn contato(jid: &str, nome: &str, numero: &str) -> Contato {
        Contato {
            jid: jid.into(),
            nome: nome.into(),
            numero: numero.into(),
            ..Default::default()
        }
    }

    #[test]
    fn candidatos_casam_nome_e_numero_sem_os_ja_escolhidos() {
        let achados = [
            contato("5511@s.whatsapp.net", "Luana Prado", "5511"),
            contato("1@g.us", "Lucas e Bia", ""),
            contato("5512@s.whatsapp.net", "Luiz", "5512"),
            contato("5513@s.whatsapp.net", "Ana", "5513"),
        ];
        let nomes = |v: Vec<Contato>| v.into_iter().map(|c| c.nome).collect::<Vec<_>>();
        assert_eq!(
            nomes(candidatos(
                "lu",
                &achados,
                &["5512@s.whatsapp.net".into()],
                Alvo::Conversas
            )),
            ["Luana Prado", "Lucas e Bia"]
        );
        // Quem pode pedir ao agente é sempre uma pessoa; os grupos têm lista própria.
        assert_eq!(
            nomes(candidatos("lu", &achados, &[], Alvo::Pessoas)),
            ["Luana Prado", "Luiz"]
        );
        assert_eq!(
            nomes(candidatos("lu", &achados, &[], Alvo::Grupos)),
            ["Lucas e Bia"]
        );
        assert!(candidatos("  ", &achados, &[], Alvo::Conversas).is_empty());
    }

    #[test]
    fn numero_digitado_vira_a_primeira_opcao() {
        let c = candidatos("+55 (11) 90000-3101", &[], &[], Alvo::Pessoas);
        assert_eq!(
            c,
            [contato(
                "5511900003101@s.whatsapp.net",
                "5511900003101",
                "5511900003101"
            )]
        );
        // Curto demais, começando por zero, já escolhido ou na lista de grupos não vira opção.
        assert!(candidatos("123456789", &[], &[], Alvo::Conversas).is_empty());
        assert!(candidatos("05511900003101", &[], &[], Alvo::Conversas).is_empty());
        assert!(
            candidatos(
                "5511900003101",
                &[],
                &["5511900003101@s.whatsapp.net".into()],
                Alvo::Conversas
            )
            .is_empty()
        );
        assert!(candidatos("5511900003101", &[], &[], Alvo::Grupos).is_empty());
    }

    #[test]
    fn nome_e_detalhe_das_listas() {
        let conhecidos = HashMap::from([(
            "5511@s.whatsapp.net".to_owned(),
            contato("5511@s.whatsapp.net", "Ana", "5511"),
        )]);
        assert_eq!(nome_de("5511@s.whatsapp.net", &conhecidos), "Ana");
        assert_eq!(nome_de("5599@s.whatsapp.net", &conhecidos), "5599");
        assert_eq!(detalhe_de("1@g.us"), "Grupo");
        assert_eq!(
            detalhe_de("5511900001202@s.whatsapp.net"),
            "+55 11 90000-1202"
        );
        assert_eq!(
            detalhe_de("551133334444@s.whatsapp.net"),
            "+55 11 3333-4444"
        );
        assert_eq!(detalhe_de("14155550100@s.whatsapp.net"), "+14155550100");
    }
}
