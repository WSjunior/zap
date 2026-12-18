//! O endereço da API de uma conta no Windows, onde não há socket Unix: o serviço atende numa
//! porta de `127.0.0.1` escolhida pelo sistema e grava no arquivo da conta a porta e uma chave
//! nova a cada subida. Quem conecta manda primeiro a linha `ZAP <chave>`; a conexão sem ela é
//! fechada. O arquivo fica na pasta da conta, que só o usuário lê, e faz o papel da permissão
//! 0600 do socket.

use thiserror::Error;

/// O começo da primeira linha de cada conexão.
const PREFIXO: &str = "ZAP ";

/// Maior primeira linha aceita, com o `\n`.
pub const LIMITE_PREAMBULO: usize = 128;

/// A porta e a chave do serviço de uma conta.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endereco {
    /// A porta em `127.0.0.1`.
    pub porta: u16,
    /// A chave que abre a conexão: só letras e números.
    pub chave: String,
}

/// O arquivo de endereço com outro formato.
#[derive(Debug, Error, PartialEq, Eq)]
#[error("arquivo de endereço inválido")]
pub struct EnderecoInvalido;

impl Endereco {
    /// Lê o arquivo: a porta na primeira linha e a chave na segunda.
    ///
    /// # Errors
    ///
    /// [`EnderecoInvalido`] sem as duas linhas, com porta que não é número ou zero, ou com chave
    /// vazia ou com caractere fora de letras e números.
    pub fn ler(texto: &str) -> Result<Self, EnderecoInvalido> {
        let mut linhas = texto.lines();
        let porta = linhas
            .next()
            .and_then(|linha| linha.trim().parse::<u16>().ok())
            .filter(|porta| *porta != 0)
            .ok_or(EnderecoInvalido)?;
        let chave = linhas.next().map(str::trim).unwrap_or_default();
        if !chave_valida(chave) {
            return Err(EnderecoInvalido);
        }
        Ok(Self {
            porta,
            chave: chave.to_owned(),
        })
    }

    /// O conteúdo do arquivo.
    pub fn texto(&self) -> String {
        format!("{}\n{}\n", self.porta, self.chave)
    }

    /// A primeira linha que o cliente manda, com o `\n`.
    pub fn preambulo(&self) -> String {
        format!("{PREFIXO}{}\n", self.chave)
    }

    /// Se a primeira linha recebida, sem o `\n`, abre a conexão. A comparação percorre a linha
    /// inteira, sem sair na primeira diferença.
    pub fn aceita(&self, linha: &[u8]) -> bool {
        let esperada = format!("{PREFIXO}{}", self.chave);
        let esperada = esperada.as_bytes();
        if linha.len() != esperada.len() {
            return false;
        }
        linha
            .iter()
            .zip(esperada)
            .fold(0u8, |diferenca, (a, b)| diferenca | (a ^ b))
            == 0
    }
}

/// A chave em texto: os bytes em hexadecimal.
pub fn chave_de(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn chave_valida(chave: &str) -> bool {
    !chave.is_empty()
        && chave.len() + PREFIXO.len() < LIMITE_PREAMBULO
        && chave.bytes().all(|b| b.is_ascii_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn endereco() -> Endereco {
        Endereco {
            porta: 51234,
            chave: chave_de(&[0xab, 0x01, 0xff]),
        }
    }

    #[test]
    fn o_arquivo_gravado_volta_igual_na_leitura() {
        let e = endereco();
        assert_eq!(e.chave, "ab01ff");
        assert_eq!(Endereco::ler(&e.texto()), Ok(e));
        assert_eq!(
            Endereco::ler("51234\r\nab01ff\r\n").map(|e| e.porta),
            Ok(51234),
            "aceita o fim de linha do Windows"
        );
    }

    #[test]
    fn arquivo_sem_porta_ou_sem_chave_valida_e_recusado() {
        for texto in [
            "",
            "51234",
            "0\nab",
            "porta\nab",
            "51234\n",
            "51234\na b",
            "70000\nab",
        ] {
            assert_eq!(Endereco::ler(texto), Err(EnderecoInvalido), "{texto:?}");
        }
        let longa = format!("1\n{}", "a".repeat(LIMITE_PREAMBULO));
        assert_eq!(Endereco::ler(&longa), Err(EnderecoInvalido));
    }

    #[test]
    fn so_a_linha_com_a_chave_certa_abre_a_conexao() {
        let e = endereco();
        let preambulo = e.preambulo();
        assert_eq!(preambulo, "ZAP ab01ff\n");
        assert!(e.aceita(preambulo.trim_end().as_bytes()));
        for linha in [
            "ZAP ab01fe",
            "ZAP ab01f",
            "ZAP ab01ff ",
            "GET / HTTP/1.1",
            "",
        ] {
            assert!(!e.aceita(linha.as_bytes()), "{linha:?}");
        }
    }
}
