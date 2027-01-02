//! Foto, vídeo, GIF, figurinha e documento no balão, com o estado do download por cima, nas
//! medidas do WhatsApp Web.

use std::sync::Arc;

use gpui::{
    AnyElement, Context, Div, FontWeight, Hsla, ObjectFit, RenderImage, SharedString, div, img,
    prelude::*, px,
};

use crate::api::Mensagem;
use crate::app::{Destino, Zap, chave_midia};
use crate::modelo::baixa::{Baixa, Controle};
use crate::modelo::documento::{Folha, e_pdf, extensao, folha, tem_previa};
use crate::modelo::quadro::{LADO, Quadro, caixa, em_hd};
use crate::telas::balao::tamanho;
use crate::ui::comum::girador_de_baixa;
use crate::ui::icone::{Icone, icone};

/// Lado da figurinha.
const FIGURINHA: f32 = 190.;

fn quadro_de(m: &Mensagem) -> Option<Quadro> {
    let gif = m.midia.as_ref().is_some_and(|d| d.gif);
    match m.tipo.as_str() {
        _ if m.apagada => None,
        "imagem" => Some(Quadro::Foto),
        "video" if gif => Some(Quadro::Gif),
        "video" => Some(Quadro::Video),
        _ => None,
    }
}

/// Largura e altura da foto, do vídeo ou da figurinha no balão.
fn medida(m: &Mensagem) -> (f32, f32) {
    let (largura, altura) = m.midia.as_ref().map_or((0, 0), |d| (d.largura, d.altura));
    match quadro_de(m) {
        Some(q) => caixa(q, largura, altura, m.texto.chars().count()),
        None => (FIGURINHA, FIGURINHA),
    }
}

/// A largura que o balão segue: a da foto, do vídeo, do álbum ou do documento.
pub(super) fn largura_da_midia(m: &Mensagem) -> Option<f32> {
    if matches!(m.tipo.as_str(), "documento" | "album") && !m.apagada {
        return Some(LADO);
    }
    quadro_de(m).map(|_| medida(m).0)
}

/// O texto escrito junto do documento; o nome do arquivo repetido não conta.
pub(super) fn legenda_do_documento(m: &Mensagem) -> &str {
    let nome = m.midia.as_ref().map_or("", |d| d.nome_arquivo.as_str());
    if nome.is_empty() || m.texto == nome {
        ""
    } else {
        &m.texto
    }
}

/// O documento abre como PDF dentro da janela.
pub(super) fn e_pdf_da(m: &Mensagem) -> bool {
    let (nome, mime) = m
        .midia
        .as_ref()
        .map_or(("", ""), |d| (d.nome_arquivo.as_str(), d.mime.as_str()));
    e_pdf(if nome.is_empty() { &m.texto } else { nome }, mime)
}

/// Como a foto ou o vídeo entra no balão: sozinho, na medida dele, ou numa célula do álbum.
pub(super) struct Moldura {
    pub largura: f32,
    pub altura: f32,
    /// Sombra embaixo, para a hora aparecer sobre a foto.
    pub sombra: bool,
    pub meta: Option<AnyElement>,
    /// Última célula do álbum: quantas faltam mostrar e a mídia que o clique abre.
    pub restantes: Option<(usize, Mensagem)>,
}

fn centro() -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
}

/// Fundo dos botões sobre a foto.
fn fundo_do_controle() -> gpui::Rgba {
    gpui::rgba(0x0b14_1a59)
}

fn botao_redondo(i: Icone, lado: f32) -> Div {
    centro().child(
        div()
            .size(px(50.))
            .rounded_full()
            .bg(fundo_do_controle())
            .flex()
            .items_center()
            .justify_center()
            .child(icone(i, px(lado), gpui::white())),
    )
}

