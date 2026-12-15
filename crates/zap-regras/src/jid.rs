//! Leitura de JID, usada pelas regras que conferem identidade (agenda e Hermes). O tipo de JID
//! do motor fica no `zap-motor`; aqui só interessa saber se o texto é um JID e qual é a forma sem
//! dispositivo.

use std::fmt;

/// JID lido de um texto: usuário, agente, dispositivo e servidor.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Jid {
    pub(crate) usuario: String,
    pub(crate) agente: u8,
    pub(crate) dispositivo: u16,
    pub(crate) servidor: String,
}

impl Jid {
    /// Lê o texto como JID: sem `@`, o texto inteiro é o servidor; com `@`, o usuário pode trazer
    /// `.agente:dispositivo` ou `:dispositivo`. Devolve `None` quando o texto não é JID.
    pub(crate) fn ler(texto: &str) -> Option<Jid> {
        let partes: Vec<&str> = texto.split('@').collect();
        if partes.len() == 1 {
            return Some(Jid {
                servidor: texto.to_owned(),
                ..Jid::default()
            });
        }
        let mut jid = Jid {
            usuario: partes[0].to_owned(),
            servidor: partes[1].to_owned(),
            ..Jid::default()
        };
        if jid.usuario.contains('.') {
            let pontos: Vec<String> = jid.usuario.split('.').map(str::to_owned).collect();
            if pontos.len() != 2 {
                return None;
            }
            jid.usuario.clone_from(&pontos[0]);
            let dois_pontos: Vec<&str> = pontos[1].split(':').collect();
            if dois_pontos.len() > 2 {
                return None;
            }
            // Agente e dispositivo são truncados para `u8` e `u16`: o valor dá a volta, sem erro.
            jid.agente = inteiro(dois_pontos[0])? as u8;
            if dois_pontos.len() == 2 {
                jid.dispositivo = inteiro(dois_pontos[1])? as u16;
            }
        } else if jid.usuario.contains(':') {
            let dois_pontos: Vec<String> = jid.usuario.split(':').map(str::to_owned).collect();
            if dois_pontos.len() != 2 {
                return None;
            }
            jid.usuario.clone_from(&dois_pontos[0]);
            jid.dispositivo = inteiro(&dois_pontos[1])? as u16;
        }
        Some(jid)
    }

    /// Lê o texto e exige servidor.
    pub(crate) fn ler_com_servidor(texto: &str) -> Option<Jid> {
        Jid::ler(texto).filter(|jid| !jid.servidor.is_empty())
    }

    /// O mesmo JID sem agente e sem dispositivo.
    pub(crate) fn sem_dispositivo(&self) -> Jid {
        Jid {
            usuario: self.usuario.clone(),
            servidor: self.servidor.clone(),
            ..Jid::default()
        }
    }
}

impl fmt::Display for Jid {
    /// Escreve `usuario.agente:dispositivo@servidor`; sem agente, `usuario:dispositivo@servidor`;
    /// sem os dois, `usuario@servidor`; sem usuário, só o servidor; sem servidor, nada.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.servidor.is_empty() {
            Ok(())
        } else if self.agente > 0 {
            write!(
                f,
                "{}.{}:{}@{}",
                self.usuario, self.agente, self.dispositivo, self.servidor
            )
        } else if self.dispositivo > 0 {
            write!(f, "{}:{}@{}", self.usuario, self.dispositivo, self.servidor)
        } else if !self.usuario.is_empty() {
            write!(f, "{}@{}", self.usuario, self.servidor)
        } else {
            f.write_str(&self.servidor)
        }
    }
}

/// Inteiro decimal com sinal opcional.
fn inteiro(texto: &str) -> Option<i64> {
    texto.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_jid_com_agente_e_dispositivo_e_tira_o_dispositivo() {
        let jid = Jid::ler("5511.1:2@s.whatsapp.net").expect("JID válido");
        assert_eq!(jid.to_string(), "5511.1:2@s.whatsapp.net");
        assert_eq!(jid.sem_dispositivo().to_string(), "5511@s.whatsapp.net");
        let jid = Jid::ler("5511:3@s.whatsapp.net").expect("JID válido");
        assert_eq!(jid.dispositivo, 3);
        assert_eq!(jid.sem_dispositivo().to_string(), "5511@s.whatsapp.net");
    }

    #[test]
    fn texto_sem_arroba_vira_servidor_e_vazio_nao_tem_servidor() {
        assert_eq!(
            Jid::ler("sem-servidor").map(|j| j.servidor),
            Some("sem-servidor".to_owned())
        );
        assert!(Jid::ler_com_servidor("").is_none());
        assert!(Jid::ler("1.2.3@lid").is_none());
        assert!(Jid::ler("1:x@lid").is_none());
    }
}
