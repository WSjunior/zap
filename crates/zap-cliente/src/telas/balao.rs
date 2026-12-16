//! Linhas da lista de mensagens e o balão de cada tipo (lev. §3.4–3.6).

use std::collections::HashSet;
use std::ops::Range;

use gpui::{
    AnyElement, Context, FontStyle, FontWeight, HighlightStyle, InteractiveText, MouseButton,
    MouseDownEvent, SharedString, StrikethroughStyle, StyledText, UnderlineStyle, Window, div, img,
    prelude::*, px, svg,
};

use crate::api::Mensagem;
use crate::app::{DoCelular, SelecaoTexto, Zap};
use crate::datas;
use crate::modelo::agente::milhar;
use crate::modelo::album::juntar;
use crate::modelo::edicao::Edicao;
use crate::modelo::formato::{Estilo, Rico, formatar};
use crate::modelo::link::{dominio, video_do_youtube};
use crate::modelo::lista::rotulo_tipo;
use crate::modelo::mensagens::Linha;
use crate::telas::lateral::tique;
use crate::telas::visual::{largura_da_midia, legenda_do_documento};
use crate::tema::{Tema, fonte, medida};
use crate::ui::campo::COR_SELECAO;
use crate::ui::comum::{avatar, caixa_marcar};
use crate::ui::icone::{Icone, icone};

/// Largura máxima do balão.
const MAX_BALAO: f32 = 560.;
/// Borda fina em volta da foto, do vídeo, do documento e do cartão de link.
pub(super) const BORDA: f32 = 3.;
/// Largura do cartão de link com a imagem em cima.
const CARTAO: f32 = 280.;
/// Recuo da lista de mensagens de cada lado (o `px` da lista em `conversa.rs`).
pub(super) const RECUO_LISTA: f32 = 60.;
/// Largura do balão do cartão de contato (medida no WhatsApp Web).
const CONTATO: f32 = 336.;

/// Achata estilos, links e menções (que podem se sobrepor) em faixas disjuntas.
pub(crate) fn destaques(rico: &Rico, t: &Tema) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut cortes: Vec<usize> = vec![0, rico.texto.len()];
    for (r, _) in &rico.estilos {
        cortes.extend([r.start, r.end]);
    }
    for (r, _) in &rico.links {
        cortes.extend([r.start, r.end]);
    }
    for r in &rico.mencoes {
        cortes.extend([r.start, r.end]);
    }
    cortes.sort_unstable();
    cortes.dedup();
    let mut saida = Vec::new();
    for par in cortes.windows(2) {
        let faixa = par[0]..par[1];
        if faixa.is_empty() {
            continue;
        }
        let mut e = Estilo::default();
        for (r, s) in &rico.estilos {
            if r.start <= faixa.start && faixa.end <= r.end {
                e.negrito |= s.negrito;
                e.italico |= s.italico;
                e.tachado |= s.tachado;
                e.mono |= s.mono;
            }
        }
        let link = rico
            .links
            .iter()
            .any(|(r, _)| r.start <= faixa.start && faixa.end <= r.end);
        let mencao = rico
            .mencoes
            .iter()
            .any(|r| r.start <= faixa.start && faixa.end <= r.end);
        if !(e.negrito || e.italico || e.tachado || e.mono || link || mencao) {
            continue;
        }
        let mut h = HighlightStyle::default();
        if e.negrito {
            h.font_weight = Some(FontWeight::BOLD);
        }
        if e.italico {
            h.font_style = Some(FontStyle::Italic);
        }
        if e.tachado {
            h.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                color: None,
            });
        }
        if e.mono {
            h.background_color = Some(t.fundo_citacao);
        }
        if link || mencao {
            h.color = Some(t.link);
        }
        if link {
            h.underline = Some(UnderlineStyle {
                thickness: px(1.),
                color: None,
                wavy: false,
            });
        }
        saida.push((faixa, h));
    }
    saida
}

/// Tamanho de arquivo como o WhatsApp escreve: "39 KB", e casa decimal só acima de 1 GB.
pub(crate) fn tamanho(bytes: u64) -> String {
    const UNIDADES: [&str; 4] = ["B", "KB", "MB", "GB"];
    let casas = if bytes > 1 << 30 { 10. } else { 1. };
    let (mut valor, mut unidade) = (bytes as f64, 0);
    while valor >= 1024. && unidade < 3 {
        valor /= 1024.;
        unidade += 1;
    }
    valor = (valor * casas).round() / casas;
    if valor >= 1024. && unidade < 3 {
        (valor, unidade) = (1., unidade + 1);
    }
    let inteiro = milhar(valor.trunc() as i64);
    let decimo = (valor.fract() * 10.).round() as i64;
    let decimal = if decimo > 0 {
        format!(",{decimo}")
    } else {
        String::new()
    };
    format!("{inteiro}{decimal} {}", UNIDADES[unidade])
}

/// Foto, vídeo, documento e cartão de link encostam quase na borda do balão.
fn borda_fina(m: &Mensagem) -> bool {
    !m.apagada
        && (matches!(m.tipo.as_str(), "imagem" | "video" | "documento" | "album")
            || m.midia.as_ref().is_some_and(|d| d.link.is_some()))
}

