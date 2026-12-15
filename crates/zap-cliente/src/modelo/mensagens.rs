//! Linhas da conversa: separadores de dia, aviso de não lidas e balões agrupados por autor
//! (lev. §6 Balões: cauda só no primeiro balão do bloco, 2 px dentro do bloco, 12 px no fim).

use jiff::{Timestamp, tz::TimeZone};

use crate::api::Mensagem;
use crate::datas::{chave_dia, rotulo_dia};
use crate::modelo::album::agrupar;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Linha {
    Dia(String),
    NaoLidas(usize),
    Mensagem {
        indice: usize,
        /// Primeira do bloco do mesmo autor: leva cauda e, em grupo, o nome.
        primeira: bool,
        /// Última do bloco: espaço maior embaixo.
        ultima: bool,
    },
    /// Fotos e vídeos mandados juntos, num balão só.
    Album {
        indices: Vec<usize>,
        primeira: bool,
        ultima: bool,
    },
    Sistema(usize),
    /// Topo do histórico deste computador: pedir as mensagens anteriores ao celular.
    DoCelular,
}

pub(crate) fn mesmo_autor(a: &Mensagem, b: &Mensagem) -> bool {
    a.de_mim == b.de_mim && (a.de_mim || a.remetente == b.remetente)
}

/// Monta as linhas a partir das mensagens em ordem crescente. `primeira_nao_lida` é o índice da
/// primeira mensagem não lida quando a conversa foi aberta.
pub(crate) fn montar(
    mensagens: &[Mensagem],
    primeira_nao_lida: Option<usize>,
    agora: Timestamp,
    fuso: &TimeZone,
) -> Vec<Linha> {
    let grupos = agrupar(mensagens, primeira_nao_lida);
    let com_aviso = |grupo: &[usize]| primeira_nao_lida.filter(|primeira| grupo.contains(primeira));
    let mut linhas = Vec::with_capacity(grupos.len() + 8);
    let mut dia_anterior = None;
    let mut anterior: Option<&Mensagem> = None;
    for (g, grupo) in grupos.iter().enumerate() {
        let m = &mensagens[grupo[0]];
        let dia = chave_dia(m.em, fuso);
        let novo_dia = dia_anterior != Some(dia);
        if novo_dia {
            linhas.push(Linha::Dia(rotulo_dia(m.em, agora, fuso)));
            dia_anterior = Some(dia);
        }
        let aviso = com_aviso(grupo);
        if let Some(i) = aviso {
            let recebidas = mensagens[i..].iter().filter(|m| !m.de_mim).count();
            linhas.push(Linha::NaoLidas(recebidas));
        }
        if m.tipo == "sistema" {
            linhas.push(Linha::Sistema(grupo[0]));
            anterior = None;
            continue;
        }
        let primeira = novo_dia || aviso.is_some() || anterior.is_none_or(|a| !mesmo_autor(a, m));
        anterior = Some(m);
        let ultima = grupos.get(g + 1).is_none_or(|seguinte| {
            let s = &mensagens[seguinte[0]];
            s.tipo == "sistema"
                || !mesmo_autor(m, s)
                || chave_dia(s.em, fuso) != dia
                || com_aviso(seguinte).is_some()
        });
        linhas.push(if grupo.len() > 1 {
            Linha::Album {
                indices: grupo.clone(),
                primeira,
                ultima,
            }
        } else {
            Linha::Mensagem {
                indice: grupo[0],
                primeira,
                ultima,
            }
        });
    }
    linhas
}

/// Posição da linha que mostra a mensagem `indice`.
pub(crate) fn linha_da_mensagem(linhas: &[Linha], indice: usize) -> Option<usize> {
    linhas.iter().position(|l| match l {
        Linha::Mensagem { indice: i, .. } | Linha::Sistema(i) => *i == indice,
        Linha::Album { indices, .. } => indices.contains(&indice),
        _ => false,
    })
}

