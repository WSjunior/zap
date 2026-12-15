//! Tela de conexão da conta, por QR code ou pelo código do número: ocupa a janela enquanto o
//! serviço não tem uma sessão do WhatsApp.

use std::time::Duration;

use gpui::{
    AnyElement, Bounds, Context, Entity, FontWeight, Pixels, SharedString, Stateful, Subscription,
    Window, canvas, div, fill, point, prelude::*, px, size,
};
use jiff::Timestamp;

use zap_api::{CodigoPareamento, CorpoTelefone, EstadoPareamento, RespostaOk};

use crate::app::Zap;
use crate::assets::FONTE_MONO;
use crate::modelo::conexao::{
    self, Modo, Modulos, Passo, minutos, numero_completo, numero_legivel,
};
use crate::tema::Tema;
use crate::ui::campo::{CampoTexto, EventoCampo, focar};
use crate::ui::comum::{botao_texto, girador};

/// Lado do quadro branco do QR code.
const QUADRO: Pixels = px(264.);
/// Margem branca em volta do QR code, que o leitor do celular precisa para achá-lo.
const MARGEM: Pixels = px(16.);
/// Largura das duas colunas.
const LARGURA: Pixels = px(760.);

/// O que só a tela sabe da conexão; o resto vem do serviço.
pub(crate) struct TelaConexao {
    /// `None` até a pessoa escolher: o código já gerado abre no modo do código.
    modo: Option<Modo>,
    numero: Entity<CampoTexto>,
    /// Por que o número ou o pedido não valeu.
    erro: Option<String>,
    gerando: bool,
    /// Volta ao campo do número com um código ainda valendo.
    trocando: bool,
    copiado: bool,
    /// O QR code já foi pedido ao serviço e ainda não chegou.
    qr_pedido: bool,
    /// QR code na tela, já em módulos.
    qr: Option<(String, Option<Modulos>)>,
    /// Um relógio corre a contagem do código.
    contando: bool,
    _campo: Subscription,
}

impl TelaConexao {
    pub(crate) fn nova(window: &mut Window, cx: &mut Context<Zap>) -> Self {
        let numero = cx.new(|cx| {
            let mut campo = CampoTexto::new("+55 ", false, cx).com_limite(24);
            campo.definir("+55 ", cx);
            campo
        });
        let campo = cx.subscribe_in(&numero, window, |zap, _, evento, _, cx| match evento {
            EventoCampo::Confirmar => zap.gerar_codigo(cx),
            EventoCampo::Mudou => {
                zap.conexao.erro = None;
                cx.notify();
            }
            _ => {}
        });
        Self {
            modo: None,
            numero,
            erro: None,
            gerando: false,
            trocando: false,
            copiado: false,
            qr_pedido: false,
            qr: None,
            contando: false,
            _campo: campo,
        }
    }

    fn modo(&self, estado: &EstadoPareamento) -> Modo {
        self.modo.unwrap_or(if estado.codigo.is_some() {
            Modo::Codigo
        } else {
            Modo::Qr
        })
    }

    /// Módulos do QR code, calculados uma vez por código.
    fn modulos(&mut self, texto: &str) -> Option<Modulos> {
        if self.qr.as_ref().is_none_or(|(atual, _)| atual != texto) {
            self.qr = Some((texto.to_owned(), conexao::modulos(texto)));
        }
        self.qr.as_ref().and_then(|(_, modulos)| modulos.clone())
    }
}

impl Zap {
    /// Estado novo do pareamento: pede o QR code que a tela mostra e corre a contagem do código.
    pub(crate) fn acompanhar_conexao(&mut self, cx: &mut Context<Self>) {
        let Some(estado) = &self.estado.pareamento else {
            return;
        };
        if !estado.qr.is_empty() || estado.qr_vencido {
            self.conexao.qr_pedido = false;
        }
        let contar = estado.codigo.is_some() && !self.conexao.contando;
        let agora = Timestamp::now().as_second();
        let sem_qr =
            conexao::passo(estado, self.conexao.modo(estado), false, agora) == Passo::EsperandoQr;
        if contar {
            self.contar_codigo(cx);
        }
        if sem_qr {
            self.pedir_qr(cx);
        }
    }

