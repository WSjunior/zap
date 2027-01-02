//! O PDF aberto na janela: as páginas uma embaixo da outra dentro do visualizador de mídia.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, Context, MouseButton, MouseDownEvent, RenderImage, ScrollEvent, ScrollHandle,
    SharedString, Task, Window, div, img, point, prelude::*, px,
};

use crate::api::Mensagem;
use crate::app::{Destino, Visualizador, Zap, chave_midia};
use crate::midia::pdf::{Documento, ErroPdf, MAIOR_PDF};
use crate::modelo::baixa::{Baixa, aviso_de_perdida};
use crate::modelo::folhas::Folhas;
use crate::modelo::visor::zoom_da_roda;
use crate::ui::comum::{botao_texto, girador};
use crate::ui::icone::{Icone, icone};

/// Quanto o zoom fica parado antes de as páginas serem desenhadas de novo na largura nova.
const SOSSEGO: Duration = Duration::from_millis(200);

/// O PDF do visualizador, da espera do download às páginas desenhadas.
pub(crate) struct LeitorPdf {
    /// [`chave_midia`] da mensagem.
    chave: String,
    conteudo: Conteudo,
    rolagem: ScrollHandle,
    zoom: f32,
    /// O download começou aqui: fechar o leitor o cancela.
    baixando: bool,
}

enum Conteudo {
    /// Baixando ou abrindo; o estado do download fica em `Zap::baixas`.
    Esperando,
    Aberto(Aberto),
    /// Não dá para mostrar: o motivo.
    Recusado(String),
}

struct Aberto {
    documento: Documento,
    tamanhos: Vec<(f32, f32)>,
    /// Só as páginas à vista e as vizinhas.
    paginas: HashMap<usize, Pagina>,
}

struct Pagina {
    /// A largura em pixels do último desenho pedido.
    pedida: u32,
    /// O desenho pronto, que fica esticado enquanto o da largura nova não vem.
    imagem: Option<Arc<RenderImage>>,
    /// Largar a tarefa desiste do desenho.
    _desenho: Task<()>,
}

/// O que o botão do recado faz.
#[derive(Clone, Copy)]
enum Saida {
    Baixar(&'static str),
    Sistema,
    Nenhuma,
}

impl LeitorPdf {
    fn area(&self) -> (f32, f32) {
        let area = self.rolagem.bounds().size;
        (f32::from(area.width), f32::from(area.height))
    }

    /// Quanto já rolou, em valores positivos (o GPUI guarda o deslocamento do conteúdo).
    fn rolado(&self) -> (f32, f32) {
        let o = self.rolagem.offset();
        (-f32::from(o.x), -f32::from(o.y))
    }
}

impl Zap {
    /// Abre o PDF da mensagem no visualizador, baixando antes.
    pub(crate) fn abrir_pdf(&mut self, m: &Mensagem, cx: &mut Context<Self>) {
        let chave = chave_midia(m);
        let baixa = self.baixas.get(&chave);
        if baixa == Some(&Baixa::Perdida) {
            self.avisar_perdida(m, cx);
            return;
        }
        let grande = m.midia.as_ref().is_some_and(|d| d.tamanho > MAIOR_PDF);
        let baixando = !grande && !baixa.is_some_and(Baixa::girando);
        self.pdf = Some(LeitorPdf {
            chave,
            conteudo: if grande {
                Conteudo::Recusado("O zap mostra PDFs de até 100 MB, e este é maior.".to_owned())
            } else {
                Conteudo::Esperando
            },
            rolagem: ScrollHandle::new(),
            zoom: 1.,
            baixando,
        });
        self.visualizador = Some(Visualizador::novo(vec![m.clone()], 0));
        if baixando {
            self.baixar_midia(m.clone(), Destino::Ler, cx);
        }
        cx.notify();
    }

    /// O leitor está à espera do arquivo desta mensagem.
    pub(crate) fn pdf_espera(&self, chave: &str) -> bool {
        self.pdf
            .as_ref()
            .is_some_and(|p| p.chave == chave && matches!(p.conteudo, Conteudo::Esperando))
    }

