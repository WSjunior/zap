//! Fotos e vídeos mandados juntos, num balão só, como no WhatsApp Web (módulos
//! `WAWebMessageListAlbums`, `WAWebAlbumMessageComponent` e `WAWebMessageCropping`).

use crate::api::Mensagem;
use crate::modelo::mensagens::mesmo_autor;
use crate::modelo::quadro::LADO;

/// Altura do quadro com todas as células; a largura é a da foto deitada
/// ([`LADO`]).
pub(crate) const ALTURA: f32 = 339.;
/// Células à mostra; a última leva o "+N" quando o álbum tem mais.
pub(crate) const CELULAS: usize = 4;
/// Sem a marca do álbum, quantas mídias seguidas viram um, e até quantas.
const MINIMO: usize = 4;
const MAXIMO: usize = 102;
/// Segundos entre uma mídia e a seguinte, sem a marca do álbum.
const INTERVALO: i64 = 600;

/// Lugar de uma foto dentro do quadro do álbum.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Celula {
    pub x: f32,
    pub y: f32,
    pub largura: f32,
    pub altura: f32,
}

/// A foto ou o vídeo que cabe num álbum: o GIF e a visualização única têm balão próprio.
fn cabe(m: &Mensagem) -> bool {
    matches!(m.tipo.as_str(), "imagem" | "video")
        && !m.apagada
        && !m
            .midia
            .as_ref()
            .is_some_and(|d| d.gif || d.visualizacao_unica)
}

/// Sem a marca do álbum, só entra a mídia sem legenda nem citação.
fn cabe_sem_marca(m: &Mensagem) -> bool {
    cabe(m) && m.album.is_empty() && m.texto.is_empty() && m.cita.is_none()
}

/// Os índices das mensagens, um grupo por balão, na ordem da conversa.
///
/// O celular marca as mídias do mesmo álbum, e elas ficam juntas mesmo com outra mensagem no meio.
/// Sem a marca, viram álbum as seguidas da mesma pessoa, a partir de [`MINIMO`].
pub(crate) fn agrupar(mensagens: &[Mensagem], primeira_nao_lida: Option<usize>) -> Vec<Vec<usize>> {
    let mut grupos: Vec<Vec<usize>> = Vec::with_capacity(mensagens.len());
    let mut i = 0;
    while let Some(m) = mensagens.get(i) {
        if !m.album.is_empty() && cabe(m) {
            let aberto = grupos.iter_mut().rev().find(|g| {
                let primeira = &mensagens[g[0]];
                primeira.album == m.album && cabe(primeira) && mesmo_autor(primeira, m)
            });
            match aberto {
                Some(g) => g.push(i),
                None => grupos.push(vec![i]),
            }
            i += 1;
            continue;
        }
        let seguidas = seguidas(mensagens, i, primeira_nao_lida);
        if seguidas >= MINIMO {
            grupos.push((i..i + seguidas).collect());
            i += seguidas;
        } else {
            grupos.push(vec![i]);
            i += 1;
        }
    }
    grupos
}

/// Quantas mídias sem marca, a partir de `inicio`, cabem no mesmo álbum.
fn seguidas(mensagens: &[Mensagem], inicio: usize, primeira_nao_lida: Option<usize>) -> usize {
    if !cabe_sem_marca(&mensagens[inicio]) {
        return 0;
    }
    let continuam = mensagens[inicio..]
        .windows(2)
        .zip(inicio + 1..)
        .take_while(|(par, i)| {
            cabe_sem_marca(&par[1])
                && mesmo_autor(&par[0], &par[1])
                && par[1].em - par[0].em <= INTERVALO
                && primeira_nao_lida != Some(*i)
        })
        .count();
    (continuam + 1).min(MAXIMO)
}

