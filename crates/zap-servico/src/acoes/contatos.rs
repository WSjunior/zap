//! Cartão de contato.

use wacore_binary::Jid;
use waproto::whatsapp as wa;

use zap_api::MensagemUI;
use zap_historico::Mensagem;

use super::erro::{em_parte, invalido};
use super::{Acoes, ErroAcao, PRAZO_ENVIO, parse_jid};

impl Acoes {
    /// Manda um cartão de contato por pessoa escolhida (contatos com WhatsApp, pelo telefone) e
    /// devolve as mensagens gravadas; a primeira falha para os envios seguintes.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] sem contatos, com JID inválido ou sem telefone;
    /// [`ErroAcao::SemConexao`]; [`ErroAcao::Prazo`] e [`ErroAcao::Motor`] quando o envio pode
    /// ter saído; [`ErroAcao::EnvioIncerto`] com qualquer falha depois do primeiro cartão
    /// enviado.
    pub async fn enviar_contatos(
        &self,
        conversa: &str,
        contatos: &[String],
    ) -> Result<Vec<MensagemUI>, ErroAcao> {
        let jid = parse_jid(conversa)?;
        if contatos.is_empty() {
            return Err(invalido("escolha pelo menos um contato"));
        }
        let pessoas = contatos
            .iter()
            .map(|c| {
                parse_jid(c)
                    .ok()
                    .filter(wacore_binary::Jid::is_pn)
                    .map(|j| j.to_non_ad())
                    .ok_or_else(|| invalido(format!("contato sem número de WhatsApp: {c}")))
            })
            .collect::<Result<Vec<_>, _>>()?;
        self.garantir_conexao().await?;
        let total = pessoas.len();
        let mut enviadas = Vec::with_capacity(total);
        for pessoa in pessoas {
            let enviada = self
                .enviar_cartao(&jid, &pessoa)
                .await
                .map_err(|erro| em_parte(erro, enviadas.len(), total))?;
            enviadas.push(enviada);
        }
        Ok(enviadas)
    }

    /// Manda o cartão de `pessoa` a `jid` e grava a mensagem enviada.
    async fn enviar_cartao(&self, jid: &Jid, pessoa: &Jid) -> Result<MensagemUI, ErroAcao> {
        let telefone = pessoa.user.to_string();
        let p = pessoa.to_string();
        let nome = self.servico.banco().ler(move |h| Ok(h.nome_de(&p))).await?;
        let nome = if nome.is_empty() || nome == format!("+{telefone}") {
            formatar_telefone(&telefone)
        } else {
            nome
        };
        let mut cartao = wa::message::ContactMessage::default();
        cartao.display_name = Some(nome.clone());
        cartao.vcard = Some(vcard(&nome, &telefone));
        let mut mensagem = wa::Message::default();
        mensagem.contact_message = waproto::protobuf::MessageField::some(cartao);
        let resultado = self.enviar_nova(jid.clone(), mensagem, PRAZO_ENVIO).await?;
        let gravar = Mensagem {
            conversa: jid.to_non_ad().to_string(),
            id: resultado.id.clone(),
            remetente: self.eu(),
            de_mim: true,
            em: self.agora(),
            tipo: "contato".to_owned(),
            texto: nome,
            estado: "enviada".to_owned(),
            ..Mensagem::default()
        };
        Ok(self.registrar_enviada(gravar, &resultado.mensagem).await)
    }
}

/// O número como o WhatsApp mostra (`+55 62 99999-0000`; fora do Brasil, `+` e os dígitos).
/// Celular brasileiro é `55`, o DDD de 2 dígitos, 4 ou 5 dígitos e mais 4.
pub(crate) fn formatar_telefone(numero: &str) -> String {
    let celular_br = numero.starts_with("55")
        && (12..=13).contains(&numero.len())
        && numero.bytes().all(|b| b.is_ascii_digit());
    if celular_br {
        let fim = numero.len() - 4;
        format!(
            "+55 {} {}-{}",
            &numero[2..4],
            &numero[4..fim],
            &numero[fim..]
        )
    } else {
        format!("+{numero}")
    }
}

/// O cartão como o WhatsApp monta: o `waid` liga o telefone à conta do WhatsApp.
pub(crate) fn vcard(nome: &str, numero: &str) -> String {
    let limpo = nome.replace(['\n', '\r'], " ").replace(';', ",");
    format!(
        "BEGIN:VCARD\nVERSION:3.0\nN:;{limpo};;;\nFN:{limpo}\nTEL;type=CELL;type=VOICE;waid={numero}:{}\nEND:VCARD",
        formatar_telefone(numero)
    )
}
