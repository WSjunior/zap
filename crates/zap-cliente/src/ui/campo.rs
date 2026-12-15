//! Campo de texto de uma ou várias linhas, com quebra automática, seleção, IME, área de
//! transferência e desfazer. Adaptado do exemplo `input.rs` do GPUI (Apache-2.0), estendido
//! para várias linhas.

use std::ops::Range;

use gpui::{
    App, Bounds, ClipboardEntry, ClipboardItem, Context, CursorStyle, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, Hsla, Image, KeyBinding, LayoutId, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PaintQuad, Pixels, Point, SharedString, Style, TextAlign,
    TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, div, fill, point,
    prelude::*, px, relative, size,
};

use crate::modelo::edicao::Edicao;

actions!(
    campo,
    [
        Apagar,
        ApagarPalavra,
        ApagarSeguinte,
        ApagarPalavraSeguinte,
        Esquerda,
        Direita,
        PalavraEsquerda,
        PalavraDireita,
        SelecionarEsquerda,
        SelecionarDireita,
        SelecionarPalavraEsquerda,
        SelecionarPalavraDireita,
        Cima,
        Baixo,
        SelecionarCima,
        SelecionarBaixo,
        Inicio,
        Fim,
        SelecionarInicio,
        SelecionarFim,
        InicioTexto,
        FimTexto,
        SelecionarTudo,
        Copiar,
        Recortar,
        Colar,
        Desfazer,
        Refazer,
        Confirmar,
        QuebrarLinha,
        Cancelar,
        Tab,
    ]
);

/// Atalhos do campo (contexto `Campo`).
pub(crate) fn atalhos() -> Vec<KeyBinding> {
    let c = Some("Campo");
    vec![
        KeyBinding::new("backspace", Apagar, c),
        KeyBinding::new("ctrl-backspace", ApagarPalavra, c),
        KeyBinding::new("delete", ApagarSeguinte, c),
        KeyBinding::new("ctrl-delete", ApagarPalavraSeguinte, c),
        KeyBinding::new("left", Esquerda, c),
        KeyBinding::new("right", Direita, c),
        KeyBinding::new("ctrl-left", PalavraEsquerda, c),
        KeyBinding::new("ctrl-right", PalavraDireita, c),
        KeyBinding::new("shift-left", SelecionarEsquerda, c),
        KeyBinding::new("shift-right", SelecionarDireita, c),
        KeyBinding::new("ctrl-shift-left", SelecionarPalavraEsquerda, c),
        KeyBinding::new("ctrl-shift-right", SelecionarPalavraDireita, c),
        KeyBinding::new("up", Cima, c),
        KeyBinding::new("down", Baixo, c),
        KeyBinding::new("shift-up", SelecionarCima, c),
        KeyBinding::new("shift-down", SelecionarBaixo, c),
        KeyBinding::new("home", Inicio, c),
        KeyBinding::new("end", Fim, c),
        KeyBinding::new("shift-home", SelecionarInicio, c),
        KeyBinding::new("shift-end", SelecionarFim, c),
        KeyBinding::new("ctrl-home", InicioTexto, c),
        KeyBinding::new("ctrl-end", FimTexto, c),
        KeyBinding::new("ctrl-a", SelecionarTudo, c),
        KeyBinding::new("ctrl-c", Copiar, c),
        KeyBinding::new("ctrl-x", Recortar, c),
        KeyBinding::new("ctrl-v", Colar, c),
        KeyBinding::new("shift-insert", Colar, c),
        KeyBinding::new("ctrl-z", Desfazer, c),
        KeyBinding::new("ctrl-shift-z", Refazer, c),
        KeyBinding::new("ctrl-y", Refazer, c),
        KeyBinding::new("enter", Confirmar, c),
        KeyBinding::new("shift-enter", QuebrarLinha, c),
        KeyBinding::new("escape", Cancelar, c),
        KeyBinding::new("tab", Tab, c),
    ]
}

