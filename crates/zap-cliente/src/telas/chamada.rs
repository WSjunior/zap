//! Ligações de voz na janela: a tela de chamada no painel da conversa, a faixa da chamada no topo
//! da lista, a linha da ligação na conversa, o botão de ligar e a transcrição por cima da conversa.
//! A conta de agente não tem tela de chamada: mostra só as linhas e a transcrição.

use std::time::Duration;

use gpui::{AnyElement, ClickEvent, Context, FontWeight, Hsla, SharedString, div, prelude::*, px};
use jiff::Timestamp;
use serde_json::json;

use zap_api::{EstadoChamada, StatusConexao};

use crate::api::Mensagem;
use crate::app::Zap;
use crate::assets::FONTE_MONO;
use crate::datas;
use crate::modelo::chamada::{self, ChamadaAtual, CorLigacao, Fala, Fase};
use crate::modelo::numero::{SEM_NOME, numero_exibido};
use crate::tema::fonte;
use crate::ui::comum::{avatar, botao_icone_cor};
use crate::ui::icone::{Icone, icone};

/// A transcrição de uma ligação, aberta por cima da conversa.
pub(crate) struct TelaTranscricao {
    pub id: String,
    /// Com quem foi a ligação.
    pub nome: String,
    /// `None` enquanto carrega.
    pub falas: Option<Vec<Fala>>,
}

impl Zap {
    /// A chamada que a janela mostra: nenhuma na conta de agente, onde a voz do agente atende.
    pub(crate) fn chamada_na_tela(&self) -> Option<&ChamadaAtual> {
        self.chamada.as_ref().filter(|_| !self.conta_de_agente())
    }

    /// O evento `chamada`.
    pub(crate) fn receber_chamada(&mut self, estado: &EstadoChamada, cx: &mut Context<Self>) {
        self.versao_chamada += 1;
        self.chamada = ChamadaAtual::do_estado(estado);
        self.acompanhar_relogio(cx);
    }

    /// A chamada em andamento quando a janela abre ou relê a conta (`GET /status`). Um evento
    /// que chegue antes da resposta vale mais que ela.
    pub(crate) fn carregar_chamada(&self, cx: &mut Context<Self>) {
        let versao = self.versao_chamada;
        self.chamar(
            cx,
            |s| s.obter::<StatusConexao>("/status"),
            move |zap, r, cx| {
                if let Ok(status) = r
                    && zap.versao_chamada == versao
                {
                    zap.chamada = status.chamada.as_ref().and_then(ChamadaAtual::do_estado);
                    zap.acompanhar_relogio(cx);
                }
            },
        );
    }

