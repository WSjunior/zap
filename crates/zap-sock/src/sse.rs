//! Leitura do fluxo SSE sem I/O: recebe as linhas e devolve cada bloco `event:` + `data:`
//! fechado pela linha vazia.

/// Evento SSE ainda sem tipo: o nome da linha `event:` e o texto das linhas `data:`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Bloco {
    pub(crate) nome: String,
    pub(crate) dados: String,
}

/// Junta as linhas de um bloco até a linha vazia que o fecha.
#[derive(Debug, Default)]
pub(crate) struct LeitorSse {
    atual: Bloco,
}

impl LeitorSse {
    /// Recebe uma linha, com ou sem o `\n` e o `\r` do fim; devolve o bloco quando a linha
    /// vazia o fecha.
    ///
    /// Comentário (`: conectado`, `: ping`) e campo desconhecido não mudam nada; bloco sem
    /// nome e sem dados não sai. Várias linhas `data:` se juntam com `\n`, e o espaço logo
    /// depois de `data:` sai.
    pub(crate) fn linha(&mut self, linha: &str) -> Option<Bloco> {
        let linha = linha.strip_suffix('\n').unwrap_or(linha);
        let linha = linha.strip_suffix('\r').unwrap_or(linha);
        if linha.is_empty() {
            let bloco = std::mem::take(&mut self.atual);
            if bloco.nome.is_empty() && bloco.dados.is_empty() {
                return None;
            }
            return Some(bloco);
        }
        if let Some(nome) = linha.strip_prefix("event:") {
            nome.trim().clone_into(&mut self.atual.nome);
        } else if let Some(dados) = linha.strip_prefix("data:") {
            if !self.atual.dados.is_empty() {
                self.atual.dados.push('\n');
            }
            self.atual
                .dados
                .push_str(dados.strip_prefix(' ').unwrap_or(dados));
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ler(texto: &str) -> Vec<Bloco> {
        let mut leitor = LeitorSse::default();
        texto
            .split_inclusive('\n')
            .filter_map(|l| leitor.linha(l))
            .collect()
    }

    fn bloco(nome: &str, dados: &str) -> Bloco {
        Bloco {
            nome: nome.to_owned(),
            dados: dados.to_owned(),
        }
    }

    #[test]
    fn le_eventos_e_ignora_comentarios() {
        let fluxo = ": conectado\n\nevent: abrir\ndata: {\"jid\":\"g@g.us\"}\n\n: ping\n\nevent: recarregar\ndata: {}\n\n";
        assert_eq!(
            ler(fluxo),
            vec![
                bloco("abrir", r#"{"jid":"g@g.us"}"#),
                bloco("recarregar", "{}")
            ]
        );
    }

    #[test]
    fn junta_varias_linhas_de_dados_e_aceita_crlf() {
        let fluxo = "event:conversa\r\ndata:a\r\ndata:  b\r\n\r\n";
        assert_eq!(ler(fluxo), vec![bloco("conversa", "a\n b")]);
    }

    #[test]
    fn bloco_so_com_nome_sai_com_dados_vazios() {
        assert_eq!(ler("event: automacao\n\n\n"), vec![bloco("automacao", "")]);
    }

    #[test]
    fn bloco_sem_linha_vazia_no_fim_nao_sai() {
        assert_eq!(ler("event: abrir\ndata: {}\n"), vec![]);
    }
}