/// O que o campo avisa a quem o usa.
#[derive(Debug, Clone)]
pub(crate) enum EventoCampo {
    Mudou,
    /// Enter (ou Ctrl+Enter quando o Enter quebra linha).
    Confirmar,
    Cancelar,
    /// Seta para cima/baixo sem para onde ir (listas de sugestão, editar a última mensagem).
    CimaNoInicio,
    BaixoNoFim,
    Tab,
    /// Imagem colada da área de transferência.
    ColarImagem(Image),
}

/// Trecho do texto com estilo próprio (formatação ao vivo, menção).
#[derive(Debug, Clone)]
pub(crate) struct Realce {
    pub faixa: Range<usize>,
    pub cor: Option<Hsla>,
    pub negrito: bool,
    pub italico: bool,
    pub tachado: bool,
    pub mono: bool,
}

/// Função que calcula os realces do texto atual.
type Realcador = dyn Fn(&str) -> Vec<Realce>;

/// Cor do texto selecionado (campos e balões).
pub(crate) const COR_SELECAO: Hsla = gpui::hsla(0.55, 0.8, 0.5, 0.35);

pub(crate) struct CampoTexto {
    foco: FocusHandle,
    pub edicao: Edicao,
    pub placeholder: SharedString,
    pub multilinha: bool,
    /// Enter confirma (padrão); com `false`, Enter quebra a linha e Ctrl+Enter confirma.
    pub enter_confirma: bool,
    pub cor_placeholder: Hsla,
    pub cor_cursor: Hsla,
    pub cor_selecao: Hsla,
    /// As setas para cima e para baixo vão a quem usa o campo (lista de sugestões aberta), em vez
    /// de andar entre as linhas.
    pub setas_para_fora: bool,
    realcar: Option<Box<Realcador>>,
    linhas: Vec<(usize, WrappedLine)>,
    limites: Option<Bounds<Pixels>>,
    altura_linha: Pixels,
    selecionando: bool,
    /// Coluna x desejada ao subir/descer entre linhas.
    coluna: Option<Pixels>,
}

impl EventEmitter<EventoCampo> for CampoTexto {}

impl Focusable for CampoTexto {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.foco.clone()
    }
}

impl CampoTexto {
    pub(crate) fn new(
        placeholder: impl Into<SharedString>,
        multilinha: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        Self {
            foco: cx.focus_handle(),
            edicao: Edicao::default(),
            placeholder: placeholder.into(),
            multilinha,
            enter_confirma: true,
            cor_placeholder: gpui::hsla(0., 0., 0.5, 1.),
            cor_cursor: gpui::hsla(0.4, 0.7, 0.45, 1.),
            cor_selecao: COR_SELECAO,
            setas_para_fora: false,
            realcar: None,
            linhas: Vec::new(),
            limites: None,
            altura_linha: px(20.),
            selecionando: false,
            coluna: None,
        }
    }

    /// Limita o texto a `limite` caracteres (nome e descrição do grupo).
    pub(crate) fn com_limite(mut self, limite: usize) -> Self {
        self.edicao = Edicao::com_limite(limite);
        self
    }

    pub(crate) fn com_realce(mut self, f: impl Fn(&str) -> Vec<Realce> + 'static) -> Self {
        self.realcar = Some(Box::new(f));
        self
    }

    pub(crate) fn texto(&self) -> &str {
        self.edicao.texto()
    }

    pub(crate) fn definir(&mut self, texto: &str, cx: &mut Context<Self>) {
        self.edicao.definir(texto);
        cx.emit(EventoCampo::Mudou);
        cx.notify();
    }

    pub(crate) fn limpar(&mut self, cx: &mut Context<Self>) {
        self.definir("", cx);
    }

    /// Insere no cursor (emoji escolhido no painel, menção).
    pub(crate) fn inserir(&mut self, texto: &str, cx: &mut Context<Self>) {
        self.edicao.inserir(texto);
        cx.emit(EventoCampo::Mudou);
        cx.notify();
    }