/// O link tem imagem larga (baixada à parte) ou é vídeo do YouTube: o cartão é em pé, com ela em
/// cima. Os outros são deitados, com a miniatura quadrada ao lado.
fn cartao_em_pe(l: &zap_api::PreviaLink) -> bool {
    (l.largura > l.altura && l.largura >= 300) || (l.miniatura && video_do_youtube(&l.url))
}

/// Marca as mensagens do balão, ou as desmarca quando já estavam todas marcadas.
fn alternar(selecao: &mut HashSet<String>, ids: &[String]) {
    if ids.iter().all(|id| selecao.contains(id)) {
        selecao.retain(|id| !ids.contains(id));
    } else {
        selecao.extend(ids.iter().cloned());
    }
}

/// Posição no texto sob o mouse (fora do texto, a mais próxima).
fn indice_no_texto(disposicao: &gpui::TextLayout, posicao: gpui::Point<gpui::Pixels>) -> usize {
    disposicao.index_for_position(posicao).unwrap_or_else(|i| i)
}

/// Faixa de largura total com uma pílula centralizada (dia, pedido ao celular).
fn faixa_central() -> gpui::Div {
    div().py(px(10.)).w_full().flex().justify_center()
}

/// Pílula de aviso do sistema no meio da conversa.
fn pilula(t: &Tema) -> gpui::Div {
    div()
        .px(px(12.))
        .py(px(5.))
        .rounded(px(7.5))
        .bg(t.fundo_sistema)
        .shadow_sm()
        .text_size(px(12.5))
        .text_color(t.texto_secundario)
}

impl Zap {
    /// Botão esquerdo no texto de um balão: começa a seleção (arrastar), ou pega a palavra
    /// (duplo clique) ou o texto todo (triplo), como no navegador.
    fn iniciar_selecao_texto(
        &mut self,
        id: &str,
        disposicao: &gpui::TextLayout,
        e: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // No modo de seleção de mensagens o clique marca a mensagem inteira.
        if self.selecao.is_some() {
            return;
        }
        let Some(m) = self
            .aberta
            .as_ref()
            .and_then(|a| a.indice_de(id).map(|i| &a.mensagens[i]))
        else {
            return;
        };
        cx.stop_propagation();
        window.focus(&self.foco, cx);
        // O mesmo comportamento do campo de texto (ui/campo.rs, mouse_baixo).
        let mut edicao = Edicao::default();
        edicao.definir(&formatar(&m.texto, &m.mencoes, m.menciona_todos).texto);
        let i = indice_no_texto(disposicao, e.position);
        match e.click_count {
            2 => edicao.definir_selecao(edicao.palavra_em(i)),
            n if n >= 3 => edicao.selecionar_tudo(),
            _ => edicao.mover_para(i),
        }
        self.selecao_texto = Some(SelecaoTexto {
            id: id.to_owned(),
            edicao,
            arrastando: e.click_count == 1,
            layout: disposicao.clone(),
        });
        cx.notify();
    }

    /// Arraste com o botão esquerdo: estende a seleção começada num balão. Soltar o botão
    /// (mesmo fora da janela) encerra o arraste no movimento seguinte.
    pub(crate) fn arrastar_selecao_texto(
        &mut self,
        e: &gpui::MouseMoveEvent,
        cx: &mut Context<Self>,
    ) {
        let Some(s) = self.selecao_texto.as_mut().filter(|s| s.arrastando) else {
            return;
        };
        if e.pressed_button != Some(MouseButton::Left) {
            s.arrastando = false;
            return;
        }
        let i = indice_no_texto(&s.layout, e.position);
        if i != s.edicao.cursor() {
            s.edicao.selecionar_ate(i);
            cx.notify();
        }
    }

