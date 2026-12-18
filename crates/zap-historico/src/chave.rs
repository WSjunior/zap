//! Chave do SQLCipher: 32 bytes, entregues ao `PRAGMA key` como chave bruta em hexa.

use std::fmt;
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use thiserror::Error;

use crate::abertura::{em_claro, pasta_de, sincronizar_pasta};
use crate::erro::ErroHistorico;

/// Tamanho da chave em bytes.
pub const TAMANHO_CHAVE: usize = 32;

/// Chave bruta do histórico. O `Debug` não mostra o valor.
#[derive(Clone, PartialEq, Eq)]
pub struct Chave([u8; TAMANHO_CHAVE]);

/// Texto que não é uma chave em hexa.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("chave do histórico inválida: esperados {} dígitos hexadecimais", TAMANHO_CHAVE * 2)]
pub struct ErroChave;

impl Chave {
    /// Chave a partir dos 32 bytes.
    pub const fn de_bytes(bytes: [u8; TAMANHO_CHAVE]) -> Self {
        Self(bytes)
    }

    /// Chave a partir de 64 dígitos hexadecimais (maiúsculos ou minúsculos), com espaços em volta
    /// ignorados.
    ///
    /// # Errors
    ///
    /// [`ErroChave`] quando o texto não tem 64 dígitos hexadecimais.
    pub fn de_hex(texto: &str) -> Result<Self, ErroChave> {
        let texto = texto.trim().as_bytes();
        if texto.len() != TAMANHO_CHAVE * 2 {
            return Err(ErroChave);
        }
        let mut bytes = [0u8; TAMANHO_CHAVE];
        let (pares, _) = texto.as_chunks::<2>();
        for (byte, [alto, baixo]) in bytes.iter_mut().zip(pares) {
            *byte = (digito(*alto)? << 4) | digito(*baixo)?;
        }
        Ok(Self(bytes))
    }

    /// Os 32 bytes, para a sessão do motor, que recebe a mesma chave.
    pub const fn bytes(&self) -> &[u8; TAMANHO_CHAVE] {
        &self.0
    }

    /// Os 64 dígitos hexadecimais minúsculos.
    pub fn hex(&self) -> String {
        const DIGITOS: &[u8; 16] = b"0123456789abcdef";
        let mut texto = String::with_capacity(TAMANHO_CHAVE * 2);
        for byte in self.0 {
            texto.push(char::from(DIGITOS[usize::from(byte >> 4)]));
            texto.push(char::from(DIGITOS[usize::from(byte & 0x0f)]));
        }
        texto
    }

    /// Lê a chave guardada em `caminho` ou, quando o arquivo não existe, gera uma nova e a grava.
    /// É a função que o `serve` usa para obter a chave de uma conta, com `banco` apontando para o
    /// `historico.db` dela.
    ///
    /// Como no ZapFast, a chave nunca é gerada de novo para um banco que já foi cifrado: com o
    /// arquivo da chave ausente e o `banco` existente, não vazio e fora do formato em claro, a
    /// chave sumiu, e uma nova deixaria o histórico ilegível.
    ///
    /// A chave nova sai do `getrandom` e vai para o arquivo em 64 dígitos hexadecimais, com 0600,
    /// numa pasta 0700. A gravação é atômica: o texto vai para um arquivo temporário ao lado, que
    /// ganha o nome final por `hard_link` (que não sobrescreve). Se outro processo criou a chave
    /// no meio do caminho, vale a dele.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::ChaveAusente`] quando a chave sumiu e o banco cifrado ficou,
    /// [`ErroHistorico::ChaveExposta`] quando o arquivo dá acesso a grupo ou a outros,
    /// [`ErroHistorico::ChaveInvalida`] quando o conteúdo não é uma chave (o conteúdo não vai para
    /// o erro), [`ErroHistorico::Aleatoriedade`] sem fonte de aleatoriedade e
    /// [`ErroHistorico::Io`] nas falhas de arquivo.
    pub fn carregar_ou_criar(caminho: &Path, banco: &Path) -> Result<Self, ErroHistorico> {
        match Self::carregar(caminho) {
            Err(ErroHistorico::Io(erro)) if erro.kind() == io::ErrorKind::NotFound => {}
            lida => return lida,
        }
        if banco_cifrado(banco)? {
            return Err(ErroHistorico::ChaveAusente {
                chave: caminho.to_path_buf(),
                banco: banco.to_path_buf(),
            });
        }
        let mut bytes = [0u8; TAMANHO_CHAVE];
        getrandom::fill(&mut bytes).map_err(ErroHistorico::Aleatoriedade)?;
        let chave = Self(bytes);
        let pasta = pasta_de(caminho);
        let mut criar = DirBuilder::new();
        criar.recursive(true);
        #[cfg(unix)]
        criar.mode(0o700);
        criar.create(&pasta)?;
        #[cfg(unix)]
        fs::set_permissions(&pasta, fs::Permissions::from_mode(0o700))?;
        let temporario = temporario_de(caminho);
        let gravada = gravar_privado(&temporario, &chave).and_then(|()| {
            match fs::hard_link(&temporario, caminho) {
                Ok(()) => Ok(true),
                Err(erro) if erro.kind() == io::ErrorKind::AlreadyExists => Ok(false),
                Err(erro) => Err(erro),
            }
        });
        let removido = fs::remove_file(&temporario);
        if !gravada? {
            return Self::carregar(caminho);
        }
        removido?;
        sincronizar_pasta(&pasta)?;
        Ok(chave)
    }