/// O botão de baixar com o tamanho do arquivo, ou o anel girando com o X de cancelar.
pub(super) fn controle_da_baixa(id: &str, controle: Controle, bytes: u64) -> Div {
    let branco = gpui::white();
    match controle {
        Controle::Baixar if bytes == 0 => botao_redondo(Icone::Baixar, 24.),
        Controle::Baixar => centro().child(
            div()
                .h(px(50.))
                .pl(px(13.))
                .pr(px(18.))
                .rounded_full()
                .bg(fundo_do_controle())
                .flex()
                .flex_none()
                .items_center()
                .gap(px(5.))
                .text_size(px(13.))
                .text_color(branco)
                .child(icone(Icone::Baixar, px(24.), branco))
                .child(tamanho(bytes)),
        ),
        Controle::Cancelar => centro().child(
            div()
                .relative()
                .size(px(50.))
                .child(
                    div()
                        .absolute()
                        .inset(px(3.))
                        .rounded_full()
                        .bg(fundo_do_controle())
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icone(Icone::Fechar, px(24.), branco)),
                )
                .child(div().absolute().inset_0().child(girador_de_baixa(
                    SharedString::from(format!("baixando-{id}")),
                    px(50.),
                    branco.opacity(0.9),
                ))),
        ),
    }
}

