//! Perfil e privacidade da conta: ler e mudar. A foto da conta fica em `fotos` (5.3).

use zap_api::{Perfil, Privacidade};
use zap_motor_contrato::{CategoriaPrivacidade, ErroMotor};

use super::erro::invalido;
use super::{Acoes, ErroAcao};
use crate::gravador::Encerramento;

/// Maior nome de exibição aceito pelo WhatsApp, em caracteres.
const MAX_NOME_PROPRIO: usize = 25;

/// Maior recado aceito pelo WhatsApp, em caracteres.
const MAX_RECADO: usize = 139;

/// Valores de "todos, meus contatos, meus contatos exceto, ninguém".
const VALORES_CONTATOS: &[&str] = &["all", "contacts", "contact_blacklist", "none"];

impl Acoes {
    /// Logout no WhatsApp: o aparelho sai dos aparelhos conectados do número e a sessão
    /// encerra ([`Encerramento::Desconectada`]); o `zap serve` apaga só a sessão e volta a esperar
    /// a conexão, com o histórico e a chave no lugar. Depois do pedido a sessão não serve mais,
    /// mesmo que o WhatsApp não confirme.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Conflito`] sem conexão ou com outro logout em andamento (nada foi pedido e a
    /// sessão continua); [`ErroAcao::Motor`] quando o WhatsApp não confirma o logout ou não
    /// responde a tempo.
    pub async fn desconectar(&self) -> Result<(), ErroAcao> {
        if !self.gravador.comecar_saida() {
            return Err(ErroAcao::Conflito(
                "o logout desta conta já está em andamento".to_owned(),
            ));
        }
        match self.prazo(self.motor().sair()).await {
            Err(ErroAcao::Motor(ErroMotor::Desconectado)) => {
                self.gravador.soltar_saida();
                Err(ErroAcao::Conflito(
                    "a conta não está conectada ao WhatsApp; tente de novo quando conectar"
                        .to_owned(),
                ))
            }
            resultado => {
                self.gravador.encerrar(Encerramento::Desconectada);
                resultado.map_err(|erro| {
                    ErroAcao::Motor(ErroMotor::Motor(format!(
                        "o WhatsApp não confirmou o logout ({erro}); a sessão daqui saiu, confira \
                         os aparelhos conectados no celular"
                    )))
                })
            }
        }
    }

    /// O nome de exibição, o recado e a foto da conta; recado e foto vêm do WhatsApp, e a foto
    /// cai no histórico quando ele não informa.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::SemConexao`]; [`ErroAcao::Motor`] e [`ErroAcao::Prazo`] quando a consulta
    /// falha.
    pub async fn perfil(&self) -> Result<Perfil, ErroAcao> {
        let mut perfil = Perfil {
            jid: self.eu(),
            nome: self.motor().nome_proprio(),
            ..Perfil::default()
        };
        self.garantir_conexao().await?;
        let Some(eu) = self.motor().eu().map(|j| j.to_non_ad()) else {
            return Ok(perfil);
        };
        let usuarios = self
            .prazo(self.motor().buscar_usuarios(std::slice::from_ref(&eu)))
            .await?;
        // O WhatsApp pode responder com o endereço em outra forma (com aparelho, por exemplo).
        let info = match usuarios.iter().position(|u| u.jid.to_non_ad() == eu) {
            Some(i) => usuarios.into_iter().nth(i),
            None if usuarios.len() == 1 => usuarios.into_iter().next(),
            None => None,
        };
        if let Some(info) = info {
            perfil.recado = info.recado.unwrap_or_default();
            perfil.foto_id = info.foto_id.unwrap_or_default();
        }
        if perfil.foto_id.is_empty() {
            let j = perfil.jid.clone();
            if let Ok((foto, _)) = self.servico.banco().ler(move |h| h.foto_de(&j)).await {
                perfil.foto_id = foto;
            }
        }
        Ok(perfil)
    }

