//! Destino de envio: resolve o `--to` do `zap send` (JID, número ou nome) num contato conhecido,
//! e filtra os contatos para a busca do cliente.
//!
//! Os candidatos são os [`Contato`] do `zap-api`: JID, nome e número.

use std::collections::BTreeSet;

use thiserror::Error;

use zap_api::Contato;

use crate::texto::normalizar;

/// Falha ao resolver o destino.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum ErroDestino {
    /// Entrada vazia (ou só espaços).
    #[error("destino vazio")]
    Vazio,
    /// Nenhum contato conhecido casa com a entrada.
    #[error("destino não encontrado nas conversas e contatos conhecidos")]
    NaoEncontrado,
    /// Mais de uma pessoa casa com a entrada; leva os candidatos, na ordem da lista.
    #[error("{}", texto_ambiguo(.0))]
    Ambiguo(Vec<Contato>),
}

/// Resolve a entrada, em ordem: JID completo, número (com e sem o nono dígito) e nome exato,
/// sem diferenciar acento e maiúscula.
///
/// JID desconhecido é aceito como está. A ordem de `conhecidos` importa: em duplicidade de JID
/// ou de número, vale o primeiro (a conversa `@lid` antes do contato `@s.whatsapp.net`).
///
/// # Errors
///
/// [`ErroDestino::Vazio`] para entrada vazia, [`ErroDestino::NaoEncontrado`] quando nada casa e
/// [`ErroDestino::Ambiguo`] quando casa mais de uma pessoa.
pub fn resolver(entrada: &str, conhecidos: &[Contato]) -> Result<Contato, ErroDestino> {
    let entrada = entrada.trim();
    if entrada.is_empty() {
        return Err(ErroDestino::Vazio);
    }
    if entrada.contains('@') {
        let achado = conhecidos.iter().find(|c| c.jid == entrada);
        return Ok(achado.cloned().unwrap_or_else(|| Contato {
            jid: entrada.to_owned(),
            ..Contato::default()
        }));
    }
    // A comparação usa a lista inteira; a deduplicação vem depois, só entre os achados, para
    // que o nome da agenda (no JID do telefone) ache a pessoa cuja conversa é `@lid`.
    let achados: Vec<&Contato> = match so_digitos(entrada) {
        Some(numero) => {
            let variantes = variantes_numero(&numero);
            conhecidos
                .iter()
                .filter(|c| !c.numero.is_empty() && variantes.contains(&c.numero))
                .collect()
        }
        None => {
            let alvo = normalizar(entrada);
            conhecidos
                .iter()
                .filter(|c| !c.nome.is_empty() && normalizar(&c.nome) == alvo)
                .collect()
        }
    };
    unico(deduplicar(achados))
}

/// Devolve os contatos cujo nome contém `q` (sem diferenciar acento e maiúscula) ou cujo
/// número contém os dígitos de `q` (a partir de três), sem repetir JID, até `limite`. `q` vazio
/// devolve os primeiros.
pub fn filtrar(q: &str, contatos: &[Contato], limite: usize) -> Vec<Contato> {
    let nq = normalizar(q);
    let digitos: String = q.chars().filter(char::is_ascii_digit).collect();
    let mut vistos = BTreeSet::new();
    let mut saida = Vec::new();
    for c in contatos {
        if saida.len() >= limite {
            break;
        }
        if vistos.contains(&c.jid) {
            continue;
        }
        let por_nome = nq.is_empty() || normalizar(&c.nome).contains(&nq);
        let por_numero = digitos.len() >= 3 && c.numero.contains(&digitos);
        if por_nome || por_numero {
            vistos.insert(c.jid.clone());
            saida.push(c.clone());
        }
    }
    saida
}

fn unico(mut achados: Vec<Contato>) -> Result<Contato, ErroDestino> {
    match achados.len() {
        0 => Err(ErroDestino::NaoEncontrado),
        1 => Ok(achados.remove(0)),
        _ => Err(ErroDestino::Ambiguo(achados)),
    }
}

/// Remove repetições por JID e por número (a mesma pessoa em `@lid` e `@s.whatsapp.net`).
fn deduplicar(achados: Vec<&Contato>) -> Vec<Contato> {
    let mut vistos_jid = BTreeSet::new();
    let mut vistos_numero = BTreeSet::new();
    let mut saida = Vec::new();
    for c in achados {
        if vistos_jid.contains(&c.jid)
            || (!c.numero.is_empty() && vistos_numero.contains(&c.numero))
        {
            continue;
        }
        vistos_jid.insert(c.jid.clone());
        if !c.numero.is_empty() {
            vistos_numero.insert(c.numero.clone());
        }
        saida.push(c.clone());
    }
    saida
}

/// Devolve os dígitos se a entrada for um telefone (só dígitos, `+`, espaço, `-` e
/// parênteses), com pelo menos oito dígitos.
fn so_digitos(entrada: &str) -> Option<String> {
    let mut digitos = String::new();
    for c in entrada.chars() {
        match c {
            '0'..='9' => digitos.push(c),
            '+' | ' ' | '-' | '(' | ')' => {}
            _ => return None,
        }
    }
    (digitos.len() >= 8).then_some(digitos)
}