/// A partir de que linha a lista mudou.
pub(crate) fn primeira_mudanca(antes: &[Linha], depois: &[Linha]) -> usize {
    antes.iter().zip(depois).take_while(|(a, d)| a == d).count()
}

/// Índice da primeira não lida: as `nao_lidas` últimas mensagens recebidas.
pub(crate) fn primeira_nao_lida(mensagens: &[Mensagem], nao_lidas: usize) -> Option<usize> {
    if nao_lidas == 0 {
        return None;
    }
    let mut restantes = nao_lidas;
    for (i, m) in mensagens.iter().enumerate().rev() {
        if !m.de_mim {
            restantes -= 1;
            if restantes == 0 {
                return Some(i);
            }
        }
    }
    mensagens.iter().position(|m| !m.de_mim)
}

/// Mescla uma página mais antiga (ordem decrescente, como a API devolve) no início.
pub(crate) fn mesclar_antigas(atuais: &mut Vec<Mensagem>, pagina_desc: Vec<Mensagem>) -> usize {
    let mut novas: Vec<Mensagem> = pagina_desc
        .into_iter()
        .rev()
        .filter(|m| !atuais.iter().any(|a| a.id == m.id))
        .collect();
    let n = novas.len();
    novas.append(atuais);
    *atuais = novas;
    n
}

/// Insere ou atualiza uma mensagem vinda por evento, mantendo a ordem por `em` e `seq`.
pub(crate) fn inserir(mensagens: &mut Vec<Mensagem>, m: Mensagem) {
    if let Some(existente) = mensagens.iter_mut().find(|x| x.id == m.id) {
        *existente = m;
        return;
    }
    let pos = mensagens
        .iter()
        .rposition(|x| (x.em, x.seq) <= (m.em, m.seq))
        .map_or(0, |p| p + 1);
    mensagens.insert(pos, m);
}

#[cfg(test)]
mod testes {
    use super::*;

    fn fuso() -> TimeZone {
        TimeZone::get("America/Sao_Paulo").unwrap()
    }

    fn agora() -> Timestamp {
        Timestamp::from_second(1_765_650_000).unwrap()
    }

    fn msg(id: &str, em: i64, de_mim: bool, remetente: &str) -> Mensagem {
        Mensagem {
            id: id.into(),
            seq: em,
            em,
            de_mim,
            remetente: remetente.into(),
            tipo: "texto".into(),
            ..Default::default()
        }
    }

    #[test]
    fn agrupa_por_autor_e_separa_por_dia() {
        let base = 1_765_640_000;
        let ms = vec![
            msg("a", base, false, "x"),
            msg("b", base + 10, false, "x"),
            msg("c", base + 20, true, ""),
            msg("d", base + 86_400, true, ""),
        ];
        let l = montar(&ms, None, agora(), &fuso());
        assert!(matches!(l[0], Linha::Dia(_)));
        assert_eq!(
            l[1],
            Linha::Mensagem {
                indice: 0,
                primeira: true,
                ultima: false
            }
        );
        assert_eq!(
            l[2],
            Linha::Mensagem {
                indice: 1,
                primeira: false,
                ultima: true
            }
        );
        assert_eq!(
            l[3],
            Linha::Mensagem {
                indice: 2,
                primeira: true,
                ultima: true
            }
        );
        assert!(matches!(l[4], Linha::Dia(_)));
        assert_eq!(
            l[5],
            Linha::Mensagem {
                indice: 3,
                primeira: true,
                ultima: true
            }
        );
    }

    fn foto(id: &str, em: i64, album: &str) -> Mensagem {
        Mensagem {
            tipo: "imagem".into(),
            album: album.into(),
            ..msg(id, em, false, "x")
        }
    }