    fn pedir_qr(&mut self, cx: &mut Context<Self>) {
        if self.conexao.qr_pedido {
            return;
        }
        self.conexao.qr_pedido = true;
        self.chamar(
            cx,
            |s| s.enviar::<RespostaOk>("/api/pareamento/qr", &serde_json::json!({})),
            |zap, r, _| {
                if let Err(e) = r {
                    zap.conexao.qr_pedido = false;
                    if let Some(estado) = &mut zap.estado.pareamento {
                        estado.qr_vencido = true;
                        estado.erro = format!("Não foi possível pedir o QR code: {e}");
                    }
                }
            },
        );
    }

    /// Redesenha a cada segundo enquanto há um código com prazo na tela.
    fn contar_codigo(&mut self, cx: &mut Context<Self>) {
        self.conexao.contando = true;
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let continua = this.update(cx, |zap, cx| {
                    let agora = Timestamp::now().as_second();
                    let valendo = zap
                        .estado
                        .pareamento
                        .as_ref()
                        .and_then(|e| e.codigo.as_ref())
                        .is_some_and(|c| c.valido_ate > agora);
                    zap.conexao.contando = valendo;
                    cx.notify();
                    valendo
                });
                if !matches!(continua, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn gerar_codigo(&mut self, cx: &mut Context<Self>) {
        let Some(telefone) = numero_completo(self.conexao.numero.read(cx).texto()) else {
            self.conexao.erro =
                Some("Número incompleto. Confira o código do país e o DDD.".to_owned());
            cx.notify();
            return;
        };
        self.pedir_codigo(telefone, cx);
    }

    fn pedir_codigo(&mut self, telefone: String, cx: &mut Context<Self>) {
        if self.conexao.gerando {
            return;
        }
        self.conexao.gerando = true;
        self.conexao.erro = None;
        self.chamar(
            cx,
            move |s| {
                s.enviar::<CodigoPareamento>("/api/pareamento/codigo", &CorpoTelefone { telefone })
            },
            |zap, r, cx| {
                zap.conexao.gerando = false;
                match r {
                    Ok(codigo) => {
                        zap.conexao.trocando = false;
                        zap.conexao.copiado = false;
                        if let Some(estado) = &mut zap.estado.pareamento {
                            estado.codigo = Some(codigo);
                        }
                        zap.acompanhar_conexao(cx);
                    }
                    Err(e) => {
                        zap.conexao.trocando = true;
                        zap.conexao.erro = Some(format!(
                            "O WhatsApp não gerou o código ({e}). Confira o número e tente de novo \
                             em alguns minutos."
                        ));
                    }
                }
            },
        );
        cx.notify();
    }

    fn escolher_modo(&mut self, modo: Modo, window: &mut Window, cx: &mut Context<Self>) {
        self.conexao.modo = Some(modo);
        self.conexao.erro = None;
        if modo == Modo::Codigo {
            focar(&self.conexao.numero, window, cx);
        }
        self.acompanhar_conexao(cx);
        cx.notify();
    }

    pub(crate) fn render_conexao(
        &mut self,
        estado: &EstadoPareamento,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let t = self.tema.clone();
        let modo = self.conexao.modo(estado);
        let agora = Timestamp::now().as_second();
        let lado = match conexao::passo(estado, modo, self.conexao.trocando, agora) {
            Passo::EsperandoQr => espera("Gerando o QR code…", &t),
            Passo::Conectando => espera("Celular confirmado.\nConectando a conta…", &t),
            Passo::Qr(texto) => match self.conexao.modulos(&texto) {
                Some(modulos) => coluna()
                    .child(quadro(Some(modulos), 1.))
                    .child(nota("O QR code se renova sozinho.", &t))
                    .into_any_element(),
                None => coluna()
                    .child(nota(
                        "Não foi possível desenhar o QR code. Use o código pelo número.",
                        &t,
                    ))
                    .into_any_element(),
            },
            Passo::QrVencido => self.render_qr_vencido(estado, &t, cx),
            Passo::Numero => self.render_numero(&t, cx),
            Passo::Codigo(codigo, resta) => self.render_codigo(&codigo, resta, &t, cx),
            Passo::CodigoVencido(codigo) => self.render_codigo_vencido(codigo, &t, cx),
        };
        let aviso = if estado.desconectada {
            Some(
                "A conta foi desconectada pelo celular. Conecte de novo para continuar; suas \
                 conversas estão guardadas neste computador."
                    .to_owned(),
            )
        } else {
            None
        };
        let avisos = aviso
            .into_iter()
            .chain((!estado.erro.is_empty()).then(|| estado.erro.clone()));
        div()
            .id("conexao")
            .size_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(22.))
                    .p(px(28.))
                    .children(avisos.map(|texto| {
                        div()
                            .w_full()
                            .max_w(LARGURA)
                            .px(px(16.))
                            .py(px(12.))
                            .rounded(px(10.))
                            .bg(t.fundo_navegacao)
                            .child(texto)
                    }))
                    .child(
                        div()
                            .w_full()
                            .max_w(LARGURA)
                            .flex()
                            .items_start()
                            .gap(px(44.))
                            .child(self.render_passos(modo, &t, cx))
                            .child(div().w(QUADRO).min_h(px(300.)).flex_none().child(lado)),
                    ),
            )
            .child(
                div()
                    .pb(px(16.))
                    .flex_none()
                    .text_center()
                    .text_size(px(12.5))
                    .text_color(t.texto_secundario)
                    .child("Programa independente, sem vínculo com o WhatsApp."),
            )
            .into_any_element()
    }

