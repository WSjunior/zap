//! Configurações no painel lateral (lev. §2.6): tema, conversas, armazenamento, agendadas, atalhos.

use gpui::{Context, FontWeight, SharedString, Window, div, prelude::*, px};
use jiff::Timestamp;
use serde_json::json;

use crate::app::{Dialogo, Lateral, SubConfig, Zap};
use crate::config::EscolhaTema;
use crate::telas::balao::tamanho;
use crate::telas::lateral::cabecalho_voltar;
use crate::tema::fonte;
use crate::ui::comum::{avatar, botao_texto, interruptor, item_painel, secao};
use crate::ui::icone::{Icone, icone};

impl Zap {
    pub(crate) fn render_configuracoes(
        &mut self,
        sub: SubConfig,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let mae = Lateral::Configuracoes(sub).mae();
        let raiz =
            move |z: &mut Zap, w: &mut Window, cx: &mut Context<Zap>| z.ir_lateral(mae, w, cx);
        let mut rodape = None;
        let (titulo, corpo) = match sub {
            SubConfig::Raiz => ("Configurações", self.config_raiz(cx).into_any_element()),
            SubConfig::Perfil => ("Perfil", self.config_perfil(_window, cx).into_any_element()),
            SubConfig::Privacidade => (
                "Privacidade",
                self.config_privacidade(cx).into_any_element(),
            ),
            SubConfig::Conversas => ("Conversas", self.config_conversas(cx).into_any_element()),
            SubConfig::Notificacoes => (
                "Notificações",
                self.config_notificacoes(cx).into_any_element(),
            ),
            SubConfig::Armazenamento => (
                "Armazenamento",
                self.config_armazenamento(cx).into_any_element(),
            ),
            SubConfig::Agendadas => (
                "Mensagens agendadas",
                self.config_agendadas(cx).into_any_element(),
            ),
            SubConfig::Agendamento => {
                let (titulo, corpo, r) = self.config_agendamento(_window, cx);
                rodape = r;
                (titulo, corpo)
            }
            SubConfig::Agente => {
                let (corpo, r) = self.config_agente(_window, cx);
                rodape = r;
                ("Agente", corpo)
            }
            SubConfig::Automacao => {
                let (corpo, r) = self.config_automacao(cx);
                rodape = r;
                ("Conversas permitidas", corpo)
            }
            SubConfig::Ajuda => ("Ajuda", self.config_ajuda().into_any_element()),
        };
        let cabecalho = if sub == SubConfig::Raiz {
            div()
                .h(crate::tema::medida::CABECALHO)
                .flex_none()
                .px(px(20.))
                .flex()
                .items_center()
                .text_size(fonte::TITULO_APP)
                .font_weight(FontWeight::BOLD)
                .child(titulo)
                .into_any_element()
        } else {
            cabecalho_voltar(titulo, &t, raiz, cx).into_any_element()
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(cabecalho)
            .child(div().id("config").flex_1().overflow_y_scroll().child(corpo))
            .when_some(rodape, |d, r| d.child(r))
    }

    fn config_raiz(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let eu = self.estado.eu.clone();
        // Os agendamentos de uma conta de agente ficam na principal.
        let agente = self.conta_de_agente();
        let foto = self.foto(&eu, "eu", cx);
        let numero = eu.split(['@', ':']).next().unwrap_or_default().to_owned();
        let ir = |s: SubConfig| {
            move |z: &mut Zap, _: &gpui::ClickEvent, w: &mut Window, cx: &mut Context<Zap>| {
                z.ir_lateral(Lateral::Configuracoes(s), w, cx)
            }
        };
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .id("cfg-perfil")
                    .px(px(20.))
                    .py(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .cursor_pointer()
                    .hover(|d| d.bg(t.fundo_item_hover))
                    .on_click(cx.listener(ir(SubConfig::Perfil)))
                    .child(avatar("Você", foto, px(64.), false, &t))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_size(px(17.)).child(if numero.is_empty() {
                                "Você".to_owned()
                            } else {
                                format!("+{numero}")
                            }))
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(if self.estado.conectado {
                                        t.destaque
                                    } else {
                                        t.perigo
                                    })
                                    .child(if self.estado.conectado {
                                        "Conectado"
                                    } else {
                                        "Desconectado"
                                    }),
                            ),
                    ),
            )
            .child(div().h(px(1.)).bg(t.divisoria))
            .child(
                item_painel(
                    "cfg-privacidade",
                    Some(Icone::Cadeado),
                    "Privacidade",
                    Some("Visto por último, foto, recado e confirmações".into()),
                    &t,
                )
                .on_click(cx.listener(ir(SubConfig::Privacidade))),
            )
            .child(
                item_painel(
                    "cfg-notificacoes",
                    Some(Icone::Notificacoes),
                    "Notificações",
                    Some(if self.estado.anonimo {
                        "Modo anônimo ligado".into()
                    } else {
                        "Modo anônimo desligado".into()
                    }),
                    &t,
                )
                .on_click(cx.listener(ir(SubConfig::Notificacoes))),
            )
            .child(
                item_painel(
                    "cfg-conversas",
                    Some(Icone::Conversas),
                    "Conversas",
                    Some("Tema e envio".into()),
                    &t,
                )
                .on_click(cx.listener(ir(SubConfig::Conversas))),
            )
            .child(
                item_painel(
                    "cfg-armazenamento",
                    Some(Icone::Pasta),
                    "Armazenamento",
                    Some("Uso de disco e mídia".into()),
                    &t,
                )
                .on_click(cx.listener(ir(SubConfig::Armazenamento))),
            )
            .when(!agente, |d| {
                d.child(
                    item_painel(
                        "cfg-agendadas",
                        Some(Icone::Agenda),
                        "Mensagens agendadas",
                        None,
                        &t,
                    )
                    .on_click(cx.listener(ir(SubConfig::Agendadas))),
                )
            })
            .when(agente, |d| {
                d.child(
                    item_painel(
                        "cfg-agente",
                        Some(Icone::Trocar),
                        "Agente",
                        Some("Dono, quem pode pedir, grupos e envios".into()),
                        &t,
                    )
                    .on_click(cx.listener(ir(SubConfig::Agente))),
                )
            })
            .child(
                item_painel(
                    "cfg-automacao",
                    Some(Icone::Filtro),
                    "Conversas permitidas",
                    Some("Silenciamento e arquivamento".into()),
                    &t,
                )
                .on_click(cx.listener(ir(SubConfig::Automacao))),
            )
            .child(
                item_painel(
                    "cfg-atalhos",
                    Some(Icone::Teclado),
                    "Atalhos do teclado",
                    None,
                    &t,
                )
                .on_click(cx.listener(|z, _, _, cx| {
                    z.dialogo = Some(Dialogo::Atalhos);
                    cx.notify();
                })),
            )
            .child(
                item_painel(
                    "cfg-ajuda",
                    Some(Icone::Ajuda),
                    "Ajuda",
                    Some("Sobre o zapPessoal".into()),
                    &t,
                )
                .on_click(cx.listener(ir(SubConfig::Ajuda))),
            )
    }

    fn config_conversas(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let atual = self.config.tema;
        let enter = self.config.enter_envia;
        div()
            .flex()
            .flex_col()
            .child(secao("Tema", &t))
            .children(
                [
                    (EscolhaTema::Sistema, "Padrão do sistema"),
                    (EscolhaTema::Claro, "Claro"),
                    (EscolhaTema::Escuro, "Escuro"),
                ]
                .into_iter()
                .map(|(escolha, rotulo)| {
                    let marcado = atual == escolha;
                    div()
                        .id(SharedString::from(format!("tema-{rotulo}")))
                        .h(px(48.))
                        .px(px(24.))
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .cursor_pointer()
                        .hover(|d| d.bg(t.fundo_item_hover))
                        .child(
                            div()
                                .size(px(20.))
                                .rounded_full()
                                .border_2()
                                .border_color(if marcado {
                                    t.destaque
                                } else {
                                    t.texto_secundario
                                })
                                .flex()
                                .items_center()
                                .justify_center()
                                .when(marcado, |d| {
                                    d.child(div().size(px(10.)).rounded_full().bg(t.destaque))
                                }),
                        )
                        .child(rotulo)
                        .on_click(cx.listener(move |z, _, _, cx| {
                            z.config.tema = escolha;
                            z.config.salvar();
                            z.aplicar_tema(cx);
                        }))
                }),
            )
            .child(secao("Configurações de conversa", &t))
            .child(
                div()
                    .px(px(24.))
                    .py(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child("Tecla Enter para enviar")
                            .child(
                                div()
                                    .text_size(px(13.))
                                    .text_color(t.texto_secundario)
                                    .child("A tecla Enter enviará suas mensagens"),
                            ),
                    )
                    .child(interruptor("enter-envia", enter, &t).on_click(cx.listener(
                        |z, _, _, cx| {
                            z.config.enter_envia = !z.config.enter_envia;
                            z.config.salvar();
                            let v = z.config.enter_envia;
                            z.compositor.update(cx, |c, _| c.enter_confirma = v);
                            cx.notify();
                        },
                    ))),
            )
    }

    fn config_notificacoes(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let anonimo = self.estado.anonimo;
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(24.))
                    .py(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child("Modo anônimo")
                            .child(div().text_size(px(13.)).text_color(t.texto_secundario).child(
                                "Não envia confirmação de leitura, não mostra \"digitando\" e não aparece online.",
                            )),
                    )
                    .child(interruptor("anonimo", anonimo, &t).on_click(cx.listener(|z, _, _, cx| {
                        let ligar = !z.estado.anonimo;
                        z.estado.anonimo = ligar;
                        z.acao("/api/anonimo".into(), json!({ "ligado": ligar }), cx);
                        cx.notify();
                    }))),
            )
            .child(div().px(px(24.)).py(px(12.)).text_size(px(13.)).text_color(t.texto_secundario).child(
                "As notificações de mensagens novas são mostradas pelo ícone do zapPessoal na bandeja do sistema.",
            ))
    }

    fn config_armazenamento(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let v = self.armazenamento.clone().unwrap_or_default();
        let bytes = |n: i64| u64::try_from(n).unwrap_or(0);
        let linhas = [
            ("Mídia baixada", bytes(v.midia)),
            ("Fotos de perfil", bytes(v.fotos)),
            ("Histórico de mensagens", bytes(v.banco)),
            ("Sessão do WhatsApp", bytes(v.sessao)),
        ];
        let total: u64 = linhas.iter().map(|(_, n)| n).sum();
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(24.))
                    .py(px(20.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .child(div().text_size(px(28.)).child(tamanho(total)))
                    .child(div().text_color(t.texto_secundario).child("usados pelo zapPessoal neste computador")),
            )
            .children(linhas.into_iter().map(|(rotulo, usado)| {
                div()
                    .px(px(24.))
                    .py(px(12.))
                    .flex()
                    .justify_between()
                    .border_b_1()
                    .border_color(t.divisoria)
                    .child(rotulo)
                    .child(div().text_color(t.texto_secundario).child(tamanho(usado)))
            }))
            .child(
                div().p(px(24.)).child(botao_texto("limpar-midia", "Limpar mídia baixada", false, true, &t).on_click(cx.listener(|z, _, _, cx| {
                    z.confirmar(
                        "Limpar mídia baixada?",
                        "Fotos, vídeos e documentos serão baixados de novo quando você abrir cada um.",
                        "Limpar",
                        true,
                        |z, _, cx| {
                            z.chamar(
                                cx,
                                |s| s.enviar::<serde_json::Value>("/api/armazenamento/limpar-midia", &json!({})),
                                |z, r, cx| {
                                    if let Err(e) = r {
                                        z.avisar(e.to_string(), cx);
                                    }
                                    z.carregar_armazenamento(cx);
                                },
                            );
                        },
                        cx,
                    );
                }))),
            )
    }

    fn config_agendadas(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let agendamentos = self.agendamentos.clone();
        let fuso = self.fuso.clone();
        let agora = Timestamp::now();
        let mut col = div()
            .flex()
            .flex_col()
            .child(self.linha_novo_agendamento(cx));
        if agendamentos.is_empty() {
            col = col.child(
                div()
                    .p(px(40.))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(12.))
                    .text_color(t.texto_secundario)
                    .child(icone(Icone::Agenda, px(56.), t.texto_secundario))
                    .child("Nenhuma mensagem agendada")
                    .child(
                        div()
                            .text_center()
                            .text_size(px(13.))
                            .child("Use “Nova mensagem agendada” ou o comando `zap agendar`."),
                    ),
            );
        }
        for (i, a) in agendamentos.into_iter().enumerate() {
            let id = a.id;
            let jid = a.conversa.as_str();
            // Sem nome no banco, o backend repete o JID: a lista de conversas costuma saber o nome.
            let nome = if !a.conversa_nome.is_empty() && a.conversa_nome != jid {
                a.conversa_nome.clone()
            } else {
                self.conversa(jid)
                    .map(|c| c.nome.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| jid.to_owned())
            };
            let texto = a.texto.clone();
            let quando = crate::modelo::agendamento::quando(&a, agora, &fuso);
            let semanal = a.repeticao == "semanal";
            let ativo = a.ativo;
            let (editar, alternar) = (a.clone(), a.clone());
            col = col.child(
                div()
                    .id(("agendamento", i))
                    .cursor_pointer()
                    .hover(|d| d.bg(t.fundo_item_hover))
                    .on_click(
                        cx.listener(move |z, _, w, cx| z.abrir_agendamento(Some(&editar), w, cx)),
                    )
                    .px(px(20.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(4.))
                    .border_b_1()
                    .border_color(t.divisoria)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(nome),
                            )
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(if ativo {
                                        t.destaque
                                    } else {
                                        t.texto_secundario
                                    })
                                    .child(quando),
                            )
                            .child(interruptor(("ativo-agendamento", i), ativo, &t).on_click(
                                cx.listener(move |z, _, _, cx| {
                                    cx.stop_propagation();
                                    z.alternar_agendamento(alternar.clone(), cx);
                                }),
                            )),
                    )
                    .child(
                        div()
                            .line_clamp(2)
                            .text_color(t.texto_secundario)
                            .child(texto),
                    )
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(t.texto_secundario)
                                    .flex_1()
                                    .child(if semanal { "Toda semana" } else { "Uma vez" }),
                            )
                            .child(
                                div()
                                    .id(("enviar-agora", i))
                                    .text_size(px(13.))
                                    .text_color(t.destaque)
                                    .cursor_pointer()
                                    .child("Enviar agora")
                                    .on_click(cx.listener(move |z, _, _, cx| {
                                        cx.stop_propagation();
                                        z.acao(
                                            format!("/api/agendamentos/{id}/enviar"),
                                            json!({}),
                                            cx,
                                        );
                                        z.carregar_agendamentos(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id(("apagar-agendamento", i))
                                    .text_size(px(13.))
                                    .text_color(t.perigo)
                                    .cursor_pointer()
                                    .child("Apagar")
                                    .on_click(cx.listener(move |z, _, _, cx| {
                                        cx.stop_propagation();
                                        z.chamar(
                                            cx,
                                            move |s| {
                                                s.enviar::<serde_json::Value>(
                                                    &format!("/api/agendamentos/{id}/apagar"),
                                                    &json!({}),
                                                )
                                            },
                                            |z, r, cx| {
                                                if let Err(e) = r {
                                                    z.avisar(e.to_string(), cx);
                                                }
                                                z.carregar_agendamentos(cx);
                                            },
                                        );
                                    })),
                            ),
                    ),
            );
        }
        col
    }

    fn config_ajuda(&self) -> impl IntoElement {
        let t = &self.tema;
        div()
            .p(px(24.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(div().text_size(px(18.)).child("zapPessoal"))
            .child(
                div()
                    .text_color(t.texto_secundario)
                    .child(format!("Cliente nativo {}", env!("CARGO_PKG_VERSION"))),
            )
            .child(div().text_color(t.texto_secundario).child(
                "Interface própria sobre a whatsapp-rust. Não é afiliada ao WhatsApp nem à Meta.",
            ))
    }
}
