//! Conversa aberta: cabeçalho, lista de mensagens sobre o fundo de desenhos e rodapé (lev. §3).

use gpui::{
    AnyElement, Context, FontWeight, MouseButton, MouseDownEvent, Window, div, list, prelude::*, px,
};
use jiff::Timestamp;

use crate::api::ConversaExt;
use crate::app::{Painel, Zap};
use crate::datas;
use crate::tema::{fonte, medida};
use crate::ui::comum::{avatar, botao_icone};
use crate::ui::icone::{Icone, icone};

impl Zap {
    pub(crate) fn render_conversa(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let Some(a) = self.aberta.as_ref() else {
            return div().into_any_element();
        };
        let lista_estado = a.lista.clone();
        let carregando = !a.carregada;
        let tamanho = window.viewport_size();
        let rodape: AnyElement = if self.selecao.is_some() {
            self.render_barra_selecao(cx).into_any_element()
        } else {
            self.render_compositor(window, cx).into_any_element()
        };
        let mensagens = list(
            lista_estado,
            cx.processor(|z, ix, window, cx| z.render_linha(ix, window, cx)),
        )
        .size_full()
        .px(px(super::balao::RECUO_LISTA))
        .pb(px(8.));
        div()
            .id("conversa")
            // Seleção de texto nos balões: o arraste é acompanhado pela conversa inteira, e
            // um clique fora do texto desfaz a seleção.
            .on_mouse_move(
                cx.listener(|z, e: &gpui::MouseMoveEvent, _, cx| z.arrastar_selecao_texto(e, cx)),
            )
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|z, _, _, cx| {
                    if z.selecao_texto.take().is_some() {
                        cx.notify();
                    }
                }),
            )
            .flex_1()
            .min_w(px(360.))
            .h_full()
            .flex()
            .flex_col()
            .border_l_1()
            .border_color(t.divisoria)
            .child(self.render_cabecalho_conversa(cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .bg(t.fundo_conversa)
                    .overflow_hidden()
                    .child(self.fundo_desenhos(f32::from(tamanho.width), f32::from(tamanho.height)))
                    .child(mensagens)
                    .when(carregando, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(16.))
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .child(
                                    div()
                                        .px(px(14.))
                                        .py(px(6.))
                                        .rounded_full()
                                        .bg(t.fundo_sistema)
                                        .text_size(px(12.5))
                                        .text_color(t.texto_secundario)
                                        .child("Carregando mensagens…"),
                                ),
                        )
                    })
                    .child(self.render_botao_fim(cx)),
            )
            .child(rodape)
            .into_any_element()
    }

    /// Botão flutuante "ir para o fim" quando a lista não está no fim.
    fn render_botao_fim(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let Some(a) = self.aberta.as_ref() else {
            return div().into_any_element();
        };
        // A lista para de seguir o fim quando o usuário rola para cima e volta a seguir quando ele
        // chega ao fim. `is_scrolled_to_end` só responde com todas as alturas medidas (conversa curta).
        let no_fim = a.linhas.is_empty()
            || a.lista.is_following_tail()
            || a.lista.is_scrolled_to_end() == Some(true);
        if no_fim {
            return div().into_any_element();
        }
        let nao_lidas = self.conversa_aberta().map_or(0, |c| c.nao_lidas);
        div()
            .id("ir-fim")
            .absolute()
            .bottom(px(16.))
            .right(px(20.))
            .size(px(42.))
            .rounded_full()
            .bg(t.fundo_menu)
            .shadow_md()
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .child(icone(Icone::Expandir, px(26.), t.texto_secundario))
            .when(nao_lidas > 0, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(-6.))
                        .right(px(-4.))
                        .min_w(px(20.))
                        .h(px(20.))
                        .px(px(5.))
                        .rounded_full()
                        .bg(t.fundo_selo)
                        .text_color(t.texto_selo)
                        .text_size(px(11.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(nao_lidas.to_string()),
                )
            })
            .on_click(cx.listener(|z, _, _, cx| {
                if let Some(a) = z.aberta.as_ref() {
                    a.lista.scroll_to_end();
                    a.lista.set_follow_mode(gpui::FollowMode::Tail);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// Subtítulo do cabeçalho: digitando, online, visto por último ou membros do grupo.
    pub(crate) fn subtitulo(&self) -> (String, bool) {
        let Some(a) = self.aberta.as_ref() else {
            return (String::new(), false);
        };
        if let Some((quem, (estado, _))) = a.digitando.iter().next() {
            let verbo = if estado == "gravando" {
                "gravando áudio…"
            } else {
                "digitando…"
            };
            if let Some(g) = &a.grupo {
                let nome = g
                    .participantes
                    .iter()
                    .find(|p| p.jid == *quem)
                    .map(|p| crate::modelo::lista::primeiro_nome(&p.nome).to_owned())
                    .unwrap_or_default();
                if !nome.is_empty() {
                    return (format!("{nome} está {verbo}"), true);
                }
            }
            return (verbo.to_owned(), true);
        }
        if let Some(g) = &a.grupo {
            let mut nomes: Vec<String> = g
                .participantes
                .iter()
                .map(|p| {
                    if p.eu {
                        "Você".to_owned()
                    } else if p.nome.is_empty() {
                        format!("+{}", p.telefone)
                    } else {
                        p.nome.clone()
                    }
                })
                .collect();
            nomes.sort_by_key(|n| n == "Você");
            return (nomes.join(", "), false);
        }
        if let Some(p) = &a.presenca {
            if p.estado == "online" {
                return ("online".into(), false);
            }
            if p.visto > 0 {
                return (
                    datas::visto_por_ultimo(p.visto, Timestamp::now(), &self.fuso),
                    false,
                );
            }
        }
        if a.jid.ends_with("@s.whatsapp.net") {
            return ("clique para mostrar os dados do contato".into(), false);
        }
        (String::new(), false)
    }

    fn render_cabecalho_conversa(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let c = self.conversa_aberta().cloned().unwrap_or_default();
        let jid = self
            .aberta
            .as_ref()
            .map(|a| a.jid.clone())
            .unwrap_or_default();
        let nome = if !c.nome.is_empty() {
            c.nome.clone()
        } else if let Some(g) = self.aberta.as_ref().and_then(|a| a.grupo.as_ref()) {
            g.nome.clone()
        } else {
            format!("+{}", jid.split('@').next().unwrap_or_default())
        };
        let foto = self.foto(&jid, &c.foto_id, cx);
        let (sub, verde) = self.subtitulo();
        let grupo = jid.ends_with("@g.us");
        // Grupo de comunidade: o botão da comunidade vem antes da foto (grupo sem comunidade não
        // mostra).
        let comunidade = (grupo && !c.comunidade.is_empty()).then(|| self.botao_comunidade(&c, cx));
        let ligar = self.botao_ligar(&jid, cx);
        div()
            .h(medida::CABECALHO)
            .flex_none()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(14.))
            .bg(t.fundo_cabecalho)
            .border_b_1()
            .border_color(t.divisoria)
            .when_some(comunidade, |d, b| d.child(b))
            .child(
                div()
                    .id("cabecalho-dados")
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .cursor_pointer()
                    .child(avatar(&nome, foto, medida::AVATAR_CABECALHO, grupo, &t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_size(fonte::TITULO_ITEM)
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(nome),
                            )
                            .when(!sub.is_empty(), |d| {
                                d.child(
                                    div()
                                        .truncate()
                                        .text_size(px(13.))
                                        .text_color(if verde {
                                            t.destaque
                                        } else {
                                            t.texto_secundario
                                        })
                                        .child(sub),
                                )
                            }),
                    )
                    .on_click(cx.listener(|z, _, _, cx| {
                        z.painel = Some(Painel::Dados);
                        cx.notify();
                    })),
            )
            .when_some(ligar, |d, b| d.child(b))
            .child(
                botao_icone("pesquisar-conversa", Icone::Pesquisar, &t).on_click(cx.listener(
                    |z, _, w, cx| {
                        z.painel = Some(Painel::Pesquisa);
                        crate::ui::campo::focar(&z.painel_busca, w, cx);
                        cx.notify();
                    },
                )),
            )
            .child(
                botao_icone("menu-conversa", Icone::MaisOpcoes, &t).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |z, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        z.menu_cabecalho(e.position, cx);
                    }),
                ),
            )
    }

    /// Menu dos três pontos do cabeçalho da conversa (lev. §3.2).
    fn menu_cabecalho(&mut self, posicao: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        use crate::app::{ItemMenu, Menu};
        let Some(c) = self.conversa_aberta().cloned() else {
            return;
        };
        let agora = Timestamp::now().as_second();
        let mut itens = vec![
            ItemMenu::new(
                if c.eh_grupo() {
                    "Dados do grupo"
                } else {
                    "Dados do contato"
                },
                |z, _, cx| {
                    z.painel = Some(Painel::Dados);
                    z.menu = None;
                    cx.notify();
                },
            )
            .icone(Icone::Info),
            ItemMenu::new("Selecionar mensagens", |z, _, cx| {
                z.selecao = Some(Default::default());
                z.encaminhando = false;
                z.menu = None;
                cx.notify();
            })
            .icone(Icone::CaixaMarcada),
        ];
        let cc = c.clone();
        itens.push(
            ItemMenu::new(
                if c.silenciada(agora) {
                    "Reativar notificações"
                } else {
                    "Silenciar notificações"
                },
                move |z, _, cx| z.pedir_silenciar(&cc, cx),
            )
            .icone(Icone::Silenciada),
        );
        let jid = c.jid.clone();
        let opcao = crate::telas::sobreposicao::opcao_temporarias(c.temporarias);
        itens.push(
            ItemMenu::new("Mensagens temporárias", move |z, _, cx| {
                z.menu = None;
                z.dialogo = Some(crate::app::Dialogo::Temporarias {
                    jid: jid.clone(),
                    opcao,
                });
                cx.notify();
            })
            .icone(Icone::Temporarias),
        );
        let cc = c.clone();
        itens.push(
            ItemMenu::new(
                if c.favorita {
                    "Remover dos favoritos"
                } else {
                    "Adicionar aos favoritos"
                },
                move |z, _, cx| {
                    z.favoritar_conversa(&cc, cx);
                    z.menu = None;
                },
            )
            .icone(Icone::EstrelaContorno),
        );
        itens.push(
            ItemMenu::new("Fechar conversa", |z, _, cx| {
                z.menu = None;
                z.fechar_conversa(cx)
            })
            .icone(Icone::Cancelar)
            .separado(),
        );
        let cc = c.clone();
        itens.push(
            ItemMenu::new("Limpar conversa", move |z, _, cx| z.pedir_limpar(&cc, cx))
                .icone(Icone::Cancelar),
        );
        let cc = c.clone();
        itens.push(
            ItemMenu::new("Apagar conversa", move |z, _, cx| {
                z.pedir_apagar_conversa(&cc, cx)
            })
            .icone(Icone::Apagar)
            .perigo(),
        );
        if c.eh_grupo() && !c.saiu {
            let cc = c.clone();
            itens.push(
                ItemMenu::new("Sair do grupo", move |z, _, cx| z.pedir_sair(&cc, cx))
                    .icone(Icone::Sair)
                    .perigo(),
            );
        }
        self.menu = Some(Menu {
            posicao,
            itens,
            reacoes: None,
        });
        cx.notify();
    }

    /// A barra de baixo da seleção. Vinda do "Encaminhar" do menu, só tem cancelar, a contagem e
    /// encaminhar, como no WhatsApp.
    fn render_barra_selecao(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let n = self.selecao.as_ref().map_or(0, |s| s.len());
        let completa = !self.encaminhando;
        div()
            .h(px(62.))
            .flex_none()
            .pl(px(15.))
            .pr(px(16.))
            .flex()
            .items_center()
            .gap(px(8.))
            .bg(t.fundo_compositor)
            .child(
                botao_icone("cancelar-selecao", Icone::Fechar, &t).on_click(cx.listener(
                    |z, _, _, cx| {
                        z.selecao = None;
                        cx.notify();
                    },
                )),
            )
            .child(div().flex_1().ml(px(4.)).text_size(px(14.5)).child(format!(
                "{n} {}",
                if n == 1 {
                    "selecionada"
                } else {
                    "selecionadas"
                }
            )))
            .when(completa, |d| {
                d.child(
                    botao_icone("copiar-selecao", Icone::Copiar, &t).on_click(cx.listener(
                        |z, _, _, cx| {
                            let texto: Vec<String> = z
                                .mensagens_selecionadas()
                                .iter()
                                .filter(|m| !m.texto.is_empty())
                                .map(|m| m.texto.clone())
                                .collect();
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                texto.join("\n"),
                            ));
                            z.selecao = None;
                            z.avisar("Mensagens copiadas", cx);
                        },
                    )),
                )
            })
            .when(completa, |d| {
                d.child(
                    botao_icone("estrelar-selecao", Icone::EstrelaContorno, &t).on_click(
                        cx.listener(|z, _, _, cx| {
                            for m in z.mensagens_selecionadas() {
                                if !m.favorita {
                                    z.estrelar(&m, cx);
                                }
                            }
                            z.selecao = None;
                        }),
                    ),
                )
            })
            .when(completa, |d| {
                d.child(
                    botao_icone("apagar-selecao", Icone::Apagar, &t).on_click(cx.listener(
                        |z, _, _, cx| {
                            let msgs = z.mensagens_selecionadas();
                            if !msgs.is_empty() {
                                z.pedir_apagar(msgs, cx);
                            }
                        },
                    )),
                )
            })
            .child(
                botao_icone("encaminhar-selecao", Icone::EncaminharMenu, &t).on_click(cx.listener(
                    |z, _, w, cx| {
                        let ids: Vec<String> = z
                            .mensagens_selecionadas()
                            .into_iter()
                            .map(|m| m.id)
                            .collect();
                        if let (false, Some(c)) =
                            (ids.is_empty(), z.aberta.as_ref().map(|a| a.jid.clone()))
                        {
                            z.pedir_encaminhar(c, ids, w, cx);
                        }
                    },
                )),
            )
    }
}