    /// Troca uma faixa (completar a menção @).
    pub(crate) fn substituir(&mut self, faixa: Range<usize>, texto: &str, cx: &mut Context<Self>) {
        self.edicao.substituir(Some(faixa), texto);
        cx.emit(EventoCampo::Mudou);
        cx.notify();
    }

    fn mudou(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.coluna = None;
        window.notify_text_input_changed(&self.foco);
        cx.emit(EventoCampo::Mudou);
        cx.notify();
    }

    fn moveu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.coluna = None;
        window.notify_text_selection_changed(&self.foco);
        cx.notify();
    }

    fn apagar(&mut self, _: &Apagar, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.apagar_anterior(false);
        self.mudou(w, cx);
    }
    fn apagar_palavra(&mut self, _: &ApagarPalavra, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.apagar_anterior(true);
        self.mudou(w, cx);
    }
    fn apagar_seguinte(&mut self, _: &ApagarSeguinte, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.apagar_seguinte(false);
        self.mudou(w, cx);
    }
    fn apagar_palavra_seguinte(
        &mut self,
        _: &ApagarPalavraSeguinte,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edicao.apagar_seguinte(true);
        self.mudou(w, cx);
    }
    fn esquerda(&mut self, _: &Esquerda, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.esquerda(false, false);
        self.moveu(w, cx);
    }
    fn direita(&mut self, _: &Direita, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.direita(false, false);
        self.moveu(w, cx);
    }
    fn palavra_esquerda(&mut self, _: &PalavraEsquerda, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.esquerda(false, true);
        self.moveu(w, cx);
    }
    fn palavra_direita(&mut self, _: &PalavraDireita, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.direita(false, true);
        self.moveu(w, cx);
    }
    fn sel_esquerda(&mut self, _: &SelecionarEsquerda, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.esquerda(true, false);
        self.moveu(w, cx);
    }
    fn sel_direita(&mut self, _: &SelecionarDireita, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.direita(true, false);
        self.moveu(w, cx);
    }
    fn sel_palavra_esquerda(
        &mut self,
        _: &SelecionarPalavraEsquerda,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edicao.esquerda(true, true);
        self.moveu(w, cx);
    }
    fn sel_palavra_direita(
        &mut self,
        _: &SelecionarPalavraDireita,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edicao.direita(true, true);
        self.moveu(w, cx);
    }
    fn inicio(&mut self, _: &Inicio, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.inicio_linha(false);
        self.moveu(w, cx);
    }
    fn fim(&mut self, _: &Fim, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.fim_linha(false);
        self.moveu(w, cx);
    }
    fn sel_inicio(&mut self, _: &SelecionarInicio, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.inicio_linha(true);
        self.moveu(w, cx);
    }
    fn sel_fim(&mut self, _: &SelecionarFim, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.fim_linha(true);
        self.moveu(w, cx);
    }
    fn inicio_texto(&mut self, _: &InicioTexto, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.mover_para(0);
        self.moveu(w, cx);
    }
    fn fim_texto(&mut self, _: &FimTexto, w: &mut Window, cx: &mut Context<Self>) {
        let n = self.edicao.texto().len();
        self.edicao.mover_para(n);
        self.moveu(w, cx);
    }
    fn selecionar_tudo(&mut self, _: &SelecionarTudo, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.selecionar_tudo();
        self.moveu(w, cx);
    }
    fn copiar(&mut self, _: &Copiar, _: &mut Window, cx: &mut Context<Self>) {
        if !self.edicao.selecao().is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.edicao.selecionado().to_owned(),
            ));
        }
    }
    fn recortar(&mut self, _: &Recortar, w: &mut Window, cx: &mut Context<Self>) {
        if !self.edicao.selecao().is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.edicao.selecionado().to_owned(),
            ));
            self.edicao.inserir("");
            self.mudou(w, cx);
        }
    }
    fn colar(&mut self, _: &Colar, w: &mut Window, cx: &mut Context<Self>) {
        let Some(item) = cx.read_from_clipboard() else {
            return;
        };
        if let Some(imagem) = item.entries().iter().find_map(|e| match e {
            ClipboardEntry::Image(i) => Some(i.clone()),
            _ => None,
        }) {
            cx.emit(EventoCampo::ColarImagem(imagem));
            return;
        }
        if let Some(texto) = item.text() {
            let texto = if self.multilinha {
                texto.replace("\r\n", "\n")
            } else {
                texto.replace(['\r', '\n'], " ")
            };
            self.edicao.inserir(&texto);
            self.mudou(w, cx);
        }
    }
    fn desfazer(&mut self, _: &Desfazer, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.desfazer();
        self.mudou(w, cx);
    }
    fn refazer(&mut self, _: &Refazer, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.refazer();
        self.mudou(w, cx);
    }
    fn confirmar(&mut self, _: &Confirmar, w: &mut Window, cx: &mut Context<Self>) {
        if self.multilinha && !self.enter_confirma {
            self.edicao.inserir("\n");
            self.mudou(w, cx);
        } else {
            cx.emit(EventoCampo::Confirmar);
        }
    }
    fn quebrar_linha(&mut self, _: &QuebrarLinha, w: &mut Window, cx: &mut Context<Self>) {
        if self.multilinha {
            self.edicao.inserir("\n");
            self.mudou(w, cx);
        } else {
            cx.emit(EventoCampo::Confirmar);
        }
    }
    fn cancelar(&mut self, _: &Cancelar, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(EventoCampo::Cancelar);
    }
    fn tab(&mut self, _: &Tab, _: &mut Window, cx: &mut Context<Self>) {
        cx.emit(EventoCampo::Tab);
    }

    fn vertical(&mut self, delta: f32, estender: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.setas_para_fora && !estender {
            cx.emit(if delta < 0. {
                EventoCampo::CimaNoInicio
            } else {
                EventoCampo::BaixoNoFim
            });
            return;
        }
        let cursor = self.edicao.cursor();
        let Some(pos) = self.posicao(cursor) else {
            return;
        };
        let x = *self.coluna.get_or_insert(pos.x);
        let alvo_y = pos.y + self.altura_linha * delta + self.altura_linha / 2.;
        let total = self.altura_total();
        if alvo_y < px(0.) {
            if estender {
                self.edicao.ir(0, true);
                self.moveu(w, cx);
            } else {
                cx.emit(EventoCampo::CimaNoInicio);
            }
            return;
        }
        if alvo_y > total {
            if estender {
                let n = self.edicao.texto().len();
                self.edicao.ir(n, true);
                self.moveu(w, cx);
            } else {
                cx.emit(EventoCampo::BaixoNoFim);
            }
            return;
        }
        let indice = self.indice_em(point(x, alvo_y));
        self.edicao.ir(indice, estender);
        window_notify_sel(w, &self.foco);
        self.coluna = Some(x);
        cx.notify();
    }
    fn cima(&mut self, _: &Cima, w: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1., false, w, cx);
    }
    fn baixo(&mut self, _: &Baixo, w: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1., false, w, cx);
    }
    fn sel_cima(&mut self, _: &SelecionarCima, w: &mut Window, cx: &mut Context<Self>) {
        self.vertical(-1., true, w, cx);
    }
    fn sel_baixo(&mut self, _: &SelecionarBaixo, w: &mut Window, cx: &mut Context<Self>) {
        self.vertical(1., true, w, cx);
    }

    fn altura_total(&self) -> Pixels {
        let visuais: usize = self
            .linhas
            .iter()
            .map(|(_, l)| l.wrap_boundaries().len() + 1)
            .sum();
        self.altura_linha * visuais.max(1) as f32
    }

    /// Posição local (relativa ao canto do texto) do índice.
    fn posicao(&self, indice: usize) -> Option<Point<Pixels>> {
        let mut y = px(0.);
        for (inicio, linha) in &self.linhas {
            let fim = inicio + linha.len();
            if indice >= *inicio && indice <= fim {
                let p = linha.position_for_index(indice - inicio, self.altura_linha)?;
                return Some(point(p.x, y + p.y));
            }
            y += self.altura_linha * (linha.wrap_boundaries().len() + 1) as f32;
        }
        None
    }

    /// Índice mais próximo de um ponto local.
    fn indice_em(&self, p: Point<Pixels>) -> usize {
        let mut y = px(0.);
        for (inicio, linha) in &self.linhas {
            let altura = self.altura_linha * (linha.wrap_boundaries().len() + 1) as f32;
            if p.y < y + altura {
                let local = point(p.x.max(px(0.)), (p.y - y).max(px(0.)));
                let i = match linha.closest_index_for_position(local, self.altura_linha) {
                    Ok(i) | Err(i) => i,
                };
                return inicio + i;
            }
            y += altura;
        }
        self.edicao.texto().len()
    }

    fn indice_do_mouse(&self, posicao: Point<Pixels>) -> usize {
        let Some(limites) = self.limites else {
            return 0;
        };
        if posicao.y < limites.top() {
            return 0;
        }
        self.indice_em(posicao - limites.origin)
    }

    fn mouse_baixo(&mut self, e: &MouseDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let i = self.indice_do_mouse(e.position);
        match e.click_count {
            2 => self.edicao.definir_selecao(self.edicao.palavra_em(i)),
            n if n >= 3 => self.edicao.selecionar_tudo(),
            _ => {
                self.selecionando = true;
                self.edicao.ir(i, e.modifiers.shift);
            }
        }
        self.moveu(w, cx);
    }

    fn mouse_cima(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.selecionando = false;
    }

    fn mouse_move(&mut self, e: &MouseMoveEvent, w: &mut Window, cx: &mut Context<Self>) {
        if self.selecionando {
            let i = self.indice_do_mouse(e.position);
            self.edicao.selecionar_ate(i);
            self.moveu(w, cx);
        }
    }
}

