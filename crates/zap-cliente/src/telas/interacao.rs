//! Mensagem interativa no balão: a nota do estado, os botões abaixo do balão e a lista pelo
//! "Ver opções". A escolha sai sem confirmação, um pedido só.

use gpui::{AnyElement, Context, Div, FontWeight, SharedString, div, prelude::*, px};

use crate::api::Mensagem;
use crate::app::{Dialogo, Zap, chave_midia};
use crate::modelo::interacao::{Botao, EstadoInteracao, IconeNota};
use crate::ui::comum::{cor_do_tom, girador};
use crate::ui::icone::{Icone, icone};

/// Largura do balão interativo e dos botões abaixo dele.
pub(crate) const LARGURA_INTERATIVO: f32 = 360.;

impl Zap {
    /// Estado do menu da mensagem; a primeira vez dispara a consulta.
    fn estado_interacao(&mut self, m: &Mensagem, cx: &mut Context<Self>) -> EstadoInteracao {
        let chave = chave_midia(m);
        if let Some(e) = self.interacoes.get(&chave) {
            return e.clone();
        }
        self.interacoes
            .insert(chave.clone(), EstadoInteracao::Consultando);
        let (conversa, id) = (m.conversa.clone(), m.id.clone());
        self.chamar(
            cx,
            move |s| crate::rotas::interacao(s, &conversa, &id),
            move |z, r, _| {
                let estado = match r {
                    Ok(i) => EstadoInteracao::de_resposta(i),
                    Err(_) => EstadoInteracao::Indisponivel,
                };
                z.interacoes.insert(chave, estado);
            },
        );
        EstadoInteracao::Consultando
    }

    /// Envia a opção escolhida (botão ou lista), sem confirmação e uma vez só.
    pub(crate) fn escolher_opcao(
        &mut self,
        conversa: String,
        id: String,
        opcao: String,
        cx: &mut Context<Self>,
    ) {
        let chave = crate::app::chave_mensagem(&conversa, &id);
        let Some(enviando) = self.interacoes.get(&chave).and_then(|e| e.escolher(&opcao)) else {
            return;
        };
        self.interacoes.insert(chave.clone(), enviando.clone());
        cx.notify();
        self.chamar(
            cx,
            move |s| crate::rotas::responder_interacao(s, &conversa, &id, &opcao),
            move |z, r, cx| {
                let EstadoInteracao::Enviando { interacao, opcao } = enviando else {
                    return;
                };
                let estado = match r {
                    Ok(_) => EstadoInteracao::Enviada { interacao, opcao },
                    Err(e) => {
                        if e.codigo() != Some(409) {
                            z.avisar(e.to_string(), cx);
                        }
                        EstadoInteracao::Recusada(interacao)
                    }
                };
                z.interacoes.insert(chave, estado);
            },
        );
    }

    /// Nota e "Ver opções" dentro do balão.
    pub(crate) fn interacao_no_balao(
        &mut self,
        m: &Mensagem,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let estado = self.estado_interacao(m, cx);
        let (ic, texto, tom) = estado.nota();
        let cor = cor_do_tom(tom, &t);
        let lider: AnyElement = match ic {
            IconeNota::Girando => girador(
                SharedString::from(format!("nota-{}", m.id)),
                px(14.),
                t.destaque,
                &t,
            ),
            IconeNota::Info => icone(Icone::Info, px(14.), cor).into_any_element(),
            IconeNota::Relogio => icone(Icone::Relogio, px(14.), cor).into_any_element(),
            IconeNota::Erro => icone(Icone::Erro, px(14.), cor).into_any_element(),
            IconeNota::Bloqueio => icone(Icone::Bloquear, px(14.), cor).into_any_element(),
            IconeNota::Escolhida => icone(Icone::Confirmar, px(14.), cor).into_any_element(),
        };
        let nota = div()
            .mt(px(2.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.5))
            .text_color(cor)
            .child(lider)
            .child(texto);
        let mut col = div().flex().flex_col().child(nota);
        if estado.lista() {
            let ativo = matches!(estado, EstadoInteracao::Aberta(_));
            let mut ver = div()
                .id(SharedString::from(format!("ver-opcoes-{}", m.id)))
                .mt(px(8.))
                .mx(px(-7.))
                .mb(px(-2.))
                .h(px(40.))
                .border_t_1()
                .border_color(t.divisoria)
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(if ativo { t.link } else { t.texto_secundario })
                .when(!ativo, |d| d.opacity(0.55))
                .child(icone(
                    Icone::Lista,
                    px(20.),
                    if ativo { t.link } else { t.texto_secundario },
                ))
                .child("Ver opções");
            if ativo {
                let (conversa, id) = (m.conversa.clone(), m.id.clone());
                let subtitulo = format!(
                    "{} · uma única escolha, sem desfazer",
                    m.texto.lines().next().unwrap_or_default()
                );
                let opcoes = estado.opcoes().to_vec();
                ver = ver
                    .cursor_pointer()
                    .on_click(cx.listener(move |z, _, _, cx| {
                        z.dialogo = Some(Dialogo::Opcoes {
                            conversa: conversa.clone(),
                            id: id.clone(),
                            subtitulo: subtitulo.clone(),
                            opcoes: opcoes.clone(),
                            marcada: None,
                        });
                        cx.notify();
                    }));
            }
            col = col.child(ver);
        }
        col.into_any_element()
    }

    /// Botões abaixo do balão (menu de botões); `None` na lista ou sem menu.
    pub(crate) fn botoes_interacao(&mut self, m: &Mensagem, cx: &mut Context<Self>) -> Option<Div> {
        let estado = self.interacoes.get(&chave_midia(m))?.clone();
        if estado.lista() || estado.opcoes().is_empty() {
            return None;
        }
        let t = self.tema.clone();
        let mut col = div().w(px(LARGURA_INTERATIVO)).flex().flex_col();
        for (i, o) in estado.opcoes().iter().enumerate() {
            let jeito = estado.botao(&o.id);
            let (cor, ic) = match jeito {
                Botao::Ativo => (t.link, Icone::Responder),
                Botao::Travado => (t.texto_secundario, Icone::Responder),
                Botao::Escolhido => (t.destaque, Icone::Confirmar),
            };
            let mut b = div()
                .id(SharedString::from(format!("opcao-{}-{i}", m.id)))
                .mt(px(2.))
                .h(px(42.))
                .rounded(px(7.5))
                .bg(t.balao_entrada)
                .shadow_sm()
                .flex()
                .items_center()
                .justify_center()
                .gap(px(8.))
                .text_size(px(14.2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(cor)
                .when(jeito == Botao::Travado, |d| d.opacity(0.55))
                .child(icone(ic, px(18.), cor))
                .child(o.titulo.clone());
            if jeito == Botao::Ativo {
                let (conversa, id, opcao) = (m.conversa.clone(), m.id.clone(), o.id.clone());
                b = b
                    .cursor_pointer()
                    .hover(|d| d.bg(t.fundo_item_hover))
                    .on_click(cx.listener(move |z, _, _, cx| {
                        z.escolher_opcao(conversa.clone(), id.clone(), opcao.clone(), cx)
                    }));
            }
            col = col.child(b);
        }
        Some(col)
    }
}