    pub(crate) fn render_linha(
        &mut self,
        ix: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        if ix < 4 {
            self.carregar_antigas(cx);
        }
        let Some(linha) = self.aberta.as_ref().and_then(|a| a.linhas.get(ix).cloned()) else {
            return div().into_any_element();
        };
        match linha {
            Linha::DoCelular => {
                let pedindo = self
                    .aberta
                    .as_ref()
                    .is_some_and(|a| a.do_celular != DoCelular::Livre);
                faixa_central()
                    .child(
                        pilula(&t)
                            .id("do-celular")
                            .when(!pedindo, |d| {
                                d.cursor_pointer()
                                    .on_click(cx.listener(|z, _, _, cx| z.pedir_ao_celular(cx)))
                            })
                            .child(if pedindo {
                                "Carregando mensagens do celular…"
                            } else {
                                "Clique aqui para obter mensagens mais antigas do seu celular."
                            }),
                    )
                    .into_any_element()
            }
            Linha::Dia(rotulo) => faixa_central()
                .child(pilula(&t).child(rotulo))
                .into_any_element(),
            Linha::NaoLidas(n) => div()
                .my(px(10.))
                .py(px(5.))
                .w_full()
                .flex()
                .justify_center()
                .bg(t.fundo_sistema.opacity(0.5))
                .child(
                    div()
                        .px(px(12.))
                        .py(px(5.))
                        .rounded_full()
                        .bg(t.fundo_sistema)
                        .text_size(px(12.5))
                        .text_color(t.texto_secundario)
                        .child(if n == 1 {
                            "1 mensagem não lida".to_owned()
                        } else {
                            format!("{n} mensagens não lidas")
                        }),
                )
                .into_any_element(),
            Linha::Sistema(i) => {
                let texto = self
                    .aberta
                    .as_ref()
                    .and_then(|a| a.mensagens.get(i))
                    .map(|m| m.texto.clone())
                    .unwrap_or_default();
                div()
                    .py(px(4.))
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .max_w(px(MAX_BALAO))
                            .px(px(12.))
                            .py(px(5.))
                            .rounded(px(7.5))
                            .bg(t.fundo_sistema)
                            .text_center()
                            .text_size(px(12.5))
                            .text_color(t.texto_secundario)
                            .child(texto),
                    )
                    .into_any_element()
            }
            Linha::Mensagem {
                indice,
                primeira,
                ultima,
            } => {
                let Some(m) = self
                    .aberta
                    .as_ref()
                    .and_then(|a| a.mensagens.get(indice).cloned())
                else {
                    return div().into_any_element();
                };
                self.render_mensagem(m, &[], primeira, ultima, cx)
            }
            Linha::Album {
                indices,
                primeira,
                ultima,
            } => {
                let itens: Vec<Mensagem> = self.aberta.as_ref().map_or_else(Vec::new, |a| {
                    indices
                        .iter()
                        .filter_map(|i| a.mensagens.get(*i).cloned())
                        .collect()
                });
                self.render_mensagem(juntar(&itens), &itens, primeira, ultima, cx)
            }
        }
    }

    /// O balão da mensagem. No álbum, `m` é o conjunto ([`juntar`]) e `itens` são as mídias dele.
    fn render_mensagem(
        &mut self,
        m: Mensagem,
        itens: &[Mensagem],
        primeira: bool,
        ultima: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let grupo = m.conversa.ends_with("@g.us");
        let selecao = self.selecao.clone();
        let ids: Vec<String> = if itens.is_empty() {
            vec![m.id.clone()]
        } else {
            itens.iter().map(|x| x.id.clone()).collect()
        };
        let marcada = selecao
            .as_ref()
            .is_some_and(|s| ids.iter().all(|id| s.contains(id)));
        let destaque = self
            .aberta
            .as_ref()
            .and_then(|a| a.destaque.as_ref())
            .is_some_and(|id| ids.contains(id) || (!itens.is_empty() && *id == m.album));
        let figurinha = m.tipo == "figurinha" && !m.apagada;
        let fundo = if m.de_mim {
            t.balao_saida
        } else {
            t.balao_entrada
        };
        // Em grupo, a mídia leva o nome de quem mandou mesmo no meio do bloco.
        let midia = matches!(m.tipo.as_str(), "imagem" | "video" | "audio" | "album");
        let corpo = self.corpo_mensagem(&m, itens, grupo && !m.de_mim && (primeira || midia), cx);
        let reacoes = self.render_reacoes(&m);
        let (mm, itens_do_menu) = (m.clone(), itens.to_vec());
        let (mm2, itens_do_menu2) = (m.clone(), itens.to_vec());
        let cauda = primeira && !figurinha;
        let em_pe = !m.apagada
            && m.midia
                .as_ref()
                .and_then(|d| d.link.as_ref())
                .is_some_and(cartao_em_pe);
        let interativo = m.tipo == "interativo" && !m.apagada;
        let botoes = if interativo {
            self.botoes_interacao(&m, cx)
        } else {
            None
        };
        let balao = div()
            .id(SharedString::from(format!("balao-{}", m.id)))
            .group("balao")
            .relative()
            .max_w(px(MAX_BALAO))
            .min_w(px(80.))
            .when(interativo, |d| {
                d.w(px(crate::telas::interacao::LARGURA_INTERATIVO))
            })
            .when(!figurinha, |d| {
                d.bg(fundo)
                    .rounded(medida::BALAO_RAIO)
                    .when(cauda && m.de_mim, |d| d.rounded_tr_none())
                    .when(cauda && !m.de_mim, |d| d.rounded_tl_none())
                    .shadow_sm()
                    .px(px(7.))
                    .pt(px(6.))
                    .pb(px(8.))
                    .when(borda_fina(&m), |d| d.p(px(BORDA)))
                    .when(em_pe, |d| d.max_w(px(CARTAO + 2. * BORDA)))
                    .when(m.tipo == "contato" && !m.apagada, |d| d.w(px(CONTATO)))
                    // A legenda, a citação e o nome quebram na largura da mídia.
                    .when_some(largura_da_midia(&m), |d, l| d.w(px(l + 2. * BORDA)))
            })
            .when(destaque, |d| d.border_2().border_color(t.destaque))
            .when(cauda, |d| {
                d.child(
                    svg()
                        .path(if m.de_mim {
                            Icone::CaudaSaida.caminho()
                        } else {
                            Icone::CaudaEntrada.caminho()
                        })
                        .absolute()
                        .top_0()
                        .w(px(8.))
                        .h(px(13.))
                        .text_color(fundo)
                        .when(m.de_mim, |d| d.right(px(-8.)))
                        .when(!m.de_mim, |d| d.left(px(-8.))),
                )
            })
            .child(corpo)
            .child(
                div()
                    .id(SharedString::from(format!("seta-{}", m.id)))
                    .absolute()
                    .top(px(2.))
                    .right(px(2.))
                    .size(px(24.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(fundo)
                    .invisible()
                    .group_hover("balao", |d| d.visible())
                    .cursor_pointer()
                    .child(icone(Icone::Expandir, px(20.), t.meta_balao))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |z, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            z.menu_do_balao(&mm, &itens_do_menu, e.position, cx);
                        }),
                    ),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |z, e: &MouseDownEvent, _, cx| {
                    z.menu_do_balao(&mm2, &itens_do_menu2, e.position, cx)
                }),
            );
        let acoes = (!m.apagada
            && !matches!(m.tipo.as_str(), "sistema" | "chamada")
            && self.selecao.is_none())
        .then(|| self.acoes_ao_lado(&m, itens.first(), ids.clone(), cx));
        let (antes, depois) = if m.de_mim {
            (acoes, None)
        } else {
            (None, acoes)
        };
        // Em grupo, a foto de quem falou ao lado do primeiro balão do bloco.
        let autor = (grupo && !m.de_mim).then(|| {
            let lugar = div().w(px(40.)).flex_none();
            if primeira {
                let (jid, foto_id) = self.foto_do_autor(&m);
                let foto = self.foto(&jid, &foto_id, cx);
                lugar.child(avatar(&m.autor, foto, px(28.), false, &t))
            } else {
                lugar
            }
        });
        let coluna = div()
            .flex()
            .flex_col()
            .when(m.de_mim, |d| d.items_end())
            .when(!m.de_mim, |d| d.items_start())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .children(antes)
                    .child(balao)
                    .children(depois),
            )
            .when_some(botoes, |d, b| d.child(b))
            .when_some(reacoes, |d, r| d.child(r));
        div()
            .id(SharedString::from(format!("linha-{}", m.id)))
            .group("mensagem")
            .w_full()
            .flex()
            .items_start()
            .pt(px(if primeira { 10. } else { 2. }))
            .when(ultima, |d| d.pb(px(2.)))
            .when_some(selecao, |d, _| {
                // Na seleção, o realce e a caixinha saem pelo recuo da lista: o realce vai de
                // ponta a ponta e a caixinha fica a 21 px da borda, como no WhatsApp. Os balões
                // recebidos andam para a direita, abrindo lugar para ela.
                let ids2 = ids.clone();
                d.relative()
                    .cursor_pointer()
                    .pl(px(41.))
                    .child(
                        div()
                            .id(SharedString::from(format!("marcar-{}", m.id)))
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .left(px(-RECUO_LISTA))
                            .right(px(-RECUO_LISTA))
                            .pl(px(21.))
                            .pt(px(if primeira { 12. } else { 4. }))
                            .when(marcada, |d| d.bg(t.texto.opacity(0.05)))
                            .child(caixa_marcar(marcada, &t))
                            .on_click(cx.listener(move |z, _, _, cx| {
                                if let Some(s) = z.selecao.as_mut() {
                                    alternar(s, &ids2);
                                }
                                cx.notify();
                            })),
                    )
                    .on_click(cx.listener(move |z, _, _, cx| {
                        if let Some(s) = z.selecao.as_mut() {
                            alternar(s, &ids);
                        }
                        cx.notify();
                    }))
            })
            .child(
                div()
                    .flex_1()
                    .flex()
                    .when(m.de_mim, |d| d.justify_end())
                    .when(!m.de_mim, |d| d.justify_start())
                    .children(autor)
                    .child(coluna),
            )
            .into_any_element()
    }

    /// Ao lado do balão: encaminhar, sempre à vista na mídia, no link e no cartão de contato, e
    /// reagir, com o mouse na linha.
    ///
    /// Do álbum, encaminha todas as mídias (`ids`) e reage à `primeira`.
    fn acoes_ao_lado(
        &self,
        m: &Mensagem,
        primeira: Option<&Mensagem>,
        ids: Vec<String>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.tema;
        let botao = |nome: &str, i: Icone| {
            div()
                .id(SharedString::from(format!("{nome}-{}", m.id)))
                .size(px(26.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(t.fundo_conversa)
                .cursor_pointer()
                .child(icone(i, px(20.), t.texto_secundario))
        };
        let voz = m.midia.as_ref().is_some_and(|d| d.voz);
        let link = m.midia.as_ref().is_some_and(|d| d.link.is_some());
        let encaminhavel = link
            || match m.tipo.as_str() {
                "imagem" | "video" | "documento" | "album" | "contato" => true,
                "audio" => !voz,
                _ => false,
            };
        let (mm, conversa) = (primeira.unwrap_or(m).clone(), m.conversa.clone());
        div()
            .flex_none()
            .flex()
            .gap(px(6.))
            .when(m.de_mim, |d| d.flex_row_reverse())
            .when(encaminhavel, |d| {
                d.child(botao("encaminhar", Icone::Encaminhar).on_click(cx.listener(
                    move |z, _, w, cx| z.pedir_encaminhar(conversa.clone(), ids.clone(), w, cx),
                )))
            })
            .child(
                botao("reagir", Icone::Humor)
                    .invisible()
                    .group_hover("mensagem", |d| d.visible())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |z, e: &MouseDownEvent, _, cx| {
                            cx.stop_propagation();
                            z.abrir_reacoes(&mm, e.position, cx);
                        }),
                    ),
            )
            .into_any_element()
    }

    /// Conteúdo do balão: autor, citação, mídia, texto e a hora.
    fn corpo_mensagem(
        &mut self,
        m: &Mensagem,
        itens: &[Mensagem],
        mostrar_autor: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let meta = self.meta(m, t.meta_balao);
        if m.apagada {
            return div()
                .flex()
                .items_end()
                .gap(px(6.))
                .text_size(fonte::BALAO)
                .italic()
                .text_color(t.texto_secundario)
                .child(icone(Icone::Bloquear, px(16.), t.texto_secundario))
                .child(if m.de_mim {
                    "Você apagou esta mensagem"
                } else {
                    "Esta mensagem foi apagada"
                })
                .child(meta)
                .into_any_element();
        }
        let com_midia = largura_da_midia(m).is_some();
        let mut col = div()
            .flex()
            .flex_col()
            .gap(px(if com_midia { 0. } else { 4. }));
        if mostrar_autor {
            col = col.child(
                div()
                    .when(borda_fina(m) && !com_midia, |d| d.px(px(4.)).pt(px(3.)))
                    .when(com_midia, |d| d.pl(px(6.)).pt(px(3.)).pb(px(5.)).truncate())
                    .text_size(fonte::AUTOR)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.cor_autor(&m.remetente))
                    .child(if m.autor.is_empty() {
                        m.remetente.clone()
                    } else {
                        m.autor.clone()
                    }),
            );
        }
        if let Some(c) = &m.cita {
            let cita = self.render_citacao(c, &m.conversa, cx);
            col = col.child(div().when(com_midia, |d| d.pb(px(3.))).child(cita));
        }
        let midia = m.midia.clone().unwrap_or_default();
        let legenda_ou_texto = match m.tipo.as_str() {
            "contato" | "enquete" => false,
            "documento" => !legenda_do_documento(m).is_empty(),
            _ => !m.texto.is_empty(),
        };
        match m.tipo.as_str() {
            "imagem" | "video" if m.texto.is_empty() => {
                let meta = self.meta(m, gpui::white());
                return col
                    .child(self.render_visual(m, Some(meta), cx))
                    .into_any_element();
            }
            "album" => {
                // O celular marca o álbum: a hora é uma só, embaixo. Sem a marca, vai em cada foto.
                let marcado = !m.album.is_empty();
                col = col.child(self.render_album(itens, !marcado, cx));
                if m.texto.is_empty() {
                    return col
                        .when(marcado, |d| {
                            d.child(div().flex().justify_end().px(px(3.)).pt(px(3.)).child(meta))
                        })
                        .into_any_element();
                }
            }
            "imagem" | "video" | "figurinha" => col = col.child(self.render_visual(m, None, cx)),
            // A hora fica na linha da duração, dentro do áudio.
            "audio" => return col.child(self.render_audio(m, meta, cx)).into_any_element(),
            "documento" => col = col.child(self.render_documento(m, cx)),
            "contato" => {
                return col
                    .child(self.render_contatos(m, meta, cx))
                    .into_any_element();
            }
            "enquete" => {
                return col
                    .child(self.render_enquete(m, meta, cx))
                    .into_any_element();
            }
            "chamada" => return self.render_linha_chamada(m, cx),
            "texto" | "interativo" | "sistema" => {}
            _ if m.texto.is_empty() => {
                col = col.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .text_color(t.texto_secundario)
                        .child(icone(Icone::NaoSuportada, px(20.), t.texto_secundario))
                        .child("Esta mensagem não é suportada aqui. Abra o WhatsApp no celular para ver."),
                );
            }
            _ => {}
        }
        if let Some(link) = &midia.link {
            col = col.child(self.render_previa_link(m, link, cx));
        }
        let figurinha = m.tipo == "figurinha";
        if legenda_ou_texto {
            let texto = self.texto_rico(m, meta, cx);
            col = col.child(if com_midia {
                div()
                    .pl(px(6.))
                    .pr(px(4.))
                    .pt(px(if m.tipo == "documento" { 6. } else { 7. }))
                    .pb(px(5.))
                    .child(texto)
                    .into_any_element()
            } else if borda_fina(m) {
                div().px(px(4.)).pb(px(5.)).child(texto).into_any_element()
            } else {
                texto
            });
        } else if figurinha {
            col = col.child(
                div().flex().justify_end().child(
                    div()
                        .px(px(6.))
                        .rounded_full()
                        .bg(t.fundo_sistema)
                        .child(meta),
                ),
            );
        } else if m.tipo == "documento" {
            col = col.child(
                div()
                    .h(px(22.))
                    .pr(px(4.))
                    .flex()
                    .items_end()
                    .justify_end()
                    .child(meta),
            );
        } else {
            col = col.child(div().flex().justify_end().child(meta));
        }
        if m.tipo == "interativo" {
            col = col.child(self.interacao_no_balao(m, cx));
        }
        col.into_any_element()
    }

    /// Hora, "Editada", estrela e tiques no canto do balão.
    pub(super) fn meta(&self, m: &Mensagem, cor: gpui::Hsla) -> AnyElement {
        let t = &self.tema;
        div()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(3.))
            .ml(px(8.))
            .text_size(fonte::HORA_BALAO)
            .text_color(cor)
            .when(m.favorita, |d| d.child(icone(Icone::Estrela, px(12.), cor)))
            .when(m.editada && !m.apagada, |d| d.child("Editada"))
            .child(datas::hora(m.em, &self.fuso))
            .when(m.de_mim && !m.apagada, |d| {
                d.child(tique(&m.estado, t, px(16.)))
            })
            .into_any_element()
    }

    fn texto_rico(&mut self, m: &Mensagem, meta: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let t = self.tema.clone();
        let rico = formatar(&m.texto, &m.mencoes, m.menciona_todos);
        let so_emoji = !rico.texto.is_empty()
            && rico.texto.chars().count() <= 6
            && rico
                .texto
                .chars()
                .all(|c| !c.is_alphanumeric() && !c.is_ascii_punctuation() && !c.is_whitespace());
        let realces = destaques(&rico, &t);
        let links = rico.links.clone();
        let faixas: Vec<Range<usize>> = links.iter().map(|(r, _)| r.clone()).collect();
        // Como no WhatsApp Web: um espaçador invisível colado à última palavra reserva o lugar da hora,
        // que fica no canto de baixo. Espaço sem quebra (U+00A0) não abre ponto de quebra de linha.
        let texto_com_espaco = format!("{}{}", rico.texto, "\u{a0}".repeat(espacador(m)));
        // Seleção com o mouse: realce por cima dos estilos do texto.
        // Uma edição muda o texto: a seleção feita sobre o texto antigo é descartada.
        if self
            .selecao_texto
            .as_ref()
            .is_some_and(|s| s.id == m.id && s.edicao.texto() != rico.texto)
        {
            self.selecao_texto = None;
        }
        let selecionado = self
            .selecao_texto
            .as_ref()
            .filter(|s| s.id == m.id)
            .map(|s| s.edicao.selecao())
            .filter(|f| !f.is_empty());
        let realce_selecao = selecionado.map(|f| {
            (
                f,
                HighlightStyle {
                    background_color: Some(COR_SELECAO),
                    ..Default::default()
                },
            )
        });
        let estilizado = StyledText::new(texto_com_espaco)
            .with_highlights(gpui::combine_highlights(realces, realce_selecao));
        // A disposição do clique fica com a seleção: a deste quadro pode ser só de medida (a
        // lista mede itens fora da tela sem posicioná-los), e lê-la sem posição derruba o GPUI.
        let disposicao = estilizado.layout().clone();
        let id_sel = m.id.clone();
        let texto = InteractiveText::new(SharedString::from(format!("texto-{}", m.id)), estilizado)
            .on_click(faixas, move |i, _, cx| {
                if let Some((_, url)) = links.get(i) {
                    let url = if url.starts_with("http") {
                        url.clone()
                    } else {
                        format!("https://{url}")
                    };
                    cx.open_url(&url);
                }
            });
        div()
            .relative()
            .child(
                div()
                    .text_size(if so_emoji { px(40.) } else { fonte::BALAO })
                    .line_height(if so_emoji { px(48.) } else { px(19.) })
                    .text_color(t.texto)
                    .cursor(gpui::CursorStyle::IBeam)
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |z, e: &MouseDownEvent, w, cx| {
                            z.iniciar_selecao_texto(&id_sel, &disposicao, e, w, cx)
                        }),
                    )
                    .child(texto),
            )
            .child(div().absolute().right_0().bottom(px(-4.)).child(meta))
            .into_any_element()
    }

    fn render_citacao(
        &mut self,
        c: &zap_api::Citacao,
        conversa: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let cor = if c.de_mim {
            t.destaque
        } else {
            t.cor_autor(&c.autor)
        };
        let autor = if c.de_mim {
            "Você".to_owned()
        } else if c.autor.is_empty() {
            "Mensagem".to_owned()
        } else {
            c.autor.clone()
        };
        let texto = if c.texto.is_empty() {
            rotulo_tipo(&c.tipo)
                .map(|(_, r)| r.to_owned())
                .unwrap_or_default()
        } else {
            c.texto.clone()
        };
        let (conversa, id) = (conversa.to_owned(), c.id.clone());
        div()
            .id(SharedString::from(format!("cita-{}", c.id)))
            .min_w(px(200.))
            .rounded(px(5.))
            .overflow_hidden()
            .bg(t.fundo_citacao)
            .flex()
            .cursor_pointer()
            .child(div().w(px(4.)).flex_none().bg(cor))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(8.))
                    .py(px(5.))
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(fonte::AUTOR)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(cor)
                            .child(autor),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(t.texto_secundario)
                            .line_clamp(3)
                            .child(texto),
                    ),
            )
            .on_click(
                cx.listener(move |z, _, _, cx| {
                    z.ir_para_mensagem(conversa.clone(), id.clone(), cx)
                }),
            )
            .into_any_element()
    }

    /// Cartão de contato como no WhatsApp: foto, nome e hora em cima; embaixo, de ponta a ponta,
    /// "Conversar" e, na conta comercial, "Mostrar empresa".
    fn render_contatos(
        &mut self,
        m: &Mensagem,
        meta: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let midia = m.midia.clone().unwrap_or_default();
        if midia.contatos.is_empty() {
            return div()
                .flex()
                .gap(px(8.))
                .child(icone(Icone::Contato, px(20.), t.texto_secundario))
                .child(m.texto.clone())
                .child(meta)
                .into_any_element();
        }
        let n = midia.contatos.len();
        let mut meta = Some(meta);
        let mut col = div().flex().flex_col();
        for (i, c) in midia.contatos.iter().enumerate() {
            let (jid, foto_id) = self.conversa_do_numero(&c.numero);
            let foto = (!jid.is_empty())
                .then(|| self.foto(&jid, &foto_id, cx))
                .flatten();
            // A hora vai no canto do último cartão, antes dos botões.
            let hora = (i + 1 == n).then(|| meta.take()).flatten();
            col = col.child(
                div()
                    .relative()
                    .h(px(60.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(15.))
                    .child(avatar(&c.nome, foto, px(48.), false, &t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pb(px(6.))
                            .truncate()
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(c.nome.clone()),
                    )
                    .when_some(hora, |d, h| {
                        d.child(div().absolute().right(px(1.)).bottom(px(-4.)).child(h))
                    }),
            );
            if c.numero.is_empty() {
                continue;
            }
            let botao = |nome: &str, rotulo: &'static str| {
                div()
                    .id(SharedString::from(format!("{nome}-{}-{i}", m.id)))
                    .flex_1()
                    .h(px(36.))
                    .pt(px(6.))
                    .pb(px(2.))
                    .flex()
                    .justify_center()
                    .items_center()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.link)
                    .cursor_pointer()
                    .child(rotulo)
            };
            let (n1, n2) = (c.numero.clone(), c.numero.clone());
            col = col.child(
                div()
                    .mt(px(10.))
                    // Os botões vão de ponta a ponta do balão, por cima do recuo dele.
                    .mx(px(-7.))
                    .border_t_1()
                    .border_color(t.divisoria)
                    .flex()
                    .child(botao("conversar", "Conversar").on_click(cx.listener(
                        move |z, _, w, cx| z.conversar_com_numero(n1.clone(), false, w, cx),
                    )))
                    .when(c.empresa, |d| {
                        d.child(botao("empresa", "Mostrar empresa").on_click(cx.listener(
                            move |z, _, w, cx| z.conversar_com_numero(n2.clone(), true, w, cx),
                        )))
                    }),
            );
        }
        col.into_any_element()
    }

    /// A conversa (jid e ID da foto) de um número de WhatsApp: a da lista, se houver; senão o jid
    /// do número, sem ID de foto.
    fn conversa_do_numero(&self, numero: &str) -> (String, String) {
        if numero.is_empty() {
            return (String::new(), String::new());
        }
        let prefixo = format!("{numero}@");
        self.conversas
            .iter()
            .chain(self.arquivadas.iter())
            .find(|c| c.numero == numero || c.jid.starts_with(&prefixo))
            .map(|c| (c.jid.clone(), c.foto_id.clone()))
            .unwrap_or_else(|| (format!("{numero}@s.whatsapp.net"), String::new()))
    }

    /// O cartão da prévia; clicar abre o endereço no navegador, inclusive o do YouTube.
    fn render_previa_link(
        &mut self,
        m: &Mensagem,
        l: &zap_api::PreviaLink,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let em_pe = cartao_em_pe(l);
        let grande = if l.largura > 0 {
            self.midia_imagem(m, cx)
        } else {
            None
        };
        let imagem = grande.or_else(|| l.miniatura.then(|| self.miniatura(m, cx)).flatten());
        let youtube = video_do_youtube(&l.url);
        let altura = if l.largura > 0 {
            (CARTAO * l.altura as f32 / l.largura as f32).clamp(100., CARTAO)
        } else {
            CARTAO * 9. / 16.
        };
        let capa = imagem.map(|i| {
            let foto = img(i)
                .size_full()
                .aspect_ratio(if em_pe { CARTAO / altura } else { 1. })
                .object_fit(gpui::ObjectFit::Cover);
            if !em_pe {
                return div()
                    .size(px(88.))
                    .flex_none()
                    .child(foto.rounded_l(px(6.)));
            }
            let foto = foto.rounded_t(px(6.));
            div()
                .relative()
                .w_full()
                .h(px(altura))
                .flex_none()
                .child(foto)
                .when(youtube, |d| {
                    d.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                div()
                                    .size(px(57.))
                                    .rounded_full()
                                    .bg(gpui::black().opacity(0.5))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(icone(Icone::Tocar, px(36.), gpui::white())),
                            ),
                    )
                    .child(
                        icone(Icone::Youtube, px(28.), gpui::white().opacity(0.85))
                            .absolute()
                            .right(px(8.))
                            .bottom(px(6.)),
                    )
                })
        });
        let url = l.url.clone();
        div()
            .id(SharedString::from(format!("previa-{}", m.id)))
            .when(em_pe, |d| d.w(px(CARTAO)).flex_col())
            .when(!em_pe, |d| d.max_w(px(420.)))
            .rounded(px(6.))
            .overflow_hidden()
            .bg(t.fundo_citacao)
            .flex()
            .cursor_pointer()
            .children(capa)
            .child(
                div()
                    .when(!em_pe, |d| d.flex_1())
                    .min_w_0()
                    .px(px(10.))
                    .py(px(8.))
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .when(!l.titulo.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(13.6))
                                .font_weight(FontWeight::SEMIBOLD)
                                .line_clamp(2)
                                .child(l.titulo.clone()),
                        )
                    })
                    .when(!l.descricao.is_empty(), |d| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(t.texto_secundario)
                                .map(|d| if em_pe { d.truncate() } else { d.line_clamp(2) })
                                .child(l.descricao.clone()),
                        )
                    })
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(t.texto_secundario)
                            .truncate()
                            .child(dominio(&l.url).to_owned()),
                    ),
            )
            .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url)))
            .into_any_element()
    }

    fn render_reacoes(&self, m: &Mensagem) -> Option<AnyElement> {
        if m.reacoes.is_empty() {
            return None;
        }
        let t = &self.tema;
        let mut emojis: Vec<(String, usize)> = Vec::new();
        for r in &m.reacoes {
            if r.emoji.is_empty() {
                continue;
            }
            match emojis.iter_mut().find(|(e, _)| *e == r.emoji) {
                Some((_, n)) => *n += 1,
                None => emojis.push((r.emoji.clone(), 1)),
            }
        }
        if emojis.is_empty() {
            return None;
        }
        let total: usize = emojis.iter().map(|(_, n)| n).sum();
        Some(
            div()
                .mt(px(-7.))
                .mx(px(10.))
                .px(px(6.))
                .h(px(24.))
                .rounded_full()
                .bg(t.balao_entrada)
                .border_1()
                .border_color(t.fundo_conversa)
                .flex()
                .items_center()
                .gap(px(2.))
                .text_size(px(14.))
                .children(emojis.iter().take(3).map(|(e, _)| div().child(e.clone())))
                .when(total > 1, |d| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .text_color(t.texto_secundario)
                            .child(total.to_string()),
                    )
                })
                .into_any_element(),
        )
    }
}