fn window_notify_sel(w: &mut Window, foco: &FocusHandle) {
    w.notify_text_selection_changed(foco);
}

impl EntityInputHandler for CampoTexto {
    fn text_for_range(
        &mut self,
        faixa: Range<usize>,
        real: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let f = self.edicao.de_utf16(faixa.start)..self.edicao.de_utf16(faixa.end);
        real.replace(self.edicao.para_utf16(f.start)..self.edicao.para_utf16(f.end));
        self.edicao.texto().get(f).map(str::to_owned)
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let s = self.edicao.selecao();
        Some(UTF16Selection {
            range: self.edicao.para_utf16(s.start)..self.edicao.para_utf16(s.end),
            reversed: self.edicao.invertida(),
        })
    }

    fn set_selected_text_range(
        &mut self,
        faixa: Range<usize>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let f = self.edicao.de_utf16(faixa.start)..self.edicao.de_utf16(faixa.end);
        self.edicao.definir_selecao(f);
        self.moveu(w, cx);
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.edicao.texto().encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.edicao
            .marcada
            .as_ref()
            .map(|f| self.edicao.para_utf16(f.start)..self.edicao.para_utf16(f.end))
    }

    fn unmark_text(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.edicao.marcada = None;
        self.mudou(w, cx);
    }

