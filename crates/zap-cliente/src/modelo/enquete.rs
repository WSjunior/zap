//! Contagem dos votos de uma enquete, por opção.

use zap_api::{Enquete, Voto};

/// Uma opção com quem votou nela.
#[derive(Debug, PartialEq)]
pub(crate) struct Opcao {
    pub texto: String,
    pub votos: Vec<Voto>,
    pub minha: bool,
    /// Tamanho da barra: 1 na opção mais votada, 0 sem votos.
    pub barra: f32,
}

pub(crate) fn opcoes(enquete: &Enquete, votos: &[Voto], eu: &str) -> Vec<Opcao> {
    let mut lista: Vec<Opcao> = enquete
        .opcoes
        .iter()
        .map(|texto| {
            let votos: Vec<Voto> = votos
                .iter()
                .filter(|v| v.opcoes.contains(texto))
                .cloned()
                .collect();
            Opcao {
                texto: texto.clone(),
                minha: votos.iter().any(|v| v.votante == eu),
                votos,
                barra: 0.,
            }
        })
        .collect();
    let maior = lista.iter().map(|o| o.votos.len()).max().unwrap_or(0);
    if maior > 0 {
        for o in &mut lista {
            o.barra = o.votos.len() as f32 / maior as f32;
        }
    }
    lista
}

#[cfg(test)]
mod testes {
    use super::*;

    fn voto(votante: &str, opcoes: &[&str]) -> Voto {
        Voto {
            votante: votante.into(),
            opcoes: opcoes.iter().map(|o| (*o).to_owned()).collect(),
            ..Voto::default()
        }
    }

    fn enquete() -> Enquete {
        Enquete {
            pergunta: "Jogo domingo?".into(),
            opcoes: vec!["Sim".into(), "Não".into(), "Talvez".into()],
            multipla: false,
        }
    }

    #[test]
    fn barra_e_relativa_a_opcao_mais_votada() {
        let votos = [
            voto("ana", &["Sim"]),
            voto("bia", &["Sim"]),
            voto("caio", &["Não"]),
            voto("davi", &[]),
        ];
        let o = opcoes(&enquete(), &votos, "bia");
        assert_eq!(o.iter().map(|o| o.barra).collect::<Vec<_>>(), [1., 0.5, 0.]);
        assert_eq!(o[0].votos, votos[..2]);
        assert_eq!(
            o.iter().map(|o| o.minha).collect::<Vec<_>>(),
            [true, false, false]
        );
    }

    #[test]
    fn enquete_sem_votos_fica_com_as_barras_vazias() {
        let o = opcoes(&enquete(), &[], "bia");
        assert_eq!(o.iter().map(|o| o.barra).collect::<Vec<_>>(), [0., 0., 0.]);
    }
}