/// Quantos espaços sem quebra reservam, no fim do texto, a largura da hora (e de "Editada", estrela e tiques).
fn espacador(m: &Mensagem) -> usize {
    // Espaço de ~3,6 px na fonte do balão; a hora "13:35" com a margem ocupa ~40 px.
    let mut px = 44.;
    if m.de_mim && !m.apagada {
        px += 19.;
    }
    if m.editada && !m.apagada {
        px += 44.;
    }
    if m.favorita {
        px += 15.;
    }
    (px / 3.6_f32).ceil() as usize
}

#[cfg(test)]
mod testes {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn alternar_marca_o_album_inteiro_e_desmarca_quando_ja_estava() {
        let ids = ["a".to_owned(), "b".to_owned()];
        let mut selecao = HashSet::from(["b".to_owned(), "z".to_owned()]);
        alternar(&mut selecao, &ids);
        assert_eq!(selecao.len(), 3);
        alternar(&mut selecao, &ids);
        assert_eq!(selecao, HashSet::from(["z".to_owned()]));
    }

    #[test]
    fn espacador_reserva_a_largura_da_hora() {
        let recebida = Mensagem::default();
        let minha_editada = Mensagem {
            de_mim: true,
            editada: true,
            ..Mensagem::default()
        };
        // A hora sozinha ocupa ~44 px; tiques e "Editada" somam ~63 px a mais.
        assert!(espacador(&recebida) >= 12);
        assert!(espacador(&minha_editada) >= espacador(&recebida) + 17);
    }

    #[test]
    fn tamanho_em_unidades_brasileiras() {
        assert_eq!(tamanho(512), "512 B");
        assert_eq!(tamanho(39_800), "39 KB");
        assert_eq!(tamanho(2_300_000), "2 MB");
        assert_eq!(tamanho(1_048_500), "1 MB");
        // Só acima de 1 GB aparece a casa decimal.
        assert_eq!(tamanho(1_825_361_101), "1,7 GB");
    }

    #[test]
    fn destaques_nao_se_sobrepoem() {
        let rico = formatar(
            "*negrito _e itálico_* https://x.com",
            &BTreeMap::new(),
            false,
        );
        let d = destaques(&rico, &Tema::escuro());
        for par in d.windows(2) {
            assert!(
                par[0].0.end <= par[1].0.start,
                "{:?}",
                d.iter().map(|x| x.0.clone()).collect::<Vec<_>>()
            );
        }
        assert!(
            d.iter().any(|(_, h)| h.underline.is_some()),
            "link sublinhado"
        );
        assert!(
            d.iter()
                .any(|(_, h)| h.font_style == Some(FontStyle::Italic)
                    && h.font_weight == Some(FontWeight::BOLD))
        );
    }
}
