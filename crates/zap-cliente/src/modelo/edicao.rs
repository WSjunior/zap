//! Estado de edição de um campo de texto: conteúdo, seleção, composição do IME e desfazer.
//! Os índices são bytes UTF-8 sempre em fronteira de grafema.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Edicao {
    texto: String,
    selecao: Range<usize>,
    invertida: bool,
    /// Trecho em composição pelo IME (sublinhado).
    pub marcada: Option<Range<usize>>,
    desfazer: Vec<(String, Range<usize>)>,
    refazer: Vec<(String, Range<usize>)>,
    /// Máximo de caracteres (nome e descrição do grupo).
    limite: Option<usize>,
}

impl Edicao {
    pub(crate) fn com_limite(limite: usize) -> Self {
        Edicao {
            limite: Some(limite),
            ..Edicao::default()
        }
    }

    pub(crate) fn texto(&self) -> &str {
        &self.texto
    }

    pub(crate) fn selecao(&self) -> Range<usize> {
        self.selecao.clone()
    }

    pub(crate) fn invertida(&self) -> bool {
        self.invertida
    }

    pub(crate) fn cursor(&self) -> usize {
        if self.invertida {
            self.selecao.start
        } else {
            self.selecao.end
        }
    }

    pub(crate) fn selecionado(&self) -> &str {
        &self.texto[self.selecao.clone()]
    }

    /// Troca o conteúdo inteiro (rascunho, edição de mensagem), com o cursor no fim.
    pub(crate) fn definir(&mut self, texto: &str) {
        self.texto = texto.to_owned();
        self.selecao = self.texto.len()..self.texto.len();
        self.invertida = false;
        self.marcada = None;
        self.desfazer.clear();
        self.refazer.clear();
    }

    /// Substitui `faixa` (ou a composição, ou a seleção) por `novo`.
    pub(crate) fn substituir(&mut self, faixa: Option<Range<usize>>, novo: &str) {
        let faixa = faixa
            .or(self.marcada.clone())
            .unwrap_or(self.selecao.clone());
        let novo = self.cabe(&faixa, novo);
        self.guardar();
        self.texto.replace_range(faixa.clone(), novo);
        let fim = faixa.start + novo.len();
        self.selecao = fim..fim;
        self.invertida = false;
        self.marcada = None;
    }

    /// Substitui e marca o trecho novo como composição do IME.
    pub(crate) fn compor(
        &mut self,
        faixa: Option<Range<usize>>,
        novo: &str,
        selecao: Option<Range<usize>>,
    ) {
        let faixa = faixa
            .or(self.marcada.clone())
            .unwrap_or(self.selecao.clone());
        let novo = self.cabe(&faixa, novo);
        self.texto.replace_range(faixa.clone(), novo);
        self.marcada = (!novo.is_empty()).then(|| faixa.start..faixa.start + novo.len());
        self.selecao = selecao
            .map(|s| faixa.start + s.start.min(novo.len())..faixa.start + s.end.min(novo.len()))
            .unwrap_or(faixa.start + novo.len()..faixa.start + novo.len());
        self.invertida = false;
    }

