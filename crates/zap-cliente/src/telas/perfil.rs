//! Perfil (nome, recado e foto) e Privacidade nas configurações (lev. §4, rotas `/api/perfil` e
//! `/api/privacidade`).

use gpui::{Context, SharedString, Window, div, prelude::*, px};
use serde_json::json;

use crate::app::{Dialogo, Zap};
use crate::ui::comum::{avatar, interruptor, item_painel, secao};
use crate::ui::icone::{Icone, icone};
use zap_api::{Perfil, Privacidade};

/// Uma configuração de privacidade: nome na API, título e os valores que a tela oferece.
pub(crate) struct ItemPrivacidade {
    pub nome: &'static str,
    pub titulo: &'static str,
    pub opcoes: &'static [&'static str],
}

/// As configurações com escolha (a confirmação de leitura é um interruptor à parte).
pub(crate) const PRIVACIDADE: [ItemPrivacidade; 5] = [
    ItemPrivacidade {
        nome: "vistoPorUltimo",
        titulo: "Visto por último",
        opcoes: &["all", "contacts", "contact_blacklist", "none"],
    },
    ItemPrivacidade {
        nome: "online",
        titulo: "Online",
        opcoes: &["all", "match_last_seen"],
    },
    ItemPrivacidade {
        nome: "foto",
        titulo: "Foto do perfil",
        opcoes: &["all", "contacts", "contact_blacklist", "none"],
    },
    ItemPrivacidade {
        nome: "recado",
        titulo: "Recado",
        opcoes: &["all", "contacts", "contact_blacklist", "none"],
    },
    ItemPrivacidade {
        nome: "grupos",
        titulo: "Grupos",
        opcoes: &["all", "contacts", "contact_blacklist"],
    },
];

/// Texto de um valor de privacidade do WhatsApp, como o celular mostra.
pub(crate) fn rotulo_privacidade(valor: &str) -> &'static str {
    match valor {
        "all" => "Todos",
        "contacts" => "Meus contatos",
        "contact_blacklist" => "Meus contatos, exceto...",
        "contact_allowlist" => "Contatos selecionados",
        "match_last_seen" => "Igual ao visto por último",
        "known" => "Conhecidos",
        "none" => "Ninguém",
        _ => "",
    }
}

/// Valor atual de uma configuração pelo nome usado na API.
pub(crate) fn valor_privacidade<'a>(p: &'a Privacidade, nome: &str) -> &'a str {
    match nome {
        "vistoPorUltimo" => &p.visto_por_ultimo,
        "online" => &p.online,
        "foto" => &p.foto,
        "recado" => &p.recado,
        "confirmacaoLeitura" => &p.confirmacao_leitura,
        "grupos" => &p.grupos,
        _ => "",
    }
}

/// Muda o valor local, para a tela refletir a escolha antes da resposta.
pub(crate) fn definir_privacidade(p: &mut Privacidade, nome: &str, valor: &str) {
    let campo = match nome {
        "vistoPorUltimo" => &mut p.visto_por_ultimo,
        "online" => &mut p.online,
        "foto" => &mut p.foto,
        "recado" => &mut p.recado,
        "confirmacaoLeitura" => &mut p.confirmacao_leitura,
        "grupos" => &mut p.grupos,
        _ => return,
    };
    *campo = valor.to_owned();
}

