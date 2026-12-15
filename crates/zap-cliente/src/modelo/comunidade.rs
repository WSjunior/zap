//! Painel da comunidade: o Avisos primeiro e os grupos pela última mensagem, com a prévia
//! "Autor: texto" do mock.

use crate::api::Conversa;
use crate::modelo::lista::previa;

/// Avisos primeiro; depois os grupos da mensagem mais recente para a mais antiga.
pub(crate) fn ordenar(mut grupos: Vec<Conversa>) -> Vec<Conversa> {
    grupos.sort_by(|a, b| {
        b.eh_avisos
            .cmp(&a.eh_avisos)
            .then(b.ultima_em.cmp(&a.ultima_em))
    });
    grupos
}

/// Prévia da linha: "Você: texto", "Autor: texto" ou só o texto.
pub(crate) fn previa_linha(c: &Conversa) -> String {
    let p = previa(c);
    let autor = if c.ultima_de_mim && c.ultima_em > 0 {
        Some("Você".to_owned())
    } else {
        p.autor
    };
    match autor {
        Some(a) if !p.texto.is_empty() => format!("{a}: {}", p.texto),
        _ => p.texto,
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    fn grupo(nome: &str, em: i64, avisos: bool) -> Conversa {
        Conversa {
            jid: format!("{nome}@g.us"),
            nome: nome.into(),
            tipo: "grupo".into(),
            ultima_em: em,
            eh_avisos: avisos,
            ..Default::default()
        }
    }

    #[test]
    fn avisos_primeiro_e_depois_os_mais_recentes() {
        let v = ordenar(vec![
            grupo("Portaria", 100, false),
            grupo("Obras", 300, false),
            grupo("Avisos", 50, true),
            grupo("Festa", 10, false),
        ]);
        let nomes: Vec<&str> = v.iter().map(|c| c.nome.as_str()).collect();
        assert_eq!(nomes, ["Avisos", "Obras", "Portaria", "Festa"]);
    }

    #[test]
    fn previa_com_autor_ou_voce() {
        let mut c = grupo("Obras", 1, false);
        c.ultima_texto = "Amanhã a água volta às 14h".into();
        c.ultima_autor = "Márcio Pereira".into();
        assert_eq!(previa_linha(&c), "Márcio: Amanhã a água volta às 14h");
        c.ultima_de_mim = true;
        c.ultima_texto = "Levo o bolo".into();
        assert_eq!(previa_linha(&c), "Você: Levo o bolo");
        let vazio = grupo("Novo", 0, false);
        assert_eq!(previa_linha(&vazio), "");
    }
}
