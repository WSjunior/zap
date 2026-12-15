//! Grupos, canais e o que se atualiza ao conectar.

use wacore_binary::Jid;

use zap_api::Evento;
use zap_historico::{Conversa, Grupo};
use zap_motor_contrato::{AcaoGrupo, InfoGrupo, MembroNotificado, MudancaGrupo};

use crate::erro::ErroServico;
use crate::gravador::Gravador;

impl Gravador {
    /// Sessão pronta: avisa a página e, fora do laço de eventos, atualiza grupos, canais e os
    /// números dos `@lid`, junta as conversas diretas pelo `@lid` com as do telefone e roda a
    /// ressincronização versionada. Os contatos da agenda chegam um a um pelo
    /// [`zap_motor_contrato::EventoMotor::Contato`].
    pub(super) fn conectado(&self) {
        log::info!("conectado ao WhatsApp");
        self.publicar(Evento::Automacao);
        let gravador = self.clone();
        self.soltar(async move { gravador.atualizar_grupos().await });
        let gravador = self.clone();
        self.soltar(async move { gravador.atualizar_canais().await });
        let gravador = self.clone();
        self.soltar(async move {
            gravador.completar_numeros().await;
            gravador.unificar_conversas_lid().await;
        });
        let gravador = self.clone();
        self.soltar(async move {
            if let Err(erro) = gravador.ressincronizar().await {
                log::warn!(
                    "ressincronização do estado das conversas falhou (tenta de novo na próxima \
                     subida): {erro}"
                );
            }
            gravador.retomar_adiados();
        });
    }

    /// Mudança num grupo, inclusive a entrada da conta nele.
    pub(super) async fn tratar_grupo(&self, mudanca: MudancaGrupo) {
        if let Err(erro) = self.aplicar_grupo(&mudanca).await {
            log::warn!(
                "erro ao gravar a mudança do grupo {}: {erro}",
                mudanca.grupo
            );
        }
        // Só admins, admin promovido, grupo ligado à comunidade: busca o grupo inteiro de novo.
        let gravador = self.clone();
        let grupo = mudanca.grupo;
        self.soltar(async move { gravador.atualizar_grupo(&grupo).await });
    }

    async fn aplicar_grupo(&self, mudanca: &MudancaGrupo) -> Result<(), ErroServico> {
        let jid = mudanca.grupo.to_non_ad().to_string();
        let banco = self.servico().banco();
        let j = jid.clone();
        match &mudanca.acao {
            AcaoGrupo::Nome(nome) => {
                let conversa = Conversa {
                    jid: j,
                    nome: nome.clone(),
                    tipo: "grupo".to_owned(),
                    numero: String::new(),
                };
                banco.usar(move |h| h.salvar_conversa(&conversa)).await?;
            }
            AcaoGrupo::Temporizador(segundos) => {
                let segundos = *segundos;
                banco
                    .usar(move |h| h.definir_temporarias(&j, segundos))
                    .await?;
                self.servico().publicar_conversa(&jid);
            }
            // Removido do grupo (ou saí por outro aparelho): a conversa fica, sem poder enviar.
            AcaoGrupo::Sairam(membros) if self.algum_sou_eu(membros) => {
                banco.usar(move |h| h.definir_saiu(&j, true)).await?;
                self.servico().publicar_conversa(&jid);
            }
            AcaoGrupo::Entraram(membros) if self.algum_sou_eu(membros) => {
                banco.usar(move |h| h.definir_saiu(&j, false)).await?;
                self.servico().publicar_conversa(&jid);
            }
            AcaoGrupo::Criado => {
                banco.usar(move |h| h.definir_saiu(&j, false)).await?;
                self.servico().publicar_conversa(&jid);
            }
            _ => {}
        }
        Ok(())
    }

    /// Se a conta está entre os membros, pelo telefone ou pelo `@lid`.
    fn algum_sou_eu(&self, membros: &[MembroNotificado]) -> bool {
        let motor = self.servico().motor();
        let (eu, meu_lid) = (motor.eu(), motor.meu_lid());
        membros.iter().any(|membro| {
            std::iter::once(&membro.jid)
                .chain(membro.telefone.as_ref())
                .any(|jid| e_da_conta(jid, eu.as_ref(), meu_lid.as_ref()))
        })
    }

