//! Configurações > Mensagens agendadas > Nova mensagem agendada (e a edição de um existente,
//! na mesma tela).

use std::time::Duration;

use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, SharedString, Subscription, Window,
    div, prelude::*, px,
};

use zap_api::{Agendamento, Contato};
use zap_regras::contas::PESSOAL;

use crate::api::Conversa;
use crate::app::{Lateral, SubConfig, Zap};
use crate::modelo::agendamento::{
    Formulario, LETRAS_DIAS, Repeticao, Textos, Tipo, contas_do_seletor, rotulo_da_conta,
};
use crate::modelo::automacao::detalhe_de;
use crate::modelo::carga::{Carga, Rajada};
use crate::modelo::lista::{casa_busca, contato_digitado};
use crate::telas::lateral::caixa_busca;
use crate::tema::Tema;
use crate::ui::campo::{CampoTexto, EventoCampo};
use crate::ui::comum::{
    avatar, botao_salvar, botao_texto, chip, linha_com_interruptor, rodape_lateral, secao,
    sublinhado,
};

/// Conversas que a busca da conta principal mostra.
const MAX_CONVERSAS: usize = 8;

/// Quanto a busca numa conta de agente espera a digitação parar antes de consultar o serviço:
/// sem ela, cada tecla seria um `GET /api/contatos`.
const ESPERA_BUSCA: Duration = Duration::from_millis(300);

/// Formulário aberto.
pub(crate) struct FormAgendamento {
    form: Formulario,
    texto: Entity<CampoTexto>,
    opcoes: Vec<Entity<CampoTexto>>,
    hora: Entity<CampoTexto>,
    data: Entity<CampoTexto>,
    busca: Entity<CampoTexto>,
    /// A busca de conversa aparece no lugar da escolhida.
    escolhendo: bool,
    /// Resultado da busca na conta de agente escolhida (`GET /api/contatos?conta=<nome>`).
    achados_da_conta: Carga<Vec<Contato>>,
    /// As teclas da busca na conta de agente: só a última consulta o serviço.
    busca_da_conta: Rajada,
    salvando: bool,
    _assinaturas: Vec<Subscription>,
}