/// As células do álbum com estas `medidas` (largura e altura de cada item); no máximo
/// [`CELULAS`].
pub(crate) fn celulas(medidas: &[(u32, u32)]) -> Vec<Celula> {
    let celula = |x, y, largura, altura| Celula {
        x,
        y,
        largura,
        altura,
    };
    let em_pe = |&(l, a): &(u32, u32)| l > 0 && l < a;
    match medidas.len() {
        0 => Vec::new(),
        1 => vec![celula(0., 0., LADO, ALTURA)],
        2 if medidas.iter().all(em_pe) => {
            vec![celula(0., 0., 162., ALTURA), celula(165., 0., 165., ALTURA)]
        }
        2 => vec![celula(0., 0., LADO, 165.), celula(0., 168., LADO, 171.)],
        3 => vec![
            celula(0., 0., LADO, 168.),
            celula(0., 171., 162., 168.),
            celula(165., 171., 165., 168.),
        ],
        _ => vec![
            celula(0., 0., 162., 168.),
            celula(165., 0., 165., 168.),
            celula(0., 171., 162., 168.),
            celula(165., 171., 165., 168.),
        ],
    }
}

/// O álbum como uma mensagem só, do tipo "album": a legenda da primeira que tem uma, as reações de
/// todas e o estado da que está mais atrasada.
pub(crate) fn juntar(itens: &[Mensagem]) -> Mensagem {
    let Some(primeira) = itens.first() else {
        return Mensagem::default();
    };
    let mut album = Mensagem {
        tipo: "album".into(),
        midia: None,
        favorita: itens.iter().any(|m| m.favorita),
        cita: itens.iter().find_map(|m| m.cita.clone()),
        reacoes: Vec::new(),
        ..primeira.clone()
    };
    if let Some(m) = itens.iter().find(|m| !m.texto.is_empty()) {
        album.texto = m.texto.clone();
        album.mencoes = m.mencoes.clone();
        album.menciona_todos = m.menciona_todos;
        album.editada = m.editada;
    }
    if let Some(m) = itens.iter().min_by_key(|m| adiantamento(&m.estado)) {
        album.estado = m.estado.clone();
    }
    // A reação dada ao álbum inteiro vem repetida em cada item.
    for r in itens.iter().flat_map(|m| &m.reacoes) {
        if !album.reacoes.contains(r) {
            album.reacoes.push(r.clone());
        }
    }
    album
}