    /// Busca de novo os dados do grupo depois de uma mudança.
    async fn atualizar_grupo(&self, grupo: &Jid) {
        let motor = self.servico().motor();
        let info = match motor.buscar_grupo(grupo).await {
            Ok(info) => info,
            Err(erro) => {
                log::warn!("erro ao atualizar grupo {grupo}: {erro}");
                return;
            }
        };
        let gravado = grupo_para_banco(&info, motor.eu().as_ref(), motor.meu_lid().as_ref());
        if let Err(erro) = self
            .servico()
            .banco()
            .usar(move |h| h.salvar_grupo(&gravado))
            .await
        {
            log::warn!("erro ao gravar grupo {grupo}: {erro}");
            return;
        }
        self.servico()
            .publicar_conversa(&grupo.to_non_ad().to_string());
    }

    /// Nome, comunidade e permissões de todos os grupos em que a conta está.
    async fn atualizar_grupos(&self) {
        let motor = self.servico().motor();
        let grupos = match motor.listar_grupos().await {
            Ok(grupos) => grupos,
            Err(erro) => {
                log::warn!("erro ao listar grupos: {erro}");
                return;
            }
        };
        let (eu, meu_lid) = (motor.eu(), motor.meu_lid());
        let gravados: Vec<Grupo> = grupos
            .iter()
            .map(|g| grupo_para_banco(g, eu.as_ref(), meu_lid.as_ref()))
            .collect();
        let quantos = gravados.len();
        let resultado = self
            .servico()
            .banco()
            .usar(move |h| {
                for grupo in &gravados {
                    if let Err(erro) = h.salvar_grupo(grupo) {
                        log::warn!("erro ao gravar grupo {}: {erro}", grupo.jid);
                    }
                }
                // Saídas e voltas que aconteceram com o serviço desligado. Lista vazia é suspeita
                // (marcaria todos os grupos como saídos): fica para a próxima conexão.
                if gravados.is_empty() {
                    return Ok(());
                }
                let participando: Vec<String> = gravados.into_iter().map(|g| g.jid).collect();
                h.conciliar_grupos(&participando)
            })
            .await;
        match resultado {
            Ok(()) => log::info!("grupos atualizados: {quantos}"),
            Err(erro) => log::warn!("erro ao conciliar grupos: {erro}"),
        }
    }

    /// Nome dos canais seguidos.
    async fn atualizar_canais(&self) {
        let canais = match self.servico().motor().listar_canais().await {
            Ok(canais) => canais,
            Err(erro) => {
                log::warn!("erro ao listar canais: {erro}");
                return;
            }
        };
        let conversas: Vec<Conversa> = canais
            .into_iter()
            .map(|canal| Conversa {
                jid: canal.jid.to_non_ad().to_string(),
                nome: canal.nome,
                ..Conversa::default()
            })
            .collect();
        let resultado = self
            .servico()
            .banco()
            .usar(move |h| {
                for conversa in &conversas {
                    h.salvar_conversa(conversa)?;
                }
                Ok(())
            })
            .await;
        if let Err(erro) = resultado {
            log::warn!("erro ao gravar canal: {erro}");
        }
    }

    /// Preenche o telefone dos `@lid` que ficaram sem número, pelo par que o motor já conhece.
    async fn completar_numeros(&self) {
        let banco = self.servico().banco();
        let lids = match banco.usar(|h| h.lids_sem_numero()).await {
            Ok(lids) => lids,
            Err(erro) => {
                log::warn!("erro ao listar LIDs sem número: {erro}");
                return;
            }
        };
        let mut completados = 0;
        for lid in &lids {
            let Ok(jid) = lid.parse::<Jid>() else {
                continue;
            };
            let numero = self.numero(&jid, None).await;
            if numero.is_empty() {
                continue;
            }
            let l = lid.clone();
            match banco.usar(move |h| h.definir_numero(&l, &numero)).await {
                Ok(()) => completados += 1,
                Err(erro) => log::warn!("erro ao gravar número de LID: {erro}"),
            }
        }
        log::info!(
            "números de LID completados: {completados} de {} pendentes",
            lids.len()
        );
    }

    /// Conversas diretas que chegaram pelo `@lid` vão para a do telefone.
    async fn unificar_conversas_lid(&self) {
        match self
            .servico()
            .banco()
            .usar(|h| h.unificar_conversas_lid())
            .await
        {
            Ok(0) => {}
            Ok(juntadas) => {
                log::info!("conversas pelo @lid unificadas com o telefone: {juntadas}");
                self.publicar(Evento::Recarregar);
            }
            Err(erro) => log::warn!("erro ao unificar conversas pelo @lid: {erro}"),
        }
    }
}