impl Zap {
    /// Abre o formulário: novo (com a conversa aberta) ou a edição de `existente`.
    pub(crate) fn abrir_agendamento(
        &mut self,
        existente: Option<&Agendamento>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (form, textos) = match existente {
            Some(a) => Formulario::de(a, &self.fuso),
            None => {
                let aberta = self
                    .aberta
                    .as_ref()
                    .map(|a| a.jid.clone())
                    .unwrap_or_default();
                let nome = self
                    .conversa(&aberta)
                    .map(|c| c.nome.clone())
                    .unwrap_or_default();
                Formulario::novo(&aberta, &nome)
            }
        };
        let campo =
            |texto: &str, placeholder: &'static str, multilinha: bool, cx: &mut Context<Self>| {
                let texto = texto.to_owned();
                cx.new(move |cx| {
                    let mut c = CampoTexto::new(placeholder, multilinha, cx);
                    if multilinha {
                        // Enter quebra a linha; o envio é pelo botão Salvar.
                        c.enter_confirma = false;
                    }
                    c.edicao.definir(&texto);
                    c
                })
            };
        let texto = campo(&textos.texto, "Digite a mensagem", true, cx);
        let hora = campo(&textos.hora, "HH:MM", false, cx);
        let data = campo(&textos.data, "DD/MM/AAAA", false, cx);
        let busca = campo("", "Pesquisar conversa ou número", false, cx);
        let opcoes: Vec<Entity<CampoTexto>> = if textos.opcoes.is_empty() {
            vec![campo("", "Opção", false, cx), campo("", "Opção", false, cx)]
        } else {
            textos
                .opcoes
                .iter()
                .map(|o| campo(o, "Opção", false, cx))
                .collect()
        };
        let escolhendo = form.conversa.is_empty();
        if escolhendo {
            crate::ui::campo::focar(&busca, window, cx);
        }
        let mut assinaturas = vec![cx.subscribe_in(&busca, window, |z, _, e, _, cx| match e {
            EventoCampo::Mudou => z.buscar_conversa_agendamento(cx),
            EventoCampo::Confirmar => z.escolher_primeira_conversa(cx),
            _ => {}
        })];
        for c in [&hora, &data] {
            assinaturas.push(cx.subscribe_in(c, window, |_, _, e, _, cx| {
                if let EventoCampo::Mudou = e {
                    cx.notify();
                }
            }));
        }
        self.form_agendamento = Some(FormAgendamento {
            form,
            texto,
            opcoes,
            hora,
            data,
            busca,
            escolhendo,
            achados_da_conta: Carga::Pronta(Vec::new()),
            busca_da_conta: Rajada::default(),
            salvando: false,
            _assinaturas: assinaturas,
        });
        self.lateral = Lateral::Configuracoes(SubConfig::Agendamento);
        cx.notify();
    }

    fn editar_form(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Formulario)) {
        if let Some(fa) = self.form_agendamento.as_mut() {
            f(&mut fa.form);
            cx.notify();
        }
    }

    fn buscar_conversa_agendamento(&mut self, cx: &mut Context<Self>) {
        let Some(fa) = self.form_agendamento.as_mut() else {
            return;
        };
        cx.notify();
        if fa.form.conta == PESSOAL {
            return;
        }
        let vez = fa.busca_da_conta.nova();
        let termo = fa.busca.read(cx).texto().trim().to_owned();
        if termo.is_empty() {
            fa.achados_da_conta = Carga::Pronta(Vec::new());
            return;
        }
        fa.achados_da_conta = Carga::Carregando;
        let conta = fa.form.conta.clone();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(ESPERA_BUSCA).await;
            this.update(cx, |z, cx| {
                z.consultar_contatos_da_conta(vez, termo, conta, cx)
            })
            .ok();
        })
        .detach();
    }

    /// A consulta da busca na conta de agente `conta`, se nenhuma tecla nem troca de conta veio
    /// depois da `vez`.
    fn consultar_contatos_da_conta(
        &mut self,
        vez: u64,
        termo: String,
        conta: String,
        cx: &mut Context<Self>,
    ) {
        if !self
            .form_agendamento
            .as_ref()
            .is_some_and(|fa| fa.busca_da_conta.ultima(vez))
        {
            return;
        }
        self.chamar(
            cx,
            move |s| crate::rotas::contatos(s, &termo, &conta),
            move |z, r, cx| {
                let Some(fa) = z.form_agendamento.as_mut() else {
                    return;
                };
                if !fa.busca_da_conta.ultima(vez) {
                    return;
                }
                fa.achados_da_conta = match r {
                    Ok(v) => Carga::Pronta(v),
                    Err(e) => Carga::Falhou(e.to_string()),
                };
                cx.notify();
            },
        );
    }

    /// Conversas que a busca oferece: o número digitado e as conversas que casam.
    fn conversas_do_agendamento(&self, cx: &gpui::App) -> Vec<Contato> {
        let Some(fa) = self.form_agendamento.as_ref() else {
            return Vec::new();
        };
        let termo = fa.busca.read(cx).texto().trim().to_owned();
        if termo.is_empty() {
            return Vec::new();
        }
        let mut v: Vec<Contato> = contato_digitado(&termo).into_iter().collect();
        if fa.form.conta == PESSOAL {
            v.extend(
                self.conversas
                    .iter()
                    .filter(|c| casa_busca(c, &termo))
                    .take(MAX_CONVERSAS)
                    .map(contato_da_conversa),
            );
        } else if let Carga::Pronta(achados) = &fa.achados_da_conta {
            v.extend(achados.iter().cloned());
        }
        v
    }

    /// Troca a conta que envia: a busca recomeça nos contatos da conta nova.
    fn trocar_conta_agendamento(&mut self, conta: &str, cx: &mut Context<Self>) {
        let Some(fa) = self.form_agendamento.as_mut() else {
            return;
        };
        if fa.form.conta == conta {
            return;
        }
        conta.clone_into(&mut fa.form.conta);
        // Um resultado da conta anterior que ainda chegue não vale para esta.
        fa.busca_da_conta.nova();
        fa.achados_da_conta = Carga::Pronta(Vec::new());
        self.buscar_conversa_agendamento(cx);
    }

    fn escolher_primeira_conversa(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.conversas_do_agendamento(cx).into_iter().next() {
            self.escolher_conversa_agendamento(c, cx);
        }
    }

    fn escolher_conversa_agendamento(&mut self, c: Contato, cx: &mut Context<Self>) {
        let Some(fa) = self.form_agendamento.as_mut() else {
            return;
        };
        fa.form.conversa = c.jid;
        fa.form.conversa_nome = c.nome;
        fa.escolhendo = false;
        fa.busca.update(cx, |b, cx| b.limpar(cx));
        cx.notify();
    }

    fn salvar_agendamento(&mut self, cx: &mut Context<Self>) {
        let Some(fa) = self.form_agendamento.as_mut() else {
            return;
        };
        if fa.salvando {
            return;
        }
        let textos = Textos {
            texto: fa.texto.read(cx).texto().to_owned(),
            opcoes: fa
                .opcoes
                .iter()
                .map(|o| o.read(cx).texto().to_owned())
                .collect(),
            hora: fa.hora.read(cx).texto().to_owned(),
            data: fa.data.read(cx).texto().to_owned(),
        };
        let a = match fa.form.agendamento(&textos, &self.fuso) {
            Ok(a) => a,
            Err(motivo) => {
                self.avisar(motivo, cx);
                return;
            }
        };
        fa.salvando = true;
        cx.notify();
        self.chamar(
            cx,
            move |s| crate::rotas::salvar_agendamento(s, &a),
            |z, r, cx| {
                if let Some(fa) = z.form_agendamento.as_mut() {
                    fa.salvando = false;
                }
                match r {
                    Ok(_) => {
                        z.form_agendamento = None;
                        z.lateral = Lateral::Configuracoes(SubConfig::Agendadas);
                        z.carregar_agendamentos(cx);
                        z.avisar("Agendamento salvo", cx);
                    }
                    Err(e) => z.avisar(e.to_string(), cx),
                }
            },
        );
    }

    /// Título, corpo e rodapé do formulário.
    pub(crate) fn config_agendamento(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (&'static str, AnyElement, Option<AnyElement>) {
        let t = self.tema.clone();
        let Some(fa) = self.form_agendamento.as_ref() else {
            return ("Nova mensagem agendada", div().into_any_element(), None);
        };
        let titulo = if fa.form.id == 0 {
            "Nova mensagem agendada"
        } else {
            "Editar agendamento"
        };
        let form = fa.form.clone();
        let (texto, hora, data, busca) = (
            fa.texto.clone(),
            fa.hora.clone(),
            fa.data.clone(),
            fa.busca.clone(),
        );
        let opcoes = fa.opcoes.clone();
        let escolhendo = fa.escolhendo;
        let erro_busca = match &fa.achados_da_conta {
            Carga::Falhou(e) => Some(e.clone()),
            _ => None,
        };
        let salvando = fa.salvando;
        let textos = Textos {
            hora: hora.read(cx).texto().to_owned(),
            data: data.read(cx).texto().to_owned(),
            ..Textos::default()
        };
        let resumo = form.resumo(&textos);

        let chips = |id: &'static str,
                     rotulos: [(&'static str, bool); 2],
                     cx: &mut Context<Self>,
                     f: fn(&mut Formulario, usize)| {
            div()
                .flex()
                .gap(px(8.))
                .children(rotulos.into_iter().enumerate().map(|(i, (r, ativo))| {
                    chip((id, i), r, ativo, &t)
                        .on_click(cx.listener(move |z, _, _, cx| z.editar_form(cx, |fo| f(fo, i))))
                }))
        };
        let mut corpo = div()
            .flex()
            .flex_col()
            .pb(px(16.))
            .when(self.conta_pessoal(), |d| {
                let contas = contas_do_seletor(&form.conta, &self.contas_de_agente);
                d.child(secao("Enviar pela conta", &t)).child(
                    div().px(px(20.)).flex().flex_wrap().gap(px(8.)).children(
                        contas.into_iter().map(|conta| {
                            let ativo = conta == form.conta;
                            chip(
                                SharedString::from(format!("conta-{conta}")),
                                rotulo_da_conta(&conta),
                                ativo,
                                &t,
                            )
                            .on_click(cx.listener(
                                move |z, _, _, cx| z.trocar_conta_agendamento(&conta, cx),
                            ))
                        }),
                    ),
                )
            })
            .child(secao("Conversa", &t));
        if escolhendo {
            corpo = corpo.child(self.busca_conversa_agendamento(&busca, erro_busca, cx));
        } else {
            corpo = corpo.child(self.conversa_escolhida(&form, cx));
        }
        corpo = corpo
            .child(secao("Tipo", &t))
            .child(div().px(px(20.)).pb(px(10.)).child(chips(
                "tipo",
                [
                    ("Mensagem", form.tipo == Tipo::Mensagem),
                    ("Enquete", form.tipo == Tipo::Enquete),
                ],
                cx,
                |f, i| {
                    f.tipo = if i == 0 {
                        Tipo::Mensagem
                    } else {
                        Tipo::Enquete
                    };
                },
            )))
            .child(caixa_texto(&texto, form.tipo == Tipo::Enquete, &t));
        if form.tipo == Tipo::Enquete {
            corpo = corpo.child(self.opcoes_enquete(&opcoes, form.multipla, window, cx));
        }
        corpo = corpo
            .child(secao("Quando", &t))
            .child(div().px(px(20.)).pb(px(6.)).child(chips(
                "repeticao",
                [
                    ("Toda semana", form.repeticao == Repeticao::Semanal),
                    ("Uma vez", form.repeticao == Repeticao::Unico),
                ],
                cx,
                |f, i| {
                    f.repeticao = if i == 0 {
                        Repeticao::Semanal
                    } else {
                        Repeticao::Unico
                    };
                },
            )));
        let campo_rotulado = |rotulo: &'static str,
                              largura: f32,
                              campo: &Entity<CampoTexto>,
                              w: &Window,
                              cx: &gpui::App| {
            let foco = crate::ui::campo::focado(campo, w, cx);
            div()
                .w(px(largura))
                .flex()
                .flex_col()
                .child(
                    div()
                        .text_size(px(13.))
                        .text_color(t.texto_secundario)
                        .child(rotulo),
                )
                .child(sublinhado(foco, &t).child(campo.clone()))
        };
        let resumo_div = div()
            .text_size(px(13.))
            .text_color(t.texto_secundario)
            .child(resumo);
        match form.repeticao {
            Repeticao::Semanal => {
                let dias = div().px(px(20.)).py(px(4.)).flex().gap(px(8.)).children(
                    LETRAS_DIAS.iter().enumerate().map(|(d, letra)| {
                        let dia = d as i64;
                        let on = form.dias.contains(&dia);
                        div()
                            .id(("dia", d))
                            .size(px(36.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(px(14.))
                            .border_1()
                            .cursor_pointer()
                            .when(on, |d| {
                                d.bg(t.destaque)
                                    .border_color(t.destaque)
                                    .text_color(t.texto_selo)
                                    .font_weight(FontWeight::MEDIUM)
                            })
                            .when(!on, |d| {
                                d.border_color(t.divisoria).text_color(t.texto_secundario)
                            })
                            .child(*letra)
                            .on_click(cx.listener(move |z, _, _, cx| {
                                z.editar_form(cx, |f| f.alternar_dia(dia))
                            }))
                    }),
                );
                corpo = corpo.child(dias).child(
                    div()
                        .px(px(20.))
                        .pt(px(12.))
                        .flex()
                        .items_end()
                        .gap(px(24.))
                        .child(campo_rotulado("Horário", 120., &hora, window, cx))
                        .child(resumo_div.flex_1().pb(px(8.))),
                );
            }
            Repeticao::Unico => {
                corpo = corpo
                    .child(
                        div()
                            .px(px(20.))
                            .pt(px(4.))
                            .flex()
                            .gap(px(24.))
                            .child(campo_rotulado("Data", 150., &data, window, cx))
                            .child(campo_rotulado("Horário", 100., &hora, window, cx)),
                    )
                    .child(div().px(px(20.)).pt(px(10.)).child(resumo_div));
            }
        }
        let salvar = botao_salvar("salvar-agendamento", "Salvar", salvando, &t)
            .when(!salvando, |b| {
                b.on_click(cx.listener(|z, _, _, cx| z.salvar_agendamento(cx)))
            });
        let rodape = rodape_lateral(&t)
            .child(
                botao_texto("cancelar-agendamento", "Cancelar", false, false, &t).on_click(
                    cx.listener(|z, _, w, cx| {
                        z.form_agendamento = None;
                        z.ir_lateral(Lateral::Configuracoes(SubConfig::Agendadas), w, cx);
                    }),
                ),
            )
            .child(salvar);
        (
            titulo,
            corpo.into_any_element(),
            Some(rodape.into_any_element()),
        )
    }

    fn conversa_escolhida(
        &mut self,
        form: &Formulario,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let jid = form.conversa.clone();
        let nome = if form.conversa_nome.is_empty() || form.conversa_nome == jid {
            self.conversa(&jid)
                .map(|c| c.nome.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| jid.split('@').next().unwrap_or_default().to_owned())
        } else {
            form.conversa_nome.clone()
        };
        let foto_id = self
            .conversa(&jid)
            .map(|c| c.foto_id.clone())
            .unwrap_or_default();
        let foto = self.foto(&jid, &foto_id, cx);
        div()
            .px(px(20.))
            .py(px(6.))
            .flex()
            .items_center()
            .gap(px(14.))
            .child(avatar(&nome, foto, px(40.), jid.ends_with("@g.us"), &t))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(16.))
                    .child(nome),
            )
            .child(
                div()
                    .id("trocar-conversa")
                    .text_size(px(13.))
                    .text_color(t.destaque)
                    .cursor_pointer()
                    .child("Trocar")
                    .on_click(cx.listener(|z, _, w, cx| {
                        if let Some(fa) = z.form_agendamento.as_mut() {
                            fa.escolhendo = true;
                            crate::ui::campo::focar(&fa.busca, w, cx);
                        }
                        cx.notify();
                    })),
            )
    }

    fn busca_conversa_agendamento(
        &mut self,
        busca: &Entity<CampoTexto>,
        erro: Option<String>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let vazio = busca.read(cx).texto().trim().is_empty();
        let mut col = div().flex().flex_col().child(caixa_busca(busca, &t, vazio));
        if let Some(e) = erro {
            return col.child(
                div()
                    .px(px(20.))
                    .py(px(8.))
                    .text_size(px(13.5))
                    .text_color(t.perigo)
                    .child(e),
            );
        }
        let mut lista = div().px(px(8.)).flex().flex_col();
        for (i, c) in self.conversas_do_agendamento(cx).into_iter().enumerate() {
            let grupo = c.jid.ends_with("@g.us");
            let foto_id = self
                .conversa(&c.jid)
                .map(|c| c.foto_id.clone())
                .unwrap_or_default();
            let foto = self.foto(&c.jid, &foto_id, cx);
            let sub = detalhe_de(&c.jid);
            lista = lista.child(
                div()
                    .id(("conversa-agendamento", i))
                    .h(px(72.))
                    .px(px(12.))
                    .rounded(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(14.))
                    .cursor_pointer()
                    .hover(|d| d.bg(t.fundo_item_hover))
                    .child(avatar(&c.nome, foto, px(48.), grupo, &t))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().truncate().text_size(px(16.)).child(c.nome.clone()))
                            .child(
                                div()
                                    .text_size(px(14.))
                                    .text_color(t.texto_secundario)
                                    .child(sub),
                            ),
                    )
                    .on_click(cx.listener(move |z, _, _, cx| {
                        z.escolher_conversa_agendamento(c.clone(), cx)
                    })),
            );
        }
        col = col.child(lista);
        col
    }

    fn opcoes_enquete(
        &mut self,
        opcoes: &[Entity<CampoTexto>],
        multipla: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.tema.clone();
        let mut lista = div().px(px(20.)).flex().flex_col().gap(px(4.));
        for o in opcoes {
            let foco = crate::ui::campo::focado(o, window, cx);
            lista = lista.child(sublinhado(foco, &t).text_size(px(15.)).child(o.clone()));
        }
        lista = lista.child(
            sublinhado(false, &t)
                .id("adicionar-opcao")
                .text_size(px(15.))
                .text_color(t.texto_secundario)
                .cursor_pointer()
                .child("+ Adicionar opção")
                .on_click(cx.listener(|z, _, w, cx| {
                    let campo = cx.new(|cx| CampoTexto::new("Opção", false, cx));
                    crate::ui::campo::focar(&campo, w, cx);
                    if let Some(fa) = z.form_agendamento.as_mut() {
                        fa.opcoes.push(campo);
                    }
                    cx.notify();
                })),
        );
        div()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(20.))
                    .pt(px(12.))
                    .text_size(px(13.))
                    .text_color(t.texto_secundario)
                    .child("Opções"),
            )
            .child(lista)
            .child(
                linha_com_interruptor("multipla", "Permitir várias respostas", None, multipla, &t)
                    .on_click(
                        cx.listener(|z, _, _, cx| z.editar_form(cx, |f| f.multipla = !f.multipla)),
                    ),
            )
    }

    /// Linha "Nova mensagem agendada" no topo da lista.
    pub(crate) fn linha_novo_agendamento(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = &self.tema;
        div()
            .id("novo-agendamento")
            .min_h(px(56.))
            .px(px(20.))
            .py(px(10.))
            .flex()
            .items_center()
            .gap(px(20.))
            .cursor_pointer()
            .hover(|d| d.bg(t.fundo_item_hover))
            .child(
                div()
                    .size(px(40.))
                    .flex_none()
                    .rounded_full()
                    .bg(t.destaque)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(crate::ui::icone::icone(
                        crate::ui::icone::Icone::Adicionar,
                        px(24.),
                        t.texto_selo,
                    )),
            )
            .child(div().flex_1().child("Nova mensagem agendada"))
            .on_click(cx.listener(|z, _, w, cx| z.abrir_agendamento(None, w, cx)))
    }

    /// Pausa ou ativa um agendamento e relê a lista.
    pub(crate) fn alternar_agendamento(&mut self, a: Agendamento, cx: &mut Context<Self>) {
        self.chamar(
            cx,
            move |s| crate::rotas::alternar_agendamento(s, &a),
            |z, r, cx| match r {
                Ok(lista) => z.agendamentos = lista,
                Err(e) => z.avisar(e.to_string(), cx),
            },
        );
    }
}

/// Caixa de texto da mensagem ou da pergunta da enquete (`.caixa-texto`).
fn caixa_texto(campo: &Entity<CampoTexto>, enquete: bool, t: &Tema) -> impl IntoElement {
    div()
        .mx(px(20.))
        .p(px(12.))
        .rounded(px(12.))
        .bg(t.fundo_compositor)
        .text_size(px(15.))
        .min_h(px(if enquete { 48. } else { 72. }))
        .child(campo.clone())
}

fn contato_da_conversa(c: &Conversa) -> Contato {
    Contato {
        jid: c.jid.clone(),
        nome: if c.nome.is_empty() {
            c.numero.clone()
        } else {
            c.nome.clone()
        },
        numero: c.numero.clone(),
        ..Default::default()
    }
}