    /// Título, escolha do modo e os passos no celular.
    fn render_passos(&self, modo: Modo, t: &Tema, cx: &mut Context<Self>) -> impl IntoElement {
        let aba = |id: &'static str, rotulo: &'static str, deste: Modo| {
            div()
                .id(id)
                .px(px(15.))
                .py(px(7.))
                .rounded_full()
                .cursor_pointer()
                .text_size(px(14.))
                .font_weight(FontWeight::MEDIUM)
                .map(|d| {
                    if modo == deste {
                        d.bg(t.fundo_chip_ativo).text_color(t.texto_chip_ativo)
                    } else {
                        d.text_color(t.texto_secundario)
                    }
                })
                .child(rotulo)
        };
        let passos: [&[(&str, bool)]; 3] = match modo {
            Modo::Qr => [
                &[("Abra o WhatsApp no celular.", false)],
                &[
                    ("Entre em ", false),
                    ("Dispositivos conectados", true),
                    (
                        ". No Android fica nos três pontinhos; no iPhone, em Configurações.",
                        false,
                    ),
                ],
                &[
                    ("Toque em ", false),
                    ("Conectar dispositivo", true),
                    (" e aponte a câmera para o QR code.", false),
                ],
            ],
            Modo::Codigo => [
                &[("Digite o número da conta e gere o código.", false)],
                &[
                    ("No celular, abra ", false),
                    ("Dispositivos conectados", true),
                    (" e toque em ", false),
                    ("Conectar dispositivo", true),
                    (".", false),
                ],
                &[
                    ("Escolha ", false),
                    ("Conectar com número de telefone", true),
                    (" e digite o código.", false),
                ],
            ],
        };
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            .child(
                div()
                    .text_size(px(25.))
                    .line_height(px(30.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Conecte sua conta do WhatsApp"),
            )
            .child(
                div()
                    .mt(px(18.))
                    .mb(px(22.))
                    .p(px(3.))
                    .flex()
                    .rounded_full()
                    .bg(t.fundo_busca)
                    .child(
                        aba("modo-qr", "QR code", Modo::Qr)
                            .on_click(cx.listener(|z, _, w, cx| z.escolher_modo(Modo::Qr, w, cx))),
                    )
                    .child(
                        aba("modo-codigo", "Código pelo número", Modo::Codigo).on_click(
                            cx.listener(|z, _, w, cx| z.escolher_modo(Modo::Codigo, w, cx)),
                        ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(13.))
                    .text_size(px(15.))
                    .line_height(px(22.))
                    .children(passos.into_iter().enumerate().map(|(i, trechos)| {
                        div()
                            .flex()
                            .child(
                                div()
                                    .w(px(26.))
                                    .flex_none()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.texto_secundario)
                                    .child((i + 1).to_string()),
                            )
                            .child(div().flex_1().min_w_0().child(frase(trechos)))
                    })),
            )
    }

    /// O último QR code apagado, com o botão de gerar outro por cima.
    fn render_qr_vencido(
        &self,
        estado: &EstadoPareamento,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let ultimo = self.conexao.qr.as_ref().and_then(|(_, m)| m.clone());
        let outro = botao_texto("outro-qr", "Gerar outro QR code", true, false, t)
            .bg(gpui::rgb(0x15803f))
            .text_color(gpui::white())
            .on_click(cx.listener(|z, _, _, cx| {
                if let Some(estado) = &mut z.estado.pareamento {
                    estado.qr_vencido = false;
                    estado.erro.clear();
                }
                z.pedir_qr(cx);
                cx.notify();
            }));
        coluna()
            .child(
                div().relative().child(quadro(ultimo, 0.07)).child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(outro),
                ),
            )
            // Com erro, o aviso no alto diz o que houve.
            .when(estado.erro.is_empty(), |d| {
                d.child(nota("Este venceu sem ninguém ler.", t))
            })
            .into_any_element()
    }

    fn render_numero(&self, t: &Tema, cx: &mut Context<Self>) -> AnyElement {
        let erro = self.conexao.erro.clone();
        let cor = if erro.is_some() {
            t.perigo
        } else {
            t.texto_secundario
        };
        coluna()
            .items_stretch()
            .child(
                div()
                    .mb(px(8.))
                    .font_weight(FontWeight::MEDIUM)
                    .child("Número da conta, com o código do país"),
            )
            .child(
                div()
                    .px(px(14.))
                    .py(px(12.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(t.divisoria)
                    .bg(t.fundo_busca)
                    .text_size(px(18.))
                    .child(self.conexao.numero.clone()),
            )
            .child(
                div()
                    .mt(px(8.))
                    .mb(px(18.))
                    .text_size(px(13.))
                    .text_color(cor)
                    .child(
                        erro.unwrap_or_else(|| "Para o Brasil, +55, o DDD e o número.".to_owned()),
                    ),
            )
            .child(self.botao_gerar(
                "Gerar código",
                t,
                cx.listener(|z, _, _, cx| z.gerar_codigo(cx)),
            ))
            .into_any_element()
    }

    fn botao_gerar(
        &self,
        rotulo: &'static str,
        t: &Tema,
        ao_clicar: impl Fn(&gpui::ClickEvent, &mut Window, &mut gpui::App) + 'static,
    ) -> Stateful<gpui::Div> {
        let gerando = self.conexao.gerando;
        let rotulo = if gerando { "Gerando…" } else { rotulo };
        botao_texto("gerar-codigo", rotulo, true, false, t)
            .when(gerando, |b| b.opacity(0.45))
            .when(!gerando, |b| b.on_click(ao_clicar))
    }

    fn render_codigo(
        &self,
        codigo: &CodigoPareamento,
        resta: i64,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let copia = codigo.codigo.replace('-', "");
        let copiar = if self.conexao.copiado {
            "Copiado"
        } else {
            "Copiar código"
        };
        coluna()
            .child(numero_do_codigo(&codigo.telefone, t))
            .child(caixas(&codigo.codigo, false, t))
            .child(nota(format!("Vale por mais {}", minutos(resta)), t))
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .gap(px(6.))
                    .child(botao_link("copiar-codigo", copiar, t).on_click(cx.listener(
                        move |z, _, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copia.clone()));
                            z.conexao.copiado = true;
                            cx.notify();
                        },
                    )))
                    .child(
                        botao_link("trocar-numero", "Trocar número", t).on_click(cx.listener(
                            |z, _, w, cx| {
                                z.conexao.trocando = true;
                                focar(&z.conexao.numero, w, cx);
                                cx.notify();
                            },
                        )),
                    ),
            )
            .into_any_element()
    }

    fn render_codigo_vencido(
        &self,
        codigo: CodigoPareamento,
        t: &Tema,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let telefone = codigo.telefone.clone();
        coluna()
            .child(numero_do_codigo(&codigo.telefone, t))
            .child(caixas(&codigo.codigo, true, t))
            .child(nota("O código venceu.", t))
            .child(div().mt(px(16.)).child(self.botao_gerar(
                "Gerar outro código",
                t,
                cx.listener(move |z, _, _, cx| z.pedir_codigo(telefone.clone(), cx)),
            )))
            .into_any_element()
    }
}