/// O que o WhatsApp informa de um grupo, para o histórico: comunidade, avisos, só admins e se a
/// conta é admin pelo telefone ou pelo `@lid`.
pub(crate) fn grupo_para_banco(info: &InfoGrupo, eu: Option<&Jid>, meu_lid: Option<&Jid>) -> Grupo {
    let sou_admin = info
        .participantes
        .iter()
        .find(|p| participante_e_meu(p, eu, meu_lid))
        .is_some_and(|p| p.admin || p.super_admin);
    Grupo {
        jid: info.jid.to_non_ad().to_string(),
        nome: info.nome.clone(),
        comunidade: info
            .comunidade_pai
            .as_ref()
            .map(|c| c.to_non_ad().to_string())
            .unwrap_or_default(),
        eh_comunidade: info.comunidade,
        eh_avisos: info.avisos,
        so_admins: info.so_admins_enviam,
        sou_admin,
        temporarias: info.temporizador.unwrap_or(0),
        membros: membros_alem_de_mim(info, eu, meu_lid),
    }
}

/// Quantos membros o grupo tem além da conta: pelos participantes, ou pela contagem do WhatsApp
/// quando a lista não veio.
fn membros_alem_de_mim(info: &InfoGrupo, eu: Option<&Jid>, meu_lid: Option<&Jid>) -> u32 {
    let outros = info
        .participantes
        .iter()
        .filter(|p| !participante_e_meu(p, eu, meu_lid))
        .count();
    if outros > 0 {
        u32::try_from(outros).unwrap_or(u32::MAX)
    } else {
        info.quantidade_participantes
            .map_or(0, |n| n.saturating_sub(1))
    }
}

/// Se o JID é da própria conta, pelo telefone ou pelo `@lid`, comparando só o usuário.
pub(crate) fn e_da_conta(jid: &Jid, eu: Option<&Jid>, meu_lid: Option<&Jid>) -> bool {
    [eu, meu_lid]
        .into_iter()
        .flatten()
        .any(|proprio| proprio.user == jid.user)
}

/// Se o participante é a própria conta: pelo telefone (o JID ou o telefone dele contra `eu`) ou
/// pelo `@lid` (o JID ou o `@lid` dele contra `meu_lid`), comparando só o usuário.
pub(crate) fn participante_e_meu(
    p: &zap_motor_contrato::ParticipanteGrupo,
    eu: Option<&Jid>,
    meu_lid: Option<&Jid>,
) -> bool {
    let pelo_telefone = eu.is_some_and(|eu| {
        p.jid.user == eu.user || p.telefone.as_ref().is_some_and(|t| t.user == eu.user)
    });
    let pelo_lid = meu_lid.is_some_and(|lid| {
        p.jid.user == lid.user || p.lid.as_ref().is_some_and(|l| l.user == lid.user)
    });
    pelo_telefone || pelo_lid
}

#[cfg(test)]
mod tests {
    use zap_motor_contrato::ParticipanteGrupo;

    use super::*;

    fn participante(jid: Jid, admin: bool) -> ParticipanteGrupo {
        ParticipanteGrupo {
            jid,
            telefone: None,
            lid: None,
            admin,
            super_admin: false,
            erro: None,
        }
    }

    #[test]
    fn grupo_para_banco_traduz_comunidade_avisos_e_admin() {
        let grupo: Jid = "120363000000000001@g.us".parse().expect("grupo");
        let marcos = Jid::pn("556299990000");
        let eu = Jid::pn("556200000000");
        let meu_lid = Jid::lid("999");
        let comunidade: Jid = "123@g.us".parse().expect("comunidade");
        let mut info = InfoGrupo {
            jid: grupo.clone(),
            nome: "Comunicados".to_owned(),
            comunidade_pai: Some(comunidade.clone()),
            so_admins_enviam: true,
            participantes: vec![
                participante(marcos, true),
                participante(meu_lid.clone(), true),
            ],
            ..InfoGrupo::default()
        };

        let gravado = grupo_para_banco(&info, Some(&eu), Some(&meu_lid));

        assert_eq!(
            gravado,
            Grupo {
                jid: "120363000000000001@g.us".to_owned(),
                nome: "Comunicados".to_owned(),
                comunidade: "123@g.us".to_owned(),
                eh_comunidade: false,
                eh_avisos: false,
                so_admins: true,
                sou_admin: true,
                temporarias: 0,
                membros: 1,
            }
        );
        info.participantes[1].admin = false;
        assert!(
            !grupo_para_banco(&info, Some(&eu), Some(&meu_lid)).sou_admin,
            "sem ser admin"
        );
        let pai = InfoGrupo {
            jid: comunidade,
            comunidade: true,
            ..InfoGrupo::default()
        };
        assert!(
            grupo_para_banco(&pai, Some(&eu), Some(&meu_lid)).eh_comunidade,
            "comunidade"
        );
    }
}