    /// Muda o nome de exibição e/ou o recado; `None` deixa o campo como está, e o recado vazio
    /// limpa.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] (`perfil inválido: ...`) sem campos, com nome vazio ou acima de 25
    /// caracteres ou recado acima de 139; [`ErroAcao::SemConexao`]; [`ErroAcao::Motor`] e
    /// [`ErroAcao::Prazo`] quando o pedido falha.
    pub async fn definir_perfil(
        &self,
        nome: Option<String>,
        recado: Option<String>,
    ) -> Result<(), ErroAcao> {
        let perfil_invalido = |motivo: String| invalido(format!("perfil inválido: {motivo}"));
        if nome.is_none() && recado.is_none() {
            return Err(perfil_invalido("informe o nome ou o recado".to_owned()));
        }
        let nome = nome.map(|n| n.trim().to_owned());
        if let Some(nome) = &nome {
            if nome.is_empty() {
                return Err(perfil_invalido("o nome não pode ficar vazio".to_owned()));
            }
            if nome.chars().count() > MAX_NOME_PROPRIO {
                return Err(perfil_invalido(format!(
                    "o nome aceita até {MAX_NOME_PROPRIO} caracteres"
                )));
            }
        }
        let recado = recado.map(|r| r.trim().to_owned());
        if recado
            .as_ref()
            .is_some_and(|r| r.chars().count() > MAX_RECADO)
        {
            return Err(perfil_invalido(format!(
                "o recado aceita até {MAX_RECADO} caracteres"
            )));
        }
        self.garantir_conexao().await?;
        if let Some(nome) = &nome {
            self.prazo(self.motor().definir_nome(nome)).await?;
        }
        if let Some(recado) = &recado {
            self.prazo(self.motor().definir_recado(recado)).await?;
        }
        Ok(())
    }

    /// As configurações de privacidade com os valores crus do WhatsApp.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::SemConexao`]; [`ErroAcao::Motor`] e [`ErroAcao::Prazo`] quando a consulta
    /// falha.
    pub async fn privacidade(&self) -> Result<Privacidade, ErroAcao> {
        self.garantir_conexao().await?;
        let configuracoes = self.prazo(self.motor().buscar_privacidade()).await?;
        let mut p = Privacidade::default();
        for c in configuracoes {
            let campo = match c.categoria {
                CategoriaPrivacidade::VistoPorUltimo => &mut p.visto_por_ultimo,
                CategoriaPrivacidade::Online => &mut p.online,
                CategoriaPrivacidade::Foto => &mut p.foto,
                CategoriaPrivacidade::Recado => &mut p.recado,
                CategoriaPrivacidade::ConfirmacaoLeitura => &mut p.confirmacao_leitura,
                CategoriaPrivacidade::AdicionarEmGrupos => &mut p.grupos,
                CategoriaPrivacidade::Outra(_) => continue,
            };
            *campo = c.valor;
        }
        Ok(p)
    }

    /// Muda uma configuração de privacidade pelo nome da interface.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] (`privacidade inválida: ...`) com configuração desconhecida ou
    /// valor que ela não aceita; [`ErroAcao::SemConexao`]; [`ErroAcao::Motor`] e
    /// [`ErroAcao::Prazo`] quando o pedido falha.
    pub async fn definir_privacidade(&self, nome: &str, valor: &str) -> Result<(), ErroAcao> {
        let privacidade_invalida =
            |motivo: String| invalido(format!("privacidade inválida: {motivo}"));
        let (categoria, valores): (CategoriaPrivacidade, &[&str]) = match nome {
            "vistoPorUltimo" => (CategoriaPrivacidade::VistoPorUltimo, VALORES_CONTATOS),
            "online" => (CategoriaPrivacidade::Online, &["all", "match_last_seen"]),
            "foto" => (CategoriaPrivacidade::Foto, VALORES_CONTATOS),
            "recado" => (CategoriaPrivacidade::Recado, VALORES_CONTATOS),
            "confirmacaoLeitura" => (CategoriaPrivacidade::ConfirmacaoLeitura, &["all", "none"]),
            "grupos" => (CategoriaPrivacidade::AdicionarEmGrupos, VALORES_CONTATOS),
            _ => {
                return Err(privacidade_invalida(format!(
                    "configuração desconhecida {nome:?}"
                )));
            }
        };
        if !valores.contains(&valor) {
            return Err(privacidade_invalida(format!(
                "{valor:?} não vale para {nome}"
            )));
        }
        self.garantir_conexao().await?;
        self.prazo(self.motor().definir_privacidade(&categoria, valor))
            .await
    }
}