/// O estado do documento, à direita do nome (34 px).
fn controle_do_documento(id: &str, baixa: Option<&Baixa>, cor: gpui::Hsla) -> Div {
    let lugar = div()
        .relative()
        .size(px(34.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center();
    match baixa {
        Some(Baixa::Baixando | Baixa::Pedindo) => lugar
            .child(icone(Icone::Fechar, px(20.), cor))
            .child(div().absolute().inset(px(1.)).child(girador_de_baixa(
                SharedString::from(format!("baixando-{id}")),
                px(32.),
                cor,
            ))),
        Some(Baixa::Perdida | Baixa::Salvo) => lugar,
        _ => lugar.child(icone(Icone::Baixar, px(34.), cor)),
    }
}

/// A folha colorida com o tipo escrito ou desenhado em branco.
fn folha_do_documento(nome: &str, mime: &str) -> Div {
    let (tipo, letra) = folha(nome, mime);
    // A cor da folha, a marca branca desenhada nela e a fonte da letra.
    let (cor, marca, fonte) = match tipo {
        Folha::Word => (0x2e6ac5, None, 12.),
        Folha::Xls => (0x218d51, None, 12.),
        Folha::Ppt => (0xcb5031, None, 12.),
        Folha::Pdf => (0xd10335, None, 8.),
        Folha::Geral => (0x757778, None, 7.),
        Folha::Texto => (0x027eb5, Some(Icone::MarcaLinhas), 7.),
        Folha::SemExtensao => (0x757778, Some(Icone::MarcaLinhas), 7.),
        Folha::Csv => (0x1daa61, Some(Icone::MarcaTabela), 7.),
        Folha::Keynote => (0xffb938, Some(Icone::MarcaApresentacao), 7.),
    };
    // A folha do Material ocupa 2/3 x 5/6 do quadrado: com 36 px ela enche os 24 x 30 do lugar. A
    // dobra e a marca são desenhadas no mesmo quadro, por cima dela.
    let (largura, altura, lado) = (26., 30., 36.);
    let no_quadro = |i: Icone, cor: Hsla| {
        icone(i, px(lado), cor)
            .absolute()
            .left(px((largura - lado) / 2.))
            .top(px((altura - lado) / 2.))
    };
    div()
        .relative()
        .w(px(largura))
        .h(px(altura))
        .flex_none()
        .child(no_quadro(Icone::FolhaLisa, gpui::rgb(cor).into()))
        .child(no_quadro(Icone::FolhaDobra, gpui::white().opacity(0.4)))
        .children(marca.map(|m| no_quadro(m, gpui::white())))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom(px(6.))
                .text_center()
                .text_size(px(fonte))
                .line_height(px(fonte))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(gpui::white())
                .child(letra),
        )
}

impl Zap {
    /// A miniatura desfocada nesta medida, preparada uma vez.
    fn miniatura_desfocada(
        &mut self,
        m: &Mensagem,
        medida: (f32, f32),
        cx: &mut Context<Self>,
    ) -> Option<Arc<RenderImage>> {
        let miniatura = self.miniatura(m, cx)?;
        let chave = format!("{}@{:.0}x{:.0}", chave_midia(m), medida.0, medida.1);
        if let Some(pronta) = self.desfocadas.get(&chave) {
            return pronta.clone();
        }
        self.desfocadas.insert(chave.clone(), None);
        cx.spawn(async move |this, cx| {
            let pronta = cx
                .background_spawn(async move {
                    crate::midia::desfoque::desfocada(miniatura.bytes(), medida)
                })
                .await;
            this.update(cx, |z, cx| {
                z.desfocadas.insert(chave, pronta);
                cx.notify();
            })
            .ok();
        })
        .detach();
        None
    }

    /// Clique na foto, no vídeo ou no GIF, conforme o estado do download.
    fn clicar_na_midia(&mut self, m: &Mensagem, cx: &mut Context<Self>) {
        let gif = quadro_de(m) == Some(Quadro::Gif);
        let baixa = self.baixas.get(&chave_midia(m)).cloned();
        match baixa.as_ref().map(Baixa::controle) {
            Some(Some(Controle::Cancelar)) => self.cancelar_baixa(m, cx),
            Some(Some(Controle::Baixar)) if gif => self.repetir_video(m, cx),
            Some(Some(Controle::Baixar)) => self.baixar_midia(m.clone(), Destino::Balao, cx),
            Some(None) if baixa == Some(Baixa::Perdida) => self.avisar_perdida(m, cx),
            _ if gif => self.repetir_gif(m, cx),
            _ => self.abrir_visualizador(m, cx),
        }
    }

    /// A foto, o vídeo, o GIF tocando ou a figurinha, com a hora por cima quando não há legenda.
    pub(super) fn render_visual(
        &mut self,
        m: &Mensagem,
        meta: Option<AnyElement>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (largura, altura) = medida(m);
        let moldura = Moldura {
            largura,
            altura,
            sombra: meta.is_some(),
            meta,
            restantes: None,
        };
        self.render_na_moldura(m, moldura, cx)
    }

    pub(super) fn render_na_moldura(
        &mut self,
        m: &Mensagem,
        moldura: Moldura,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let midia = m.midia.clone().unwrap_or_default();
        let tipo = quadro_de(m);
        let Moldura {
            largura,
            altura,
            sombra,
            meta,
            restantes,
        } = moldura;
        let coberta = restantes.is_some();
        let unica = midia.visualizacao_unica;
        let cheia = match tipo {
            Some(Quadro::Video | Quadro::Gif) if unica => None,
            Some(Quadro::Video | Quadro::Gif) => self.previa_do_video(m, cx),
            _ => self.midia_imagem(m, cx),
        };
        let quadro = if tipo == Some(Quadro::Gif) && !unica {
            self.quadro_do_gif(m, cx)
        } else {
            None
        };
        let previa = if cheia.is_none() && quadro.is_none() && midia.miniatura {
            self.miniatura_desfocada(m, (largura, altura), cx)
        } else {
            None
        };
        let chave = chave_midia(m);
        let controle = self
            .baixas
            .get(&chave)
            .map_or(Some(None), |b| Some(b.controle()))
            .flatten();
        let parada = controle.is_none() && !unica && !coberta && !self.baixas.contains_key(&chave);
        let controle = controle.filter(|_| !coberta);
        let tocar = parada && tipo == Some(Quadro::Video);
        let repetir = parada && tipo == Some(Quadro::Gif) && self.gif_parou(&chave);
        let sombra = sombra || tipo == Some(Quadro::Video);
        let hd = tipo.is_some_and(|q| em_hd(q, midia.largura, midia.altura)) && !unica;
        let arredondar = px(6.);
        let alvo = restantes
            .as_ref()
            .map_or_else(|| m.clone(), |(_, primeira)| primeira.clone());
        div()
            .id(SharedString::from(format!("visual-{}", m.id)))
            .relative()
            .w(px(largura))
            .h(px(altura))
            .flex_none()
            .rounded(arredondar)
            .overflow_hidden()
            .when(tipo == Some(Quadro::Video), |d| {
                d.bg(gpui::rgb(0x0054_656f))
            })
            .when(
                tipo == Some(Quadro::Foto) && previa.is_none() && cheia.is_none(),
                |d| d.bg(t.fundo_citacao),
            )
            .cursor_pointer()
            .when_some(previa, |d, i| {
                d.child(
                    img(i)
                        .size_full()
                        .rounded(arredondar)
                        .object_fit(ObjectFit::Fill),
                )
            })
            .when_some(cheia, |d, i| {
                // Sem a proporção do balão, o gpui usa a da foto: a alta sairia pelo topo, e não
                // pelo meio.
                d.child(
                    img(i)
                        .size_full()
                        .aspect_ratio(largura / altura)
                        .rounded(arredondar)
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when_some(quadro, |d, q| {
                d.child(
                    img(q)
                        .absolute()
                        .inset_0()
                        .size_full()
                        .aspect_ratio(largura / altura)
                        .rounded(arredondar)
                        .object_fit(ObjectFit::Cover),
                )
            })
            .when(sombra, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(28.))
                        .rounded_b(arredondar)
                        .bg(gpui::linear_gradient(
                            0.,
                            gpui::linear_color_stop(gpui::rgba(0x0b14_1a80), 0.),
                            gpui::linear_color_stop(gpui::rgba(0x0b14_1a00), 1.),
                        )),
                )
            })
            .when_some(meta, |d, meta| {
                d.child(div().absolute().right(px(5.)).bottom(px(3.)).child(meta))
            })
            .when(hd && tipo == Some(Quadro::Foto) && !coberta, |d| {
                d.child(div().absolute().left(px(3.)).bottom(px(2.)).child(icone(
                    Icone::Hd,
                    px(20.),
                    gpui::white(),
                )))
            })
            .when(tipo == Some(Quadro::Video) && !unica && !coberta, |d| {
                let duracao = std::time::Duration::from_secs(midia.duracao as u64);
                d.child(
                    div()
                        .absolute()
                        .left(px(6.))
                        .bottom(px(3.))
                        .h(px(15.))
                        .flex()
                        .items_center()
                        .gap(px(3.))
                        .text_size(px(11.))
                        .line_height(px(15.))
                        .text_color(gpui::white())
                        .child(if hd {
                            icone(Icone::Hd, px(20.), gpui::white())
                        } else {
                            icone(Icone::VideoCheio, px(16.), gpui::white())
                        })
                        .when(midia.duracao > 0, |d| {
                            d.child(crate::midia::audio::minutos(duracao))
                        }),
                )
            })
            .when(tocar, |d| d.child(botao_redondo(Icone::Tocar, 38.)))
            .when(repetir, |d| d.child(botao_redondo(Icone::Gif, 24.)))
            .when_some(controle, |d, c| {
                d.child(controle_da_baixa(&m.id, c, midia.tamanho))
            })
            .when(unica, |d| {
                d.child(
                    centro()
                        .bg(t.fundo_citacao)
                        .text_color(t.texto_secundario)
                        .child("Visualização única: abra no celular"),
                )
            })
            .when_some(restantes, |d, (quantas, _)| {
                d.child(
                    centro()
                        .rounded(arredondar)
                        .bg(gpui::rgba(0x0b14_1a99))
                        .text_size(px(32.))
                        .text_color(gpui::white())
                        .child(format!("+{quantas}")),
                )
            })
            .on_click(cx.listener(move |z, _, _, cx| {
                if coberta {
                    z.abrir_visualizador(&alvo, cx);
                } else if !unica && tipo.is_some() {
                    z.clicar_na_midia(&alvo, cx);
                }
            }))
            .into_any_element()
    }

    /// O cartão do documento: a folha do tipo, o nome e os detalhes, com a prévia das páginas em
    /// cima quando a mensagem traz uma.
    pub(super) fn render_documento(&mut self, m: &Mensagem, cx: &mut Context<Self>) -> AnyElement {
        let t = self.tema.clone();
        let midia = m.midia.clone().unwrap_or_default();
        let nome = if !midia.nome_arquivo.is_empty() {
            midia.nome_arquivo.clone()
        } else if !m.texto.is_empty() {
            m.texto.clone()
        } else {
            "Sem título".to_owned()
        };
        let previa = if midia.miniatura && tem_previa(&nome, &midia.mime) {
            self.miniatura(m, cx)
        } else {
            None
        };
        let detalhes: Vec<String> = [
            match midia.paginas {
                0 => None,
                1 => Some("1 página".to_owned()),
                n => Some(format!("{n} páginas")),
            },
            Some(extensao(&nome, &midia.mime).to_uppercase()),
            (midia.tamanho > 0).then(|| tamanho(midia.tamanho)),
        ]
        .into_iter()
        .flatten()
        .filter(|d| !d.is_empty())
        .collect();
        let baixa = self.baixas.get(&chave_midia(m)).cloned();
        let pdf = e_pdf_da(m);
        let controle = controle_do_documento(&m.id, baixa.as_ref(), t.texto_secundario);
        // No PDF, o clique no cartão abre as páginas e a seta continua salvando em Downloads.
        let com_seta = baixa
            .as_ref()
            .is_none_or(|b| b.controle() == Some(Controle::Baixar));
        let controle = if pdf && com_seta {
            let mm = m.clone();
            controle
                .id(SharedString::from(format!("baixar-doc-{}", m.id)))
                .on_click(cx.listener(move |z, _, _, cx| {
                    cx.stop_propagation();
                    z.abrir_midia(mm.clone(), true, cx);
                }))
                .into_any_element()
        } else {
            controle.into_any_element()
        };
        let mm = m.clone();
        div()
            .id(SharedString::from(format!("doc-{}", m.id)))
            .w(px(LADO))
            .rounded(px(6.))
            .overflow_hidden()
            .bg(t.fundo_citacao)
            .cursor_pointer()
            .when_some(previa, |d, i| {
                // A primeira página na largura do cartão, cortada embaixo.
                d.child(
                    div()
                        .w_full()
                        .h(px(100.))
                        .overflow_hidden()
                        .child(img(i).w_full().rounded_t(px(6.))),
                )
            })
            .child(
                div()
                    .px(px(19.))
                    .py(px(13.))
                    .flex()
                    .items_start()
                    .child(folha_do_documento(&nome, &midia.mime))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .mx(px(10.))
                            .mt(px(-2.))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .line_height(px(19.))
                                    .line_clamp(2)
                                    .text_ellipsis()
                                    .child(nome.clone()),
                            )
                            .child(
                                div()
                                    .pt(px(3.))
                                    .text_size(px(11.))
                                    .line_height(px(15.))
                                    .text_color(t.texto_secundario)
                                    .truncate()
                                    .child(detalhes.join(" • ")),
                            ),
                    )
                    .child(controle),
            )
            .on_click(
                cx.listener(move |z, _, _, cx| match z.baixas.get(&chave_midia(&mm)) {
                    Some(Baixa::Baixando | Baixa::Pedindo) => z.cancelar_baixa(&mm, cx),
                    Some(Baixa::Perdida) => z.avisar_perdida(&mm, cx),
                    _ if pdf => z.abrir_pdf(&mm, cx),
                    _ => z.abrir_midia(mm.clone(), true, cx),
                }),
            )
            .into_any_element()
    }
}