    pub(crate) fn pdf_chegou(&mut self, chave: &str, bytes: Vec<u8>, cx: &mut Context<Self>) {
        let chave = chave.to_owned();
        cx.spawn(async move |this, cx| {
            let lido = cx
                .background_spawn(async move {
                    let documento = crate::midia::pdf::abrir(bytes)?;
                    let tamanhos = documento.tamanhos();
                    Ok::<_, ErroPdf>((documento, tamanhos))
                })
                .await;
            this.update(cx, |z, cx| {
                if !z.pdf_espera(&chave) {
                    return;
                }
                if let Some(p) = z.pdf.as_mut() {
                    p.conteudo = match lido {
                        Ok((documento, tamanhos)) => Conteudo::Aberto(Aberto {
                            documento,
                            tamanhos,
                            paginas: HashMap::new(),
                        }),
                        Err(e) => Conteudo::Recusado(e.to_string()),
                    };
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// Larga o PDF quando o visualizador não o mostra mais.
    pub(super) fn recolher_pdf(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.pdf.as_ref() else {
            return;
        };
        let aberta = self
            .visualizador
            .as_ref()
            .and_then(|v| v.itens.get(v.atual));
        if aberta.is_some_and(|m| chave_midia(m) == p.chave) {
            return;
        }
        let Some(p) = self.pdf.take() else {
            return;
        };
        match p.conteudo {
            Conteudo::Aberto(a) => {
                for imagem in a.paginas.into_values().filter_map(|p| p.imagem) {
                    cx.drop_image(imagem, None);
                }
            }
            Conteudo::Esperando if p.baixando => self.cancelar_baixa_de(&p.chave, cx),
            _ => {}
        }
    }

    /// `ponto` é o que fica parado, medido a partir do centro da área.
    pub(super) fn ampliar_pdf(&mut self, vezes: f32, ponto: (f32, f32), cx: &mut Context<Self>) {
        if let Some(p) = self.pdf.as_mut()
            && let Conteudo::Aberto(a) = &p.conteudo
        {
            let folhas = Folhas::novas(&a.tamanhos, p.area(), p.zoom);
            let (zoom, (x, y)) = folhas.aproximar(vezes, ponto, p.rolado());
            p.zoom = zoom;
            p.rolagem.set_offset(point(px(-x), px(-y)));
            cx.notify();
        }
    }

    /// Anda com as páginas junto do ponteiro.
    pub(super) fn arrastar_pdf(&mut self, passo: gpui::Point<gpui::Pixels>) {
        if let Some(p) = &self.pdf {
            p.rolagem.set_offset(p.rolagem.offset() + passo);
        }
    }

    pub(super) fn render_pdf(
        &mut self,
        m: &Mensagem,
        area: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(p) = self.pdf.as_ref() else {
            return div().into_any_element();
        };
        match &p.conteudo {
            Conteudo::Aberto(_) => self.render_paginas(area, window, cx),
            Conteudo::Recusado(motivo) => {
                let motivo = motivo.clone();
                self.render_recado(m, motivo, Saida::Sistema, cx)
            }
            Conteudo::Esperando => {
                let (motivo, saida) = match self.baixas.get(&p.chave) {
                    None | Some(Baixa::Baixando | Baixa::Pedindo | Baixa::Salvo) => {
                        return girador("abrindo-pdf", px(50.), self.tema.destaque, &self.tema);
                    }
                    Some(Baixa::Indisponivel) => (
                        "O documento não está mais no servidor do WhatsApp.".to_owned(),
                        Saida::Baixar("Pedir ao celular"),
                    ),
                    Some(Baixa::Perdida) => (
                        aviso_de_perdida(&m.tipo, false).1.to_owned(),
                        Saida::Nenhuma,
                    ),
                    Some(Baixa::Falhou(motivo)) => (
                        format!("Não foi possível baixar: {motivo}"),
                        Saida::Baixar("Tentar de novo"),
                    ),
                    Some(Baixa::Cancelada) => (
                        "O download foi cancelado.".to_owned(),
                        Saida::Baixar("Baixar"),
                    ),
                };
                self.render_recado(m, motivo, saida, cx)
            }
        }
    }

    /// No lugar das páginas: o que houve e o que dá para fazer.
    fn render_recado(
        &self,
        m: &Mensagem,
        motivo: String,
        saida: Saida,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = &self.tema;
        let rotulo = match saida {
            Saida::Baixar(rotulo) => Some(rotulo),
            Saida::Sistema => Some("Abrir em outro programa"),
            Saida::Nenhuma => None,
        };
        let m = m.clone();
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(16.))
            .child(icone(Icone::DocumentoCheio, px(72.), t.texto_secundario))
            .child(
                div()
                    .max_w(px(420.))
                    .text_center()
                    .text_size(px(16.))
                    .child(motivo),
            )
            .children(rotulo.map(|rotulo| {
                botao_texto("saida-do-pdf", rotulo, true, false, t).on_click(cx.listener(
                    move |z, _, _, cx| match saida {
                        Saida::Baixar(_) => {
                            if let Some(p) = z.pdf.as_mut() {
                                p.baixando = true;
                            }
                            z.baixar_midia(m.clone(), Destino::Ler, cx);
                        }
                        _ => z.abrir_midia(m.clone(), false, cx),
                    },
                ))
            }))
            .into_any_element()
    }

    fn render_paginas(
        &mut self,
        area: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let densidade = window.scale_factor();
        let arrastando = self
            .visualizador
            .as_ref()
            .is_some_and(|v| v.arrasto.is_some());
        let Some(p) = self.pdf.as_mut() else {
            return div().into_any_element();
        };
        let topo = p.rolado().1;
        let Conteudo::Aberto(a) = &mut p.conteudo else {
            return div().into_any_element();
        };
        let folhas = Folhas::novas(&a.tamanhos, area, p.zoom);
        let (a_vista, proximas) = (folhas.a_vista(topo), folhas.proximas(topo));
        let longe: Vec<usize> = a
            .paginas
            .keys()
            .copied()
            .filter(|n| !proximas.contains(n))
            .collect();
        for n in longe {
            if let Some(imagem) = a.paginas.remove(&n).and_then(|p| p.imagem) {
                cx.drop_image(imagem, None);
            }
        }
        for n in proximas.clone() {
            // A vizinha é desenhada sem o zoom, e de novo, nítida, quando aparece.
            let zoom = if a_vista.contains(&n) { p.zoom } else { 1. };
            let largura = (folhas.largura * zoom * densidade).ceil() as u32;
            let antes = a.paginas.get(&n);
            if antes.is_some_and(|p| p.pedida == largura || !a_vista.contains(&n)) {
                continue;
            }
            let imagem = antes.and_then(|p| p.imagem.clone());
            let espera = imagem.is_some();
            let (documento, chave) = (a.documento.clone(), p.chave.clone());
            let desenho = cx.spawn(async move |this, cx| {
                if espera {
                    cx.background_executor().timer(SOSSEGO).await;
                }
                let pronta = cx
                    .background_spawn(async move { documento.desenhar(n, largura) })
                    .await;
                this.update(cx, |z, cx| z.pagina_desenhada(&chave, n, pronta, cx))
                    .ok();
            });
            a.paginas.insert(
                n,
                Pagina {
                    pedida: largura,
                    imagem,
                    _desenho: desenho,
                },
            );
        }
        let (largura, altura) = folhas.tamanho();
        let (esquerda, da_pagina) = (folhas.esquerda(), folhas.largura * folhas.zoom);
        let paginas: Vec<AnyElement> = proximas
            .map(|n| {
                let faixa = &folhas.faixas[n];
                let imagem = a.paginas.get(&n).and_then(|p| p.imagem.clone());
                div()
                    .absolute()
                    .left(px(esquerda))
                    .top(px(faixa.start))
                    .w(px(da_pagina))
                    .h(px(faixa.end - faixa.start))
                    .bg(gpui::white())
                    .shadow_md()
                    .children(imagem.map(|i| {
                        img(i)
                            .absolute()
                            .inset_0()
                            .size_full()
                            .object_fit(gpui::ObjectFit::Fill)
                    }))
                    .into_any_element()
            })
            .collect();
        let onde = format!("Página {} de {}", folhas.atual(topo) + 1, a.tamanhos.len());
        div()
            .relative()
            .size_full()
            .bg(self.tema.fundo_citacao)
            .child(
                div()
                    .id("paginas-do-pdf")
                    .size_full()
                    .overflow_scroll()
                    .track_scroll(&p.rolagem)
                    .cursor_grab()
                    .when(arrastando, |d| d.cursor_grabbing())
                    .child(
                        div()
                            .id("folhas-do-pdf")
                            .relative()
                            .flex_none()
                            .w(px(largura))
                            .h(px(altura))
                            .children(paginas)
                            // No filho: com o Ctrl, a roda não chega a rolar as páginas.
                            .on_scroll(cx.listener(|z, e: &ScrollEvent, _, cx| {
                                if e.modifiers.secondary(cx)
                                    && let Some(p) = &z.pdf
                                {
                                    cx.stop_propagation();
                                    let linha = px(20.);
                                    let linhas = e.delta.pixel_delta(linha).y / linha;
                                    let d = e.position - p.rolagem.bounds().center();
                                    let ponto = (f32::from(d.x), f32::from(d.y));
                                    z.ampliar_pdf(zoom_da_roda(linhas), ponto, cx);
                                }
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|z, e: &MouseDownEvent, _, cx| {
                                    if let Some(v) = z.visualizador.as_mut() {
                                        v.arrasto = Some(e.position);
                                        cx.notify();
                                    }
                                }),
                            ),
                    ),
            )
            .child(
                div()
                    .absolute()
                    .bottom(px(16.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .px(px(12.))
                            .py(px(4.))
                            .rounded_full()
                            .bg(gpui::rgba(0x0b14_1acc))
                            .text_size(px(13.))
                            .text_color(gpui::white())
                            .child(SharedString::from(onde)),
                    ),
            )
            .into_any_element()
    }

    fn pagina_desenhada(
        &mut self,
        chave: &str,
        n: usize,
        pronta: Option<Arc<RenderImage>>,
        cx: &mut Context<Self>,
    ) {
        let Some(nova) = pronta else {
            log::warn!("a página {} do PDF não pôde ser desenhada", n + 1);
            return;
        };
        if let Some(p) = self.pdf.as_mut().filter(|p| p.chave == chave)
            && let Conteudo::Aberto(a) = &mut p.conteudo
            && let Some(pagina) = a.paginas.get_mut(&n)
        {
            if let Some(velha) = pagina.imagem.replace(nova) {
                cx.drop_image(velha, None);
            }
            cx.notify();
        }
    }
}