    /// Parte de `novo` que cabe no limite quando substitui `faixa` (inteiro, sem limite).
    fn cabe<'a>(&self, faixa: &Range<usize>, novo: &'a str) -> &'a str {
        let Some(limite) = self.limite else {
            return novo;
        };
        let fica = self.texto.chars().count() - self.texto[faixa.clone()].chars().count();
        let livre = limite.saturating_sub(fica);
        // Corta em fronteira de grafema, contando caracteres como o WhatsApp.
        let mut usados = 0;
        for (i, g) in novo.grapheme_indices(true) {
            usados += g.chars().count();
            if usados > livre {
                return &novo[..i];
            }
        }
        novo
    }

    pub(crate) fn inserir(&mut self, novo: &str) {
        self.substituir(None, novo);
    }

    pub(crate) fn apagar_anterior(&mut self, palavra: bool) {
        if self.selecao.is_empty() {
            let alvo = if palavra {
                self.inicio_palavra(self.cursor())
            } else {
                self.anterior(self.cursor())
            };
            if alvo == self.cursor() {
                return;
            }
            self.selecionar_ate(alvo);
        }
        self.substituir(None, "");
    }

    pub(crate) fn apagar_seguinte(&mut self, palavra: bool) {
        if self.selecao.is_empty() {
            let alvo = if palavra {
                self.fim_palavra(self.cursor())
            } else {
                self.seguinte(self.cursor())
            };
            if alvo == self.cursor() {
                return;
            }
            self.selecionar_ate(alvo);
        }
        self.substituir(None, "");
    }

    pub(crate) fn mover_para(&mut self, pos: usize) {
        let pos = pos.min(self.texto.len());
        self.selecao = pos..pos;
        self.invertida = false;
    }

    /// Estende a seleção até `pos`, mantendo a âncora.
    pub(crate) fn selecionar_ate(&mut self, pos: usize) {
        let pos = pos.min(self.texto.len());
        if self.invertida {
            self.selecao.start = pos;
        } else {
            self.selecao.end = pos;
        }
        if self.selecao.end < self.selecao.start {
            self.invertida = !self.invertida;
            self.selecao = self.selecao.end..self.selecao.start;
        }
    }

    pub(crate) fn definir_selecao(&mut self, faixa: Range<usize>) {
        self.selecao = faixa.start.min(self.texto.len())..faixa.end.min(self.texto.len());
        self.invertida = false;
    }

    pub(crate) fn selecionar_tudo(&mut self) {
        self.selecao = 0..self.texto.len();
        self.invertida = false;
    }

    pub(crate) fn esquerda(&mut self, estender: bool, palavra: bool) {
        if !estender && !self.selecao.is_empty() {
            self.mover_para(self.selecao.start);
            return;
        }
        let alvo = if palavra {
            self.inicio_palavra(self.cursor())
        } else {
            self.anterior(self.cursor())
        };
        self.ir(alvo, estender);
    }

    pub(crate) fn direita(&mut self, estender: bool, palavra: bool) {
        if !estender && !self.selecao.is_empty() {
            self.mover_para(self.selecao.end);
            return;
        }
        let alvo = if palavra {
            self.fim_palavra(self.cursor())
        } else {
            self.seguinte(self.cursor())
        };
        self.ir(alvo, estender);
    }

    /// Início da linha lógica (após o `\n` anterior).
    pub(crate) fn inicio_linha(&mut self, estender: bool) {
        let alvo = self.texto[..self.cursor()].rfind('\n').map_or(0, |i| i + 1);
        self.ir(alvo, estender);
    }

    pub(crate) fn fim_linha(&mut self, estender: bool) {
        let c = self.cursor();
        let alvo = self.texto[c..]
            .find('\n')
            .map_or(self.texto.len(), |i| c + i);
        self.ir(alvo, estender);
    }

    pub(crate) fn ir(&mut self, pos: usize, estender: bool) {
        if estender {
            self.selecionar_ate(pos);
        } else {
            self.mover_para(pos);
        }
    }

    pub(crate) fn desfazer(&mut self) {
        if let Some((texto, selecao)) = self.desfazer.pop() {
            self.refazer.push((
                std::mem::replace(&mut self.texto, texto),
                self.selecao.clone(),
            ));
            self.selecao = selecao;
            self.invertida = false;
            self.marcada = None;
        }
    }

    pub(crate) fn refazer(&mut self) {
        if let Some((texto, selecao)) = self.refazer.pop() {
            self.desfazer.push((
                std::mem::replace(&mut self.texto, texto),
                self.selecao.clone(),
            ));
            self.selecao = selecao;
            self.invertida = false;
            self.marcada = None;
        }
    }

    /// Palavra sob `pos` (duplo clique).
    pub(crate) fn palavra_em(&self, pos: usize) -> Range<usize> {
        let mut inicio = 0;
        for (i, p) in self.texto.split_word_bound_indices() {
            if pos < i + p.len() || i + p.len() == self.texto.len() {
                inicio = i;
                return inicio..i + p.len();
            }
        }
        inicio..inicio
    }

    pub(crate) fn anterior(&self, pos: usize) -> usize {
        self.texto
            .grapheme_indices(true)
            .rev()
            .find_map(|(i, _)| (i < pos).then_some(i))
            .unwrap_or(0)
    }

    pub(crate) fn seguinte(&self, pos: usize) -> usize {
        self.texto
            .grapheme_indices(true)
            .find_map(|(i, _)| (i > pos).then_some(i))
            .unwrap_or(self.texto.len())
    }

    fn inicio_palavra(&self, pos: usize) -> usize {
        let mut alvo = 0;
        for (i, p) in self.texto.split_word_bound_indices() {
            if i >= pos {
                break;
            }
            if p.chars().any(char::is_alphanumeric) {
                alvo = i;
            }
        }
        alvo
    }

    fn fim_palavra(&self, pos: usize) -> usize {
        for (i, p) in self.texto.split_word_bound_indices() {
            let fim = i + p.len();
            if fim > pos && p.chars().any(char::is_alphanumeric) {
                return fim;
            }
        }
        self.texto.len()
    }

    fn guardar(&mut self) {
        self.desfazer
            .push((self.texto.clone(), self.selecao.clone()));
        if self.desfazer.len() > 200 {
            self.desfazer.remove(0);
        }
        self.refazer.clear();
    }

    /// Converte offset UTF-16 (o que o IME do sistema usa) em UTF-8.
    pub(crate) fn de_utf16(&self, alvo: usize) -> usize {
        let (mut u8, mut u16) = (0, 0);
        for ch in self.texto.chars() {
            if u16 >= alvo {
                break;
            }
            u16 += ch.len_utf16();
            u8 += ch.len_utf8();
        }
        u8
    }

    pub(crate) fn para_utf16(&self, alvo: usize) -> usize {
        let (mut u8, mut u16) = (0, 0);
        for ch in self.texto.chars() {
            if u8 >= alvo {
                break;
            }
            u8 += ch.len_utf8();
            u16 += ch.len_utf16();
        }
        u16
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn limite_corta_o_que_passa_e_a_composicao_tambem() {
        let mut e = Edicao::com_limite(5);
        e.inserir("Famí");
        e.inserir("lia Lima");
        assert_eq!(e.texto(), "Famíl");
        assert_eq!(e.cursor(), "Famíl".len());
        // Trocar a seleção libera espaço.
        e.definir_selecao(0..e.texto().len());
        e.inserir("Teste 123");
        assert_eq!(e.texto(), "Teste");
        e.definir("");
        e.compor(None, "abcdefg", None);
        assert_eq!(e.texto(), "abcde");
        // Sem limite, nada muda.
        let mut livre = Edicao::default();
        livre.inserir("abcdefg");
        assert_eq!(livre.texto(), "abcdefg");
    }

    fn com(texto: &str) -> Edicao {
        let mut e = Edicao::default();
        e.definir(texto);
        e
    }

    #[test]
    fn inserir_e_apagar_grafema_composto() {
        let mut e = com("oi 👍🏽");
        e.apagar_anterior(false);
        assert_eq!(e.texto(), "oi ");
        e.inserir("ç");
        assert_eq!(e.texto(), "oi ç");
        assert_eq!(e.cursor(), "oi ç".len());
    }

    #[test]
    fn apagar_palavra_anterior() {
        let mut e = com("bom dia mundo");
        e.apagar_anterior(true);
        assert_eq!(e.texto(), "bom dia ");
    }

    #[test]
    fn selecao_inverte_ao_passar_da_ancora() {
        let mut e = com("abcdef");
        e.mover_para(3);
        e.selecionar_ate(5);
        assert_eq!(e.selecionado(), "de");
        e.selecionar_ate(1);
        assert_eq!(e.selecionado(), "bc");
        assert!(e.invertida());
    }

    #[test]
    fn desfazer_e_refazer() {
        let mut e = com("");
        e.inserir("a");
        e.inserir("b");
        e.desfazer();
        assert_eq!(e.texto(), "a");
        e.refazer();
        assert_eq!(e.texto(), "ab");
    }

    #[test]
    fn inicio_e_fim_da_linha_logica() {
        let mut e = com("linha um\nlinha dois");
        e.mover_para(12);
        e.inicio_linha(false);
        assert_eq!(e.cursor(), 9);
        e.fim_linha(true);
        assert_eq!(e.selecionado(), "linha dois");
    }

    #[test]
    fn composicao_do_ime_vira_texto_ao_confirmar() {
        let mut e = com("a");
        e.compor(None, "´", None);
        assert_eq!(e.marcada, Some(1..3));
        e.substituir(None, "é");
        assert_eq!(e.texto(), "aé");
        assert_eq!(e.marcada, None);
    }

    #[test]
    fn utf16_ida_e_volta() {
        let e = com("a😀b");
        assert_eq!(e.para_utf16(5), 3);
        assert_eq!(e.de_utf16(3), 5);
    }

    #[test]
    fn palavra_sob_o_cursor() {
        let e = com("olá mundo");
        assert_eq!(&e.texto()[e.palavra_em(6)], "mundo");
    }
}