fn adiantamento(estado: &str) -> u8 {
    match estado {
        "tocada" | "lida" => 2,
        "entregue" => 1,
        _ => 0,
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use zap_api::{Midia, Reacao};

    /// Foto mandada por "x" em `em`, com a marca do álbum `album`.
    fn foto(id: &str, em: i64, album: &str) -> Mensagem {
        Mensagem {
            id: id.into(),
            em,
            remetente: "x".into(),
            tipo: "imagem".into(),
            album: album.into(),
            midia: Some(Midia::default()),
            ..Default::default()
        }
    }

    fn com(mut m: Mensagem, muda: impl FnOnce(&mut Mensagem)) -> Mensagem {
        muda(&mut m);
        m
    }

    #[test]
    fn fotos_com_a_marca_viram_um_album_ate_com_outra_mensagem_no_meio() {
        let ms = [
            foto("a", 0, "A"),
            com(foto("b", 1, ""), |m| m.remetente = "y".into()),
            foto("c", 2, "A"),
            foto("d", 3, "B"),
        ];
        assert_eq!(agrupar(&ms, None), [vec![0, 2], vec![1], vec![3]]);
    }

    #[test]
    fn marca_igual_de_outra_pessoa_nao_entra_no_album() {
        let ms = [
            foto("a", 0, "A"),
            com(foto("b", 1, "A"), |m| m.remetente = "y".into()),
        ];
        assert_eq!(agrupar(&ms, None), [vec![0], vec![1]]);
    }

    #[test]
    fn sem_a_marca_so_quatro_seguidas_viram_album() {
        let ms: Vec<Mensagem> = (0..4).map(|i| foto("f", i * 600, "")).collect();
        assert_eq!(agrupar(&ms, None), [vec![0, 1, 2, 3]]);
        assert_eq!(agrupar(&ms[..3], None), [vec![0], vec![1], vec![2]]);
    }

    #[test]
    fn sem_a_marca_o_que_interrompe_o_album() {
        let soltas = |muda: &dyn Fn(&mut Mensagem)| {
            let mut ms: Vec<Mensagem> = (0..4).map(|i| foto("f", i, "")).collect();
            muda(&mut ms[2]);
            agrupar(&ms, None).len()
        };
        assert_eq!(soltas(&|_| {}), 1);
        assert_eq!(soltas(&|m| m.texto = "legenda".into()), 4);
        assert_eq!(soltas(&|m| m.apagada = true), 4);
        assert_eq!(soltas(&|m| m.cita = Some(Default::default())), 4);
        assert_eq!(soltas(&|m| m.tipo = "audio".into()), 4);
        assert_eq!(soltas(&|m| m.remetente = "y".into()), 4);
        let midia = |f: fn(&mut Midia)| move |m: &mut Mensagem| f(m.midia.as_mut().unwrap());
        assert_eq!(soltas(&midia(|d| d.gif = true)), 4);
        assert_eq!(soltas(&midia(|d| d.visualizacao_unica = true)), 4);
        let ms: Vec<Mensagem> = (0..4).map(|i| foto("f", i * 601, "")).collect();
        assert_eq!(agrupar(&ms, None).len(), 4, "mais de 10 minutos");
        let ms: Vec<Mensagem> = (0..4).map(|i| foto("f", i, "")).collect();
        assert_eq!(agrupar(&ms, Some(2)).len(), 4, "aviso de não lidas no meio");
        assert_eq!(agrupar(&ms, Some(0)).len(), 1, "aviso de não lidas antes");
    }

    #[test]
    fn foto_apagada_sai_do_album_marcado() {
        let ms = [
            foto("a", 0, "A"),
            com(foto("b", 1, "A"), |m| m.apagada = true),
            foto("c", 2, "A"),
        ];
        assert_eq!(agrupar(&ms, None), [vec![0, 2], vec![1]]);
    }

    fn celula(x: f32, y: f32, largura: f32, altura: f32) -> Celula {
        Celula {
            x,
            y,
            largura,
            altura,
        }
    }

    #[test]
    fn quatro_ou_mais_ficam_dois_a_dois() {
        let esperadas = [
            celula(0., 0., 162., 168.),
            celula(165., 0., 165., 168.),
            celula(0., 171., 162., 168.),
            celula(165., 171., 165., 168.),
        ];
        assert_eq!(celulas(&[(900, 1600); 4]), esperadas);
        assert_eq!(celulas(&[(900, 1600); 7]), esperadas);
    }

    #[test]
    fn tres_tem_a_primeira_na_largura_toda() {
        assert_eq!(
            celulas(&[(900, 1600); 3]),
            [
                celula(0., 0., 330., 168.),
                celula(0., 171., 162., 168.),
                celula(165., 171., 165., 168.),
            ]
        );
    }

    #[test]
    fn duas_ficam_lado_a_lado_so_quando_ambas_estao_em_pe() {
        assert_eq!(
            celulas(&[(900, 1600), (3, 4)]),
            [celula(0., 0., 162., 339.), celula(165., 0., 165., 339.)]
        );
        let empilhadas = [celula(0., 0., 330., 165.), celula(0., 168., 330., 171.)];
        assert_eq!(celulas(&[(900, 1600), (1600, 900)]), empilhadas);
        assert_eq!(celulas(&[(900, 1600), (0, 0)]), empilhadas);
        assert_eq!(celulas(&[(1000, 1000), (900, 1600)]), empilhadas);
    }

    #[test]
    fn album_junta_legenda_reacoes_e_o_estado_mais_atrasado() {
        let reacao = |remetente: &str, emoji: &str| Reacao {
            remetente: remetente.into(),
            emoji: emoji.into(),
            em: 9,
        };
        let itens = [
            com(foto("a", 10, "A"), |m| {
                m.estado = "lida".into();
                m.reacoes = vec![reacao("y", "x")];
            }),
            com(foto("b", 11, "A"), |m| {
                m.texto = "praia".into();
                m.estado = "entregue".into();
                m.favorita = true;
                // A reação ao álbum inteiro vem em cada item.
                m.reacoes = vec![reacao("y", "x"), reacao("z", "w")];
            }),
        ];
        let m = juntar(&itens);
        assert_eq!((m.id.as_str(), m.tipo.as_str(), m.em), ("a", "album", 10));
        assert_eq!((m.texto.as_str(), m.estado.as_str()), ("praia", "entregue"));
        assert!(m.favorita);
        assert_eq!(m.reacoes, [reacao("y", "x"), reacao("z", "w")]);
    }
}