/// A coluna da direita, centralizada.
fn coluna() -> gpui::Div {
    div().w_full().flex().flex_col().items_center()
}

fn nota(texto: impl Into<SharedString>, t: &Tema) -> impl IntoElement {
    div()
        .mt(px(12.))
        .text_center()
        .text_size(px(13.))
        .text_color(t.texto_secundario)
        .child(texto.into())
}

fn botao_link(id: &'static str, rotulo: &'static str, t: &Tema) -> Stateful<gpui::Div> {
    div()
        .id(id)
        .px(px(8.))
        .py(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .font_weight(FontWeight::MEDIUM)
        .text_color(t.destaque)
        .hover(|d| d.bg(t.fundo_item_hover))
        .child(rotulo)
}

fn espera(texto: &'static str, t: &Tema) -> AnyElement {
    div()
        .size(QUADRO)
        .p(px(20.))
        .rounded(px(12.))
        .bg(t.fundo_navegacao)
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(16.))
        .text_center()
        .child(girador("conexao-espera", px(34.), t.destaque, t))
        .child(texto)
        .into_any_element()
}

fn numero_do_codigo(telefone: &str, t: &Tema) -> impl IntoElement {
    div()
        .mb(px(14.))
        .w_full()
        .flex()
        .justify_center()
        .gap(px(4.))
        .text_color(t.texto_secundario)
        .child("Código para")
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(t.texto)
                .child(numero_legivel(telefone)),
        )
}