    /// Redesenha a cada segundo enquanto o relógio da chamada corre.
    fn acompanhar_relogio(&mut self, cx: &mut Context<Self>) {
        let correndo = self.chamada.as_ref().is_some_and(ChamadaAtual::correndo);
        if !correndo {
            self.relogio_chamada = None;
            return;
        }
        if self.relogio_chamada.is_some() {
            return;
        }
        self.relogio_chamada = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        }));
    }

    /// O nome da conversa, ou o telefone dela.
    pub(crate) fn nome_da_conversa(&self, jid: &str) -> String {
        let conversa = self.conversa(jid);
        conversa
            .map(|c| c.nome.clone())
            .filter(|n| !n.is_empty())
            .or_else(|| numero_exibido(jid))
            .or_else(|| conversa.and_then(|c| numero_exibido(&c.numero)))
            .unwrap_or_else(|| SEM_NOME.to_owned())
    }

    /// Liga para a conversa direta `jid`; a tela aparece com o evento `chamada`.
    pub(crate) fn ligar_para(&self, jid: String, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            move |s| crate::rotas::ligar(s, &jid),
            |zap, r, cx| {
                if let Err(e) = r {
                    zap.avisar(format!("Não foi possível ligar: {e}"), cx);
                }
            },
        );
    }

    fn atender_chamada(&self, id: String, cx: &mut Context<Self>) {
        self.acao("/chamadas/atender".into(), json!({ "id": id }), cx);
    }

    fn recusar_chamada(&self, id: String, cx: &mut Context<Self>) {
        self.acao("/chamadas/recusar".into(), json!({ "id": id }), cx);
    }

    fn desligar_chamada(&self, cx: &mut Context<Self>) {
        self.acao("/chamadas/desligar".into(), json!({}), cx);
    }

    fn alternar_mudo_chamada(&self, cx: &mut Context<Self>) {
        let mudo = self.chamada.as_ref().is_some_and(|c| c.mudo);
        self.acao("/chamadas/mudo".into(), json!({ "mudo": !mudo }), cx);
    }

    /// Abre a transcrição da ligação `m` por cima da conversa.
    pub(crate) fn abrir_transcricao(&mut self, m: &Mensagem, cx: &mut Context<Self>) {
        let nome = self.nome_da_conversa(&m.conversa);
        self.transcricao = Some(TelaTranscricao {
            id: m.id.clone(),
            nome: nome.clone(),
            falas: None,
        });
        let (id, inicio) = (m.id.clone(), m.em);
        self.chamar(
            cx,
            {
                let id = id.clone();
                move |s| crate::rotas::transcricao(s, &id)
            },
            move |zap, r, cx| match r {
                Ok(itens) => {
                    let falas = chamada::falas(&itens, inicio, &nome, &zap.fuso);
                    if let Some(tela) = zap.transcricao.as_mut().filter(|t| t.id == id) {
                        tela.falas = Some(falas);
                    }
                }
                Err(e) => {
                    zap.transcricao = None;
                    zap.avisar(format!("Não foi possível abrir a transcrição: {e}"), cx);
                }
            },
        );
    }

    /// O botão de ligar do cabeçalho: conversa direta, conta de pessoa e nenhuma chamada em
    /// andamento.
    pub(crate) fn botao_ligar(&self, jid: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let direta = jid.ends_with("@s.whatsapp.net") || jid.ends_with("@lid");
        if !direta || self.conta_de_agente() || self.chamada.is_some() {
            return None;
        }
        let jid = jid.to_owned();
        Some(
            botao_icone_cor(
                "ligar",
                Icone::Ligacao,
                self.tema.texto_secundario,
                &self.tema,
            )
            .on_click(cx.listener(move |z, _, _, cx| z.ligar_para(jid.clone(), cx)))
            .into_any_element(),
        )
    }

    /// A tela de chamada, no lugar da conversa com quem se fala.
    pub(crate) fn render_tela_chamada(
        &mut self,
        c: &ChamadaAtual,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let nome = self.nome_da_conversa(&c.com);
        let foto_id = self
            .conversa(&c.com)
            .map(|x| x.foto_id.clone())
            .unwrap_or_default();
        let foto = self.foto(&c.com, &foto_id, cx);
        let relogio = c.correndo();
        let situacao = c.situacao(Timestamp::now().as_second());
        let botoes: Vec<AnyElement> = match c.fase {
            Fase::Tocando => {
                let (recusar, atender) = (c.id.clone(), c.id.clone());
                vec![
                    botao_redondo(
                        "recusar-chamada",
                        Icone::Desligar,
                        (t.perigo, t.fundo_lista),
                        "Recusar",
                        &t,
                    )
                    .on_click(
                        cx.listener(move |z, _, _, cx| z.recusar_chamada(recusar.clone(), cx)),
                    )
                    .into_any_element(),
                    botao_redondo(
                        "atender-chamada",
                        Icone::Ligacao,
                        (t.destaque, t.fundo_lista),
                        "Atender",
                        &t,
                    )
                    .on_click(
                        cx.listener(move |z, _, _, cx| z.atender_chamada(atender.clone(), cx)),
                    )
                    .into_any_element(),
                ]
            }
            Fase::Chamando | Fase::EmChamada => {
                let (mudo_icone, mudo_cores, mudo_rotulo) = if c.mudo {
                    (Icone::MicrofoneMudo, (t.texto, t.fundo_lista), "Ativar som")
                } else {
                    (
                        Icone::Microfone,
                        (t.texto.opacity(0.1), t.texto),
                        "Silenciar",
                    )
                };
                vec![
                    botao_redondo("mudo-chamada", mudo_icone, mudo_cores, mudo_rotulo, &t)
                        .on_click(cx.listener(|z, _, _, cx| z.alternar_mudo_chamada(cx)))
                        .into_any_element(),
                    botao_redondo(
                        "desligar-chamada",
                        Icone::Desligar,
                        (t.perigo, t.fundo_lista),
                        "Desligar",
                        &t,
                    )
                    .on_click(cx.listener(|z, _, _, cx| z.desligar_chamada(cx)))
                    .into_any_element(),
                ]
            }
        };
        div()
            .id("tela-chamada")
            .flex_1()
            .min_w(px(360.))
            .h_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .border_l_1()
            .border_color(t.divisoria)
            .bg(t.fundo_cabecalho)
            .child(avatar(&nome, foto, px(88.), false, &t))
            .child(
                div()
                    .mt(px(12.))
                    .text_size(px(17.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(nome),
            )
            .child(
                div()
                    .mt(px(4.))
                    .text_color(t.texto_secundario)
                    .when(relogio, |d| d.font_family(FONTE_MONO))
                    .child(situacao),
            )
            .child(div().mt(px(22.)).flex().gap(px(22.)).children(botoes))
            .into_any_element()
    }

    /// A faixa no topo da lista enquanto a chamada segue e a conversa dela não está aberta; o
    /// clique abre a conversa (e a tela de chamada).
    pub(crate) fn render_faixa_chamada(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let c = self.chamada_na_tela()?.clone();
        if self.aberta.as_ref().is_some_and(|a| a.jid == c.com) {
            return None;
        }
        let t = self.tema.clone();
        let nome = self.nome_da_conversa(&c.com);
        let texto = match c.fase {
            Fase::Tocando => format!("Chamada de voz de {nome}"),
            Fase::Chamando => format!("Chamando {nome}…"),
            Fase::EmChamada => format!("Em chamada com {nome}"),
        };
        let relogio = c
            .correndo()
            .then(|| chamada::relogio(Timestamp::now().as_second() - c.conectada_em));
        let mini = |id: &'static str, i: Icone, fundo: Hsla| {
            div()
                .id(id)
                .size(px(28.))
                .flex_none()
                .rounded_full()
                .bg(fundo)
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(icone(i, px(16.), t.fundo_lista))
        };
        let botoes: Vec<AnyElement> = if c.fase == Fase::Tocando {
            let (recusar, atender) = (c.id.clone(), c.id.clone());
            vec![
                mini("faixa-recusar", Icone::Desligar, t.perigo)
                    .on_click(cx.listener(move |z, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        z.recusar_chamada(recusar.clone(), cx);
                    }))
                    .into_any_element(),
                mini("faixa-atender", Icone::Ligacao, t.destaque)
                    .on_click(cx.listener(move |z, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        z.atender_chamada(atender.clone(), cx);
                    }))
                    .into_any_element(),
            ]
        } else {
            vec![
                mini("faixa-desligar", Icone::Desligar, t.perigo)
                    .on_click(cx.listener(|z, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        z.desligar_chamada(cx);
                    }))
                    .into_any_element(),
            ]
        };
        let com = c.com.clone();
        Some(
            div()
                .id("faixa-chamada")
                .flex_none()
                .px(px(14.))
                .py(px(8.))
                .flex()
                .items_center()
                .gap(px(10.))
                .bg(t.fundo_chip_ativo)
                .text_color(t.texto_chip_ativo)
                .text_size(px(13.))
                .cursor_pointer()
                .child(icone(Icone::Ligacao, px(16.), t.texto_chip_ativo))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .child(div().truncate().child(texto))
                        .when_some(relogio, |d, r| {
                            d.child(div().flex_none().child("\u{a0}·\u{a0}"))
                                .child(div().flex_none().font_family(FONTE_MONO).child(r))
                        }),
                )
                .children(botoes)
                .on_click(cx.listener(move |z, _, _, cx| z.abrir(com.clone(), cx)))
                .into_any_element(),
        )
    }

    /// A linha de uma ligação na conversa: o ícone na cor do desfecho, o título, a duração e a
    /// hora, e "Ver transcrição" quando há.
    pub(crate) fn render_linha_chamada(
        &mut self,
        m: &Mensagem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let Some(c) = m.chamada.as_ref() else {
            return div().child(m.texto.clone()).into_any_element();
        };
        let linha = chamada::linha(c, m.de_mim, self.conta_de_agente());
        let cor = match linha.cor {
            CorLigacao::Verde => t.destaque,
            CorLigacao::Vermelho => t.perigo,
            CorLigacao::Cinza => t.texto_secundario,
        };
        let hora = datas::hora(m.em, &self.fuso);
        let detalhe = if linha.duracao.is_empty() {
            hora
        } else {
            format!("{} · {hora}", linha.duracao)
        };
        let mm = m.clone();
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .pr(px(4.))
            .child(
                div()
                    .size(px(34.))
                    .flex_none()
                    .rounded_full()
                    .bg(gpui::black().opacity(0.18))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icone(Icone::Ligacao, px(16.), cor)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(fonte::BALAO)
                            .when(linha.cor == CorLigacao::Vermelho, |d| {
                                d.text_color(t.perigo)
                            })
                            .child(linha.titulo),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(t.texto_secundario)
                            .font_family(FONTE_MONO)
                            .child(detalhe),
                    )
                    .when(linha.transcricao, |d| {
                        d.child(
                            div()
                                .id(SharedString::from(format!("transcricao-{}", m.id)))
                                .mt(px(2.))
                                .text_size(px(12.))
                                .text_color(t.destaque)
                                .cursor_pointer()
                                .child("Ver transcrição")
                                .on_click(
                                    cx.listener(move |z, _, _, cx| z.abrir_transcricao(&mm, cx)),
                                ),
                        )
                    }),
            )
            .into_any_element()
    }

    /// A transcrição por cima da conversa, como o visualizador.
    pub(crate) fn render_transcricao(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.tema.clone();
        let Some(tela) = self.transcricao.as_ref() else {
            return div().into_any_element();
        };
        let corpo: AnyElement = match &tela.falas {
            None => aviso("Carregando a transcrição…", &t),
            Some(falas) if falas.is_empty() => aviso("Esta ligação não tem transcrição.", &t),
            Some(falas) => div()
                .flex()
                .flex_col()
                .gap(px(10.))
                .children(falas.iter().map(|f| {
                    div()
                        .px(px(14.))
                        .py(px(10.))
                        .rounded(px(8.))
                        .bg(t.fundo_dialogo)
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(
                            div()
                                .flex()
                                .text_size(px(13.))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if f.agente {
                                            t.destaque
                                        } else {
                                            t.tique_lido
                                        })
                                        .child(f.quem.clone()),
                                )
                                .child(div().text_color(t.texto_secundario).child("\u{a0}·\u{a0}"))
                                .child(
                                    div()
                                        .text_color(t.texto_secundario)
                                        .font_family(FONTE_MONO)
                                        .child(f.hora.clone()),
                                ),
                        )
                        .child(div().text_size(fonte::BALAO).child(f.texto.clone()))
                }))
                .into_any_element(),
        };
        div()
            .id("transcricao")
            .absolute()
            .inset_0()
            .bg(t.fundo_visualizador)
            .flex()
            .flex_col()
            .occlude()
            .child(
                div()
                    .h(px(60.))
                    .flex_none()
                    .px(px(20.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .child(icone(Icone::Ligacao, px(20.), t.texto_secundario))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child("Transcrição da ligação"),
                            )
                            .child(
                                div()
                                    .truncate()
                                    .text_size(px(13.))
                                    .text_color(t.texto_secundario)
                                    .child(tela.nome.clone()),
                            ),
                    )
                    .child(
                        botao_icone_cor("fechar-transcricao", Icone::Fechar, t.texto, &t).on_click(
                            cx.listener(|z, _, _, cx| {
                                z.transcricao = None;
                                cx.notify();
                            }),
                        ),
                    ),
            )
            .child(
                div()
                    .id("falas")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .justify_center()
                    .child(
                        div()
                            .w_full()
                            .max_w(px(640.))
                            .px(px(20.))
                            .pb(px(24.))
                            .child(corpo),
                    ),
            )
            .into_any_element()
    }
}

/// Botão redondo da tela de chamada, com o rótulo embaixo.
fn botao_redondo(
    id: &'static str,
    i: Icone,
    (fundo, cor_icone): (Hsla, Hsla),
    rotulo: &'static str,
    t: &crate::tema::Tema,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .flex_col()
        .items_center()
        .gap(px(6.))
        .cursor_pointer()
        .child(
            div()
                .size(px(52.))
                .rounded_full()
                .bg(fundo)
                .flex()
                .items_center()
                .justify_center()
                .child(icone(i, px(24.), cor_icone)),
        )
        .child(
            div()
                .text_size(px(12.))
                .text_color(t.texto_secundario)
                .child(rotulo),
        )
}

fn aviso(texto: &'static str, t: &crate::tema::Tema) -> AnyElement {
    div()
        .pt(px(40.))
        .flex()
        .justify_center()
        .text_color(t.texto_secundario)
        .child(texto)
        .into_any_element()
}