    /// Lê a chave de um arquivo que só o dono acessa.
    fn carregar(caminho: &Path) -> Result<Self, ErroHistorico> {
        let metadados = fs::metadata(caminho)?;
        // No Windows o arquivo fica na pasta do usuário, que só ele abre.
        #[cfg(unix)]
        let modo = metadados.mode() & 0o777;
        #[cfg(windows)]
        let modo = if metadados.is_file() { 0o600 } else { 0 };
        if modo & 0o077 != 0 {
            return Err(ErroHistorico::ChaveExposta {
                caminho: caminho.to_path_buf(),
                modo,
            });
        }
        let texto = fs::read_to_string(caminho).map_err(|erro| match erro.kind() {
            io::ErrorKind::InvalidData => ErroHistorico::ChaveInvalida(caminho.to_path_buf()),
            _ => ErroHistorico::Io(erro),
        })?;
        Self::de_hex(&texto)
            .map_err(|ErroChave| ErroHistorico::ChaveInvalida(caminho.to_path_buf()))
    }

    /// A instrução que entrega a chave ao SQLCipher, a primeira de cada conexão.
    pub(crate) fn pragma(&self) -> String {
        format!("PRAGMA key = \"x'{}'\";", self.hex())
    }
}

impl fmt::Debug for Chave {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Chave(..)")
    }
}

/// O banco existe, tem conteúdo e não é um SQLite em claro: foi cifrado com alguma chave.
fn banco_cifrado(banco: &Path) -> io::Result<bool> {
    match fs::metadata(banco) {
        Ok(metadados) if metadados.len() > 0 => Ok(!em_claro(banco)?),
        Ok(_) => Ok(false),
        Err(erro) if erro.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(erro) => Err(erro),
    }
}

/// O temporário da gravação, ao lado do arquivo final e próprio deste processo.
fn temporario_de(caminho: &Path) -> PathBuf {
    let mut nome = caminho.file_name().unwrap_or_default().to_os_string();
    nome.push(format!(".{}.tmp", std::process::id()));
    caminho.with_file_name(nome)
}

/// Grava a chave em hexa num arquivo novo com 0600, já no disco ao voltar. Um temporário velho
/// do mesmo processo (queda anterior com o mesmo PID) é descartado.
fn gravar_privado(caminho: &Path, chave: &Chave) -> io::Result<()> {
    match fs::remove_file(caminho) {
        Err(erro) if erro.kind() != io::ErrorKind::NotFound => return Err(erro),
        _ => {}
    }
    let mut opcoes = OpenOptions::new();
    opcoes.write(true).create_new(true);
    #[cfg(unix)]
    opcoes.mode(0o600);
    let mut arquivo = opcoes.open(caminho)?;
    writeln!(arquivo, "{}", chave.hex())?;
    arquivo.sync_all()
}

fn digito(c: u8) -> Result<u8, ErroChave> {
    match c {
        b'0'..=b'9' => Ok(c - b'0'),
        b'a'..=b'f' => Ok(c - b'a' + 10),
        b'A'..=b'F' => Ok(c - b'A' + 10),
        _ => Err(ErroChave),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_vai_e_volta_sem_mostrar_a_chave_no_debug() {
        let chave = Chave::de_bytes([0xab; TAMANHO_CHAVE]);
        assert_eq!(chave.hex(), "ab".repeat(TAMANHO_CHAVE));
        assert_eq!(
            Chave::de_hex(&"AB".repeat(TAMANHO_CHAVE)),
            Ok(chave.clone())
        );
        assert_eq!(format!("{chave:?}"), "Chave(..)");
        assert_eq!(Chave::de_hex("abc"), Err(ErroChave));
        assert_eq!(Chave::de_hex(&"zz".repeat(TAMANHO_CHAVE)), Err(ErroChave));
    }
}