impl Zap {
    pub(crate) fn carregar_perfil(&self, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            |s| s.obter::<Perfil>("/api/perfil"),
            |z, r, cx| match r {
                Ok(p) => z.perfil = Some(p),
                Err(e) => z.avisar(format!("Não foi possível ler o perfil: {e}"), cx),
            },
        );
    }

    pub(crate) fn carregar_privacidade(&self, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            |s| s.obter::<Privacidade>("/api/privacidade"),
            |z, r, cx| match r {
                Ok(p) => z.privacidade = Some(p),
                Err(e) => z.avisar(format!("Não foi possível ler a privacidade: {e}"), cx),
            },
        );
    }

    /// Grava nome ou recado e relê o perfil.
    fn salvar_perfil(&self, corpo: serde_json::Value, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            move |s| s.enviar::<serde_json::Value>("/api/perfil", &corpo),
            |z, r, cx| match r {
                Ok(_) => z.carregar_perfil(cx),
                Err(e) => z.avisar(e.to_string(), cx),
            },
        );
    }

    pub(crate) fn salvar_privacidade(&mut self, nome: &str, valor: &str, cx: &mut Context<Self>) {
        if let Some(p) = self.privacidade.as_mut() {
            definir_privacidade(p, nome, valor);
        }
        let corpo = json!({ "nome": nome, "valor": valor });
        self.chamar(
            cx,
            move |s| s.enviar::<serde_json::Value>("/api/privacidade", &corpo),
            |z, r, cx| {
                if let Err(e) = r {
                    z.avisar(e.to_string(), cx);
                    z.carregar_privacidade(cx);
                }
            },
        );
        cx.notify();
    }

    pub(crate) fn config_perfil(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let _ = window;
        let Some(p) = self.perfil.clone() else {
            return div()
                .p(px(40.))
                .text_center()
                .text_color(t.texto_secundario)
                .child("Carregando…")
                .into_any_element();
        };
        // Sem fotoId, a mesma chave da tela de Configurações ("eu") reaproveita a foto já baixada.
        let foto_id = if p.foto_id.is_empty() {
            "eu"
        } else {
            p.foto_id.as_str()
        };
        let foto = self.foto(&p.jid, foto_id, cx);
        let numero = p
            .jid
            .split(['@', ':'])
            .next()
            .unwrap_or_default()
            .to_owned();
        let nome = p.nome.clone();
        let recado = p.recado.clone();
        div()
            .flex()
            .flex_col()
            .child(
                div().py(px(28.)).flex().justify_center().child(
                    div()
                        .id("perfil-foto")
                        .relative()
                        .group("foto")
                        .cursor_pointer()
                        .child(avatar(&p.nome, foto, px(200.), false, &t))
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded_full()
                                .bg(gpui::black().opacity(0.45))
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_center()
                                .gap(px(6.))
                                .text_color(gpui::white())
                                .text_size(px(13.))
                                .invisible()
                                .group_hover("foto", |d| d.visible())
                                .child(icone(Icone::Camera, px(24.), gpui::white()))
                                .child("Mudar foto do perfil"),
                        )
                        .on_click(cx.listener(|z, _, w, cx| {
                            z.enviar_foto("/api/perfil/foto".into(), "Foto do perfil", w, cx)
                        })),
                ),
            )
            .child(secao("Seu nome", &t))
            .child(
                linha_editavel("perfil-nome", &nome, &t).on_click(cx.listener(move |z, _, w, cx| {
                    z.pedir_texto("Seu nome", &nome, w, cx, |z, texto, _, cx| {
                        if !texto.is_empty() {
                            z.salvar_perfil(json!({ "nome": texto }), cx);
                        }
                    });
                })),
            )
            .child(
                div()
                    .px(px(20.))
                    .pb(px(12.))
                    .text_size(px(13.))
                    .text_color(t.texto_secundario)
                    .child("Esse não é seu nome de usuário ou PIN. Esse nome será visível para seus contatos do WhatsApp."),
            )
            .child(secao("Recado", &t))
            .child(
                linha_editavel("perfil-recado", &recado, &t).on_click(cx.listener(
                    move |z, _, w, cx| {
                        z.pedir_texto("Recado", &recado, w, cx, |z, texto, _, cx| {
                            z.salvar_perfil(json!({ "recado": texto }), cx);
                        });
                    },
                )),
            )
            .child(secao("Telefone", &t))
            .child(div().px(px(20.)).py(px(10.)).child(if numero.is_empty() {
                String::new()
            } else {
                format!("+{numero}")
            }))
            .into_any_element()
    }

    pub(crate) fn config_privacidade(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.tema.clone();
        let Some(p) = self.privacidade.clone() else {
            return div()
                .p(px(40.))
                .text_center()
                .text_color(t.texto_secundario)
                .child("Carregando…")
                .into_any_element();
        };
        let leitura = p.confirmacao_leitura != "none";
        let mut col = div()
            .flex()
            .flex_col()
            .child(secao("Quem pode ver minhas informações pessoais", &t));
        for (i, item) in PRIVACIDADE.iter().enumerate() {
            let valor = valor_privacidade(&p, item.nome).to_owned();
            col = col.child(
                item_painel(
                    ("privacidade", i),
                    None,
                    item.titulo,
                    Some(SharedString::from(rotulo_privacidade(&valor))),
                    &t,
                )
                .on_click(cx.listener(move |z, _, _, cx| {
                    let item = &PRIVACIDADE[i];
                    let opcao = item.opcoes.iter().position(|o| *o == valor);
                    z.dialogo = Some(Dialogo::Privacidade { item: i, opcao });
                    cx.notify();
                })),
            );
        }
        col.child(div().h(px(1.)).mx(px(20.)).my(px(8.)).bg(t.divisoria))
            .child(
                div()
                    .px(px(20.))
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
                            .child("Confirmações de leitura")
                            .child(div().text_size(px(13.)).text_color(t.texto_secundario).child(
                                "Se você desativar as confirmações de leitura, não poderá ver as confirmações de leitura de outras pessoas. As confirmações de leitura são sempre enviadas em conversas em grupo.",
                            )),
                    )
                    .child(interruptor("confirmacao-leitura", leitura, &t).on_click(cx.listener(
                        move |z, _, _, cx| {
                            z.salvar_privacidade(
                                "confirmacaoLeitura",
                                if leitura { "none" } else { "all" },
                                cx,
                            );
                        },
                    ))),
            )
            .into_any_element()
    }
}

/// Linha com o texto atual e o lápis de editar (Seu nome, Recado).
fn linha_editavel(
    id: &'static str,
    texto: &str,
    t: &crate::tema::Tema,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(20.))
        .py(px(10.))
        .flex()
        .items_center()
        .gap(px(12.))
        .cursor_pointer()
        .hover(|d| d.bg(t.fundo_item_hover))
        .child(div().flex_1().min_w_0().child(texto.to_owned()))
        .child(icone(Icone::Editar, px(20.), t.texto_secundario))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn valores_do_whatsapp_viram_os_textos_do_celular() {
        assert_eq!(rotulo_privacidade("contacts"), "Meus contatos");
        assert_eq!(rotulo_privacidade("none"), "Ninguém");
        assert_eq!(
            rotulo_privacidade("match_last_seen"),
            "Igual ao visto por último"
        );
    }

    #[test]
    fn escolha_muda_so_a_configuracao_pedida() {
        let mut p = Privacidade {
            foto: "all".into(),
            recado: "all".into(),
            ..Privacidade::default()
        };
        definir_privacidade(&mut p, "foto", "contacts");
        assert_eq!(valor_privacidade(&p, "foto"), "contacts");
        assert_eq!(valor_privacidade(&p, "recado"), "all");
        definir_privacidade(&mut p, "inexistente", "none");
        assert_eq!(p.recado, "all");
    }
}