    #[test]
    fn album_e_uma_linha_no_meio_do_bloco() {
        let base = 1_765_640_000;
        let ms = vec![
            msg("a", base, false, "x"),
            foto("b", base + 1, "A"),
            foto("c", base + 2, "A"),
            msg("d", base + 3, false, "x"),
        ];
        let l = montar(&ms, None, agora(), &fuso());
        assert_eq!(
            l[1..],
            [
                Linha::Mensagem {
                    indice: 0,
                    primeira: true,
                    ultima: false
                },
                Linha::Album {
                    indices: vec![1, 2],
                    primeira: false,
                    ultima: false
                },
                Linha::Mensagem {
                    indice: 3,
                    primeira: false,
                    ultima: true
                },
            ]
        );
        assert_eq!(linha_da_mensagem(&l, 2), Some(2));
        assert_eq!(linha_da_mensagem(&l, 3), Some(3));
    }

    #[test]
    fn aviso_de_nao_lidas_no_meio_do_album_fica_antes_dele() {
        let base = 1_765_640_000;
        let ms = vec![
            msg("a", base, false, "x"),
            foto("b", base + 1, "A"),
            foto("c", base + 2, "A"),
        ];
        let l = montar(&ms, Some(2), agora(), &fuso());
        assert_eq!(l[2], Linha::NaoLidas(1));
        assert_eq!(
            l[3],
            Linha::Album {
                indices: vec![1, 2],
                primeira: true,
                ultima: true
            }
        );
    }

    #[test]
    fn foto_que_entra_no_album_muda_so_a_linha_dele() {
        let base = 1_765_640_000;
        let mut ms = vec![
            msg("a", base, true, ""),
            foto("b", base + 1, "A"),
            foto("c", base + 2, "A"),
        ];
        let antes = montar(&ms, None, agora(), &fuso());
        ms.push(foto("d", base + 3, "A"));
        let depois = montar(&ms, None, agora(), &fuso());
        assert_eq!(primeira_mudanca(&antes, &depois), 2);
        assert_eq!(primeira_mudanca(&depois, &depois), 3);
    }

    #[test]
    fn aviso_de_nao_lidas_quebra_o_bloco() {
        let base = 1_765_640_000;
        let ms = vec![msg("a", base, false, "x"), msg("b", base + 5, false, "x")];
        let i = primeira_nao_lida(&ms, 1);
        assert_eq!(i, Some(1));
        let l = montar(&ms, i, agora(), &fuso());
        assert_eq!(l[2], Linha::NaoLidas(1));
        assert_eq!(
            l[3],
            Linha::Mensagem {
                indice: 1,
                primeira: true,
                ultima: true
            }
        );
    }

    #[test]
    fn aviso_de_nao_lidas_nao_conta_as_minhas() {
        let base = 1_765_640_000;
        let ms = vec![
            msg("a", base, false, "x"),
            msg("b", base + 5, true, ""),
            msg("c", base + 9, true, ""),
        ];
        let l = montar(&ms, Some(0), agora(), &fuso());
        assert_eq!(l[1], Linha::NaoLidas(1));
    }

    #[test]
    fn mescla_pagina_antiga_decrescente_sem_duplicar() {
        let mut atuais = vec![msg("c", 30, true, ""), msg("d", 40, true, "")];
        let n = mesclar_antigas(
            &mut atuais,
            vec![
                msg("c", 30, true, ""),
                msg("b", 20, true, ""),
                msg("a", 10, true, ""),
            ],
        );
        assert_eq!(n, 2);
        let ids: Vec<_> = atuais.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c", "d"]);
    }

    #[test]
    fn evento_insere_em_ordem_e_atualiza() {
        let mut ms = vec![msg("a", 10, true, ""), msg("c", 30, true, "")];
        inserir(&mut ms, msg("b", 20, true, ""));
        let mut editada = msg("b", 20, true, "");
        editada.texto = "novo".into();
        inserir(&mut ms, editada);
        let ids: Vec<_> = ms.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["a", "b", "c"]);
        assert_eq!(ms[1].texto, "novo");
    }
}