    fn replace_text_in_range(
        &mut self,
        faixa: Option<Range<usize>>,
        novo: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let f = faixa.map(|f| self.edicao.de_utf16(f.start)..self.edicao.de_utf16(f.end));
        let novo = if self.multilinha {
            novo.to_owned()
        } else {
            novo.replace('\n', " ")
        };
        self.edicao.substituir(f, &novo);
        self.mudou(w, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        faixa: Option<Range<usize>>,
        novo: &str,
        selecao: Option<Range<usize>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let f = faixa.map(|f| self.edicao.de_utf16(f.start)..self.edicao.de_utf16(f.end));
        // A seleção vem em UTF-16 relativa ao texto novo.
        let selecao = selecao.map(|s| {
            let ate = |n: usize| {
                let mut u16 = 0;
                let mut u8 = 0;
                for ch in novo.chars() {
                    if u16 >= n {
                        break;
                    }
                    u16 += ch.len_utf16();
                    u8 += ch.len_utf8();
                }
                u8
            };
            ate(s.start)..ate(s.end)
        });
        self.edicao.compor(f, novo, selecao);
        self.mudou(w, cx);
    }

    fn bounds_for_range(
        &mut self,
        faixa: Range<usize>,
        limites: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let inicio = self.posicao(self.edicao.de_utf16(faixa.start))?;
        let fim = self.posicao(self.edicao.de_utf16(faixa.end))?;
        Some(Bounds::from_corners(
            limites.origin + inicio,
            limites.origin + point(fim.x, fim.y + self.altura_linha),
        ))
    }

    fn character_index_for_point(
        &mut self,
        p: Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let local = self.limites?.localize(&p)?;
        Some(self.edicao.para_utf16(self.indice_em(local)))
    }
}

struct ElementoTexto {
    campo: Entity<CampoTexto>,
}

struct Pintura {
    linhas: Vec<(usize, WrappedLine)>,
    selecoes: Vec<PaintQuad>,
    cursor: Option<PaintQuad>,
    placeholder: bool,
}

/// O campo tem o foco do teclado (sublinhado verde do mock).
pub(crate) fn focado(campo: &Entity<CampoTexto>, window: &Window, cx: &App) -> bool {
    campo.read(cx).foco.is_focused(window)
}

/// Põe o foco do teclado no campo.
pub(crate) fn focar(campo: &Entity<CampoTexto>, window: &mut Window, cx: &mut App) {
    let foco = campo.read(cx).foco.clone();
    window.focus(&foco, cx);
}

/// Texto, faixas de estilo e cores para moldar o conteúdo atual.
fn moldes(campo: &CampoTexto, window: &Window) -> (String, Vec<TextRun>, bool) {
    let estilo = window.text_style();
    let vazio = campo.edicao.texto().is_empty();
    let texto = if vazio {
        campo.placeholder.to_string()
    } else {
        campo.edicao.texto().to_owned()
    };
    let base = TextRun {
        len: texto.len(),
        font: estilo.font(),
        color: if vazio {
            campo.cor_placeholder
        } else {
            estilo.color
        },
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    if vazio {
        return (texto, vec![base], true);
    }
    // Fronteiras de estilo: realces e composição do IME.
    let mut realces = campo
        .realcar
        .as_ref()
        .map(|f| f(&texto))
        .unwrap_or_default();
    if let Some(m) = campo.edicao.marcada.clone() {
        realces.push(Realce {
            faixa: m,
            cor: None,
            negrito: false,
            italico: false,
            tachado: false,
            mono: false,
        });
    }
    let mut cortes: Vec<usize> = vec![0, texto.len()];
    for r in &realces {
        cortes.push(r.faixa.start.min(texto.len()));
        cortes.push(r.faixa.end.min(texto.len()));
    }
    cortes.sort_unstable();
    cortes.dedup();
    let mut runs = Vec::new();
    for par in cortes.windows(2) {
        let (a, b) = (par[0], par[1]);
        if a == b || !texto.is_char_boundary(a) || !texto.is_char_boundary(b) {
            continue;
        }
        let mut run = TextRun {
            len: b - a,
            ..base.clone()
        };
        for r in realces
            .iter()
            .filter(|r| r.faixa.start <= a && r.faixa.end >= b)
        {
            if let Some(cor) = r.cor {
                run.color = cor;
            }
            if r.negrito {
                run.font.weight = gpui::FontWeight::BOLD;
            }
            if r.italico {
                run.font.style = gpui::FontStyle::Italic;
            }
            if r.tachado {
                run.strikethrough = Some(gpui::StrikethroughStyle {
                    thickness: px(1.),
                    color: Some(run.color),
                });
            }
            if r.mono {
                run.font.family = "monospace".into();
            }
        }
        if campo
            .edicao
            .marcada
            .as_ref()
            .is_some_and(|m| m.start <= a && m.end >= b)
        {
            run.underline = Some(UnderlineStyle {
                color: Some(run.color),
                thickness: px(1.),
                wavy: false,
            });
        }
        runs.push(run);
    }
    (texto, runs, false)
}

/// Molda o texto em parágrafos (`\n`) com quebra em `largura`.
fn moldar(
    texto: &str,
    runs: &[TextRun],
    largura: Option<Pixels>,
    window: &Window,
) -> Vec<(usize, WrappedLine)> {
    let estilo = window.text_style();
    let tamanho = estilo.font_size.to_pixels(window.rem_size());
    window
        .text_system()
        .shape_text(
            SharedString::from(texto.to_owned()),
            tamanho,
            runs,
            largura,
            None,
        )
        .map(|linhas| {
            let mut inicio = 0;
            linhas
                .into_iter()
                .map(|l| {
                    let i = inicio;
                    inicio += l.len() + 1;
                    (i, l)
                })
                .collect()
        })
        .unwrap_or_default()
}

impl Element for ElementoTexto {
    type RequestLayoutState = ();
    type PrepaintState = Pintura;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let campo = self.campo.read(cx);
        let (texto, runs, _) = moldes(campo, window);
        let multilinha = campo.multilinha;
        let altura_linha = window.line_height();
        let mut estilo = Style::default();
        estilo.size.width = relative(1.).into();
        if !multilinha {
            estilo.size.height = altura_linha.into();
            return (window.request_layout(estilo, [], cx), ());
        }
        let id = window.request_measured_layout(estilo, move |conhecido, disponivel, window, _| {
            let largura = conhecido.width.or(match disponivel.width {
                gpui::AvailableSpace::Definite(l) => Some(l),
                _ => None,
            });
            let linhas = moldar(&texto, &runs, largura, window);
            let visuais: usize = linhas
                .iter()
                .map(|(_, l)| l.wrap_boundaries().len() + 1)
                .sum();
            size(
                largura.unwrap_or(px(100.)),
                altura_linha * visuais.max(1) as f32,
            )
        });
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        limites: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Pintura {
        let altura_linha = window.line_height();
        let campo = self.campo.read(cx);
        let (texto, runs, placeholder) = moldes(campo, window);
        let largura = campo.multilinha.then_some(limites.size.width);
        let linhas = moldar(&texto, &runs, largura, window);
        let cor_cursor = campo.cor_cursor;
        let cor_selecao = campo.cor_selecao;
        let selecao = campo.edicao.selecao();
        let cursor = campo.edicao.cursor();

        // Posições com as linhas recém-moldadas.
        let pos = |indice: usize| -> Option<Point<Pixels>> {
            let mut y = px(0.);
            for (inicio, linha) in &linhas {
                let fim = inicio + linha.len();
                if indice >= *inicio && indice <= fim {
                    let p = linha.position_for_index(indice - inicio, altura_linha)?;
                    return Some(point(p.x, y + p.y));
                }
                y += altura_linha * (linha.wrap_boundaries().len() + 1) as f32;
            }
            None
        };
        let mut selecoes = Vec::new();
        let mut quad_cursor = None;
        if placeholder {
            quad_cursor = Some(fill(
                Bounds::new(limites.origin, size(px(1.5), altura_linha)),
                cor_cursor,
            ));
        } else if selecao.is_empty() {
            if let Some(p) = pos(cursor) {
                quad_cursor = Some(fill(
                    Bounds::new(limites.origin + p, size(px(1.5), altura_linha)),
                    cor_cursor,
                ));
            }
        } else if let (Some(a), Some(b)) = (pos(selecao.start), pos(selecao.end)) {
            let largura_total = limites.size.width;
            if a.y == b.y {
                selecoes.push(fill(
                    Bounds::from_corners(
                        limites.origin + a,
                        limites.origin + point(b.x, b.y + altura_linha),
                    ),
                    cor_selecao,
                ));
            } else {
                selecoes.push(fill(
                    Bounds::from_corners(
                        limites.origin + a,
                        limites.origin + point(largura_total, a.y + altura_linha),
                    ),
                    cor_selecao,
                ));
                if b.y > a.y + altura_linha {
                    selecoes.push(fill(
                        Bounds::from_corners(
                            limites.origin + point(px(0.), a.y + altura_linha),
                            limites.origin + point(largura_total, b.y),
                        ),
                        cor_selecao,
                    ));
                }
                selecoes.push(fill(
                    Bounds::from_corners(
                        limites.origin + point(px(0.), b.y),
                        limites.origin + point(b.x, b.y + altura_linha),
                    ),
                    cor_selecao,
                ));
            }
        }
        Pintura {
            linhas,
            selecoes,
            cursor: quad_cursor,
            placeholder,
        }
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        limites: Bounds<Pixels>,
        _: &mut (),
        pintura: &mut Pintura,
        window: &mut Window,
        cx: &mut App,
    ) {
        let foco = self.campo.read(cx).foco.clone();
        window.handle_input(
            &foco,
            ElementInputHandler::new(limites, self.campo.clone()),
            cx,
        );
        let altura_linha = window.line_height();
        for q in pintura.selecoes.drain(..) {
            window.paint_quad(q);
        }
        let mut y = px(0.);
        for (_, linha) in &pintura.linhas {
            let _ = linha.paint(
                limites.origin + point(px(0.), y),
                altura_linha,
                TextAlign::Left,
                None,
                window,
                cx,
            );
            y += altura_linha * (linha.wrap_boundaries().len() + 1) as f32;
        }
        if foco.is_focused(window)
            && let Some(c) = pintura.cursor.take()
        {
            window.paint_quad(c);
        }
        let linhas = if pintura.placeholder {
            Vec::new()
        } else {
            std::mem::take(&mut pintura.linhas)
        };
        self.campo.update(cx, |campo, _| {
            campo.linhas = linhas;
            campo.limites = Some(limites);
            campo.altura_linha = altura_linha;
        });
    }
}

impl Render for CampoTexto {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("campo")
            .w_full()
            .key_context("Campo")
            .track_focus(&self.foco)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::apagar))
            .on_action(cx.listener(Self::apagar_palavra))
            .on_action(cx.listener(Self::apagar_seguinte))
            .on_action(cx.listener(Self::apagar_palavra_seguinte))
            .on_action(cx.listener(Self::esquerda))
            .on_action(cx.listener(Self::direita))
            .on_action(cx.listener(Self::palavra_esquerda))
            .on_action(cx.listener(Self::palavra_direita))
            .on_action(cx.listener(Self::sel_esquerda))
            .on_action(cx.listener(Self::sel_direita))
            .on_action(cx.listener(Self::sel_palavra_esquerda))
            .on_action(cx.listener(Self::sel_palavra_direita))
            .on_action(cx.listener(Self::cima))
            .on_action(cx.listener(Self::baixo))
            .on_action(cx.listener(Self::sel_cima))
            .on_action(cx.listener(Self::sel_baixo))
            .on_action(cx.listener(Self::inicio))
            .on_action(cx.listener(Self::fim))
            .on_action(cx.listener(Self::sel_inicio))
            .on_action(cx.listener(Self::sel_fim))
            .on_action(cx.listener(Self::inicio_texto))
            .on_action(cx.listener(Self::fim_texto))
            .on_action(cx.listener(Self::selecionar_tudo))
            .on_action(cx.listener(Self::copiar))
            .on_action(cx.listener(Self::recortar))
            .on_action(cx.listener(Self::colar))
            .on_action(cx.listener(Self::desfazer))
            .on_action(cx.listener(Self::refazer))
            .on_action(cx.listener(Self::confirmar))
            .on_action(cx.listener(Self::quebrar_linha))
            .on_action(cx.listener(Self::cancelar))
            .on_action(cx.listener(Self::tab))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::mouse_baixo))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::mouse_cima))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::mouse_cima))
            .on_mouse_move(cx.listener(Self::mouse_move))
            .child(ElementoTexto { campo: cx.entity() })
    }
}