/// O código em caixas, com o hífen entre as metades.
fn caixas(codigo: &str, vencido: bool, t: &Tema) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .font_family(FONTE_MONO)
        .font_weight(FontWeight::MEDIUM)
        .text_size(px(24.))
        .when(vencido, |d| d.opacity(0.4).line_through())
        .children(codigo.chars().map(|letra| {
            if letra == '-' {
                return div().text_size(px(18.)).child("-");
            }
            div()
                .w(px(28.))
                .h(px(44.))
                .rounded(px(7.))
                .bg(t.fundo_busca)
                .flex()
                .items_center()
                .justify_center()
                .child(letra.to_string())
        }))
}

/// Frase com trechos em negrito que quebra como um texto só.
fn frase(trechos: &[(&str, bool)]) -> gpui::StyledText {
    let mut texto = String::new();
    let mut negritos = Vec::new();
    for (trecho, negrito) in trechos {
        let inicio = texto.len();
        texto.push_str(trecho);
        if *negrito {
            negritos.push((inicio..texto.len(), FontWeight::SEMIBOLD.into()));
        }
    }
    gpui::StyledText::new(texto).with_highlights(negritos)
}

/// O QR code preto no quadro branco, nos dois temas: invertido, muitos celulares não leem.
fn quadro(modulos: Option<Modulos>, opacidade: f32) -> impl IntoElement {
    div()
        .size(QUADRO)
        .p(MARGEM)
        .rounded(px(12.))
        .bg(gpui::white())
        .child(
            canvas(
                |_, _, _| (),
                move |limites, (), window, _| {
                    if let Some(modulos) = &modulos {
                        pintar_qr(modulos, opacidade, limites, window);
                    }
                },
            )
            .size_full(),
        )
}

/// Pinta os módulos com um número inteiro de pixels da tela: fração deixaria riscos claros
/// entre eles.
fn pintar_qr(modulos: &Modulos, opacidade: f32, limites: Bounds<Pixels>, window: &mut Window) {
    let escala = window.scale_factor();
    let lado = f32::from(limites.size.width);
    let quantos = modulos.lado as f32;
    let modulo = ((lado * escala / quantos).floor() / escala).max(1. / escala);
    let sobra = ((lado - modulo * quantos) / 2. * escala).floor() / escala;
    let origem = limites.origin + point(px(sobra), px(sobra));
    let cor = gpui::black().opacity(opacidade);
    for (y, faixas) in modulos.linhas.iter().enumerate() {
        for &(x, tamanho) in faixas {
            let canto = origem + point(px(x as f32 * modulo), px(y as f32 * modulo));
            let faixa = size(px(tamanho as f32 * modulo), px(modulo));
            window.paint_quad(fill(Bounds::new(canto, faixa), cor));
        }
    }
}

/// Faixa no topo da lista enquanto o histórico da conta recém-conectada chega.
pub(crate) fn faixa_recebendo(t: &Tema) -> impl IntoElement {
    let trilho = t.texto_chip_ativo.opacity(0.25);
    div()
        .mx(px(12.))
        .mb(px(8.))
        .px(px(12.))
        .py(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(10.))
        .bg(t.fundo_chip_ativo)
        .text_color(t.texto_chip_ativo)
        .text_size(px(13.5))
        .child(crate::ui::comum::girador_com_trilho(
            "recebendo",
            px(16.),
            t.texto_chip_ativo,
            trilho,
        ))
        .child("Recebendo suas conversas do celular. Já dá para usar.")
}