/// Cobre o nono dígito brasileiro: celular com e sem o 9 depois do DDD.
fn variantes_numero(numero: &str) -> BTreeSet<String> {
    let mut variantes = BTreeSet::from([numero.to_owned()]);
    if numero.starts_with("55") {
        if numero.len() == 13 && numero.as_bytes()[4] == b'9' {
            variantes.insert(format!("{}{}", &numero[..4], &numero[5..]));
        }
        if numero.len() == 12 {
            variantes.insert(format!("{}9{}", &numero[..4], &numero[4..]));
        }
    }
    variantes
}

fn texto_ambiguo(candidatos: &[Contato]) -> String {
    let mut texto = String::from("destino ambíguo; use o JID de um destes:");
    for c in candidatos {
        texto.push_str(&format!("\n  {}\t{}", c.jid, c.nome));
    }
    texto
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contato(jid: &str, nome: &str, numero: &str) -> Contato {
        Contato {
            jid: jid.to_owned(),
            nome: nome.to_owned(),
            numero: numero.to_owned(),
            ..Default::default()
        }
    }

    fn conhecidos() -> Vec<Contato> {
        vec![
            contato("120363000000000000@g.us", "Teste", ""),
            contato("1203@g.us", "Família", ""),
            contato("1204@g.us", "Família", ""),
            contato("999@lid", "João Silva", "556299990000"),
            contato("556299990000@s.whatsapp.net", "João Silva", "556299990000"),
            contato("5511988887777@s.whatsapp.net", "Ana", "5511988887777"),
        ]
    }

    #[test]
    fn jid_direto() {
        let c = resolver("1203@g.us", &conhecidos()).expect("JID direto");
        assert_eq!(c.jid, "1203@g.us");
        let c = resolver("777@s.whatsapp.net", &conhecidos())
            .expect("JID desconhecido deve ser aceito como está");
        assert_eq!(c.jid, "777@s.whatsapp.net");
    }

    #[test]
    fn nome_sem_acento_e_maiuscula() {
        let c = resolver("  teste ", &conhecidos()).expect("nome");
        assert_eq!(c.jid, "120363000000000000@g.us");
    }

    #[test]
    fn mesma_pessoa_lid_e_contato_nao_e_ambigua() {
        let c = resolver("joao silva", &conhecidos())
            .expect("mesma pessoa em @lid e @s.whatsapp.net não pode ser ambígua");
        assert_eq!(
            c.jid, "999@lid",
            "deveria ficar o primeiro candidato (conversa)"
        );
    }

    #[test]
    fn nome_da_agenda_com_conversa_lid_com_push_name_diferente() {
        let cs = vec![
            contato("999@lid", "Jão", "556299990000"),
            contato("556299990000@s.whatsapp.net", "João Silva", "556299990000"),
        ];
        let c = resolver("João Silva", &cs).expect("nome da agenda deve achar a pessoa");
        assert_eq!(c.numero, "556299990000");
        let c = resolver("Jão", &cs).expect("push name deve achar a conversa");
        assert_eq!(c.jid, "999@lid");
    }

    #[test]
    fn nome_ambiguo() {
        match resolver("familia", &conhecidos()) {
            Err(ErroDestino::Ambiguo(candidatos)) => assert_eq!(candidatos.len(), 2),
            outro => panic!("esperava ambiguidade com 2 candidatos, veio {outro:?}"),
        }
    }

    #[test]
    fn numero_com_e_sem_nono_digito() {
        let c = resolver("+55 (62) 99999-0000", &conhecidos()).expect("número com nono dígito");
        assert_eq!(c.numero, "556299990000");
        let c = resolver("551188887777", &conhecidos()).expect("número sem nono dígito");
        assert_eq!(c.jid, "5511988887777@s.whatsapp.net");
    }

    #[test]
    fn inexistente() {
        assert_eq!(
            resolver("Fulano", &conhecidos()),
            Err(ErroDestino::NaoEncontrado)
        );
        assert_eq!(
            resolver("5500000000000", &conhecidos()),
            Err(ErroDestino::NaoEncontrado),
            "número desconhecido"
        );
        assert!(
            resolver("", &conhecidos()).is_err(),
            "destino vazio deveria falhar"
        );
    }

    #[test]
    fn filtrar_por_nome_numero_e_limite() {
        let achados = filtrar("jo", &conhecidos(), 10);
        let jids: Vec<&str> = achados.iter().map(|c| c.jid.as_str()).collect();
        assert_eq!(jids, ["999@lid", "556299990000@s.whatsapp.net"], "por nome");
        let achados = filtrar("88887", &conhecidos(), 10);
        assert_eq!(achados.len(), 1, "por número");
        assert_eq!(achados[0].nome, "Ana");
        assert_eq!(filtrar("", &conhecidos(), 2).len(), 2, "vazio com limite");
    }

    #[test]
    fn texto_do_erro_ambiguo_lista_os_jids() {
        let erro = ErroDestino::Ambiguo(vec![
            contato("1203@g.us", "Família", ""),
            contato("1204@g.us", "Família", ""),
        ]);
        assert_eq!(
            erro.to_string(),
            "destino ambíguo; use o JID de um destes:\n  1203@g.us\tFamília\n  1204@g.us\tFamília"
        );
    }
}
