//! Grupos: dados, membros, nome, descrição, saída, criação, convites e permissões. A foto do
//! grupo fica em `fotos` (5.3).

use wacore_binary::Jid;
use wacore_binary::jid::JidExt as _;

use zap_api::{
    ConfigGrupo, Entrada, FalhaMembro, GrupoCriado, InfoGrupo, ParticipanteGrupo, PreviaConvite,
};
use zap_historico::{Conversa, Grupo};
use zap_motor_contrato::{EntradaGrupo, MudancaParticipantes};

use super::erro::invalido;
use super::{Acoes, ErroAcao, parse_jid};
use crate::gravador::{grupo_para_banco, participante_e_meu};

/// Maior nome de grupo, em caracteres.
const MAX_NOME_GRUPO: usize = 100;

/// Maior descrição de grupo, em caracteres.
const MAX_DESCRICAO_GRUPO: usize = 2048;

/// O endereço dos links de convite.
const DOMINIO_CONVITE: &str = "chat.whatsapp.com/";

impl Acoes {
    /// Os dados do grupo no WhatsApp, com os nomes da agenda (painel "Dados do grupo"). Pode
    /// editar nome, descrição e foto quem é admin, ou todos quando o grupo não restringe aos
    /// admins.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] quando a conversa não é grupo; [`ErroAcao::Motor`] quando a busca
    /// falha.
    pub async fn grupo(&self, conversa: &str) -> Result<InfoGrupo, ErroAcao> {
        let jid = grupo_de(conversa)?;
        let g = self.prazo(self.motor().buscar_grupo(&jid)).await?;
        let (eu, meu_lid) = (self.motor().eu(), self.motor().meu_lid());
        let mut info = InfoGrupo {
            nome: g.nome.clone(),
            descricao: g.descricao.clone().unwrap_or_default(),
            criado_em: g.criado_em.map_or(0, |e| i64::try_from(e).unwrap_or(0)),
            so_admins_enviam: g.so_admins_enviam,
            so_admins_editam: g.so_admins_editam,
            aprovacao: g.aprovacao_entrada,
            ..InfoGrupo::default()
        };
        // Os nomes dos outros membros saem numa leitura só do histórico, depois do laço.
        let mut sem_nome = Vec::new();
        for p in &g.participantes {
            let pj = p.jid.to_non_ad();
            let mut item = ParticipanteGrupo {
                jid: pj.to_string(),
                telefone: p
                    .telefone
                    .as_ref()
                    .map(|t| t.to_non_ad().to_string())
                    .unwrap_or_default(),
                admin: p.admin || p.super_admin,
                dono: p.super_admin,
                ..ParticipanteGrupo::default()
            };
            if participante_e_meu(p, eu.as_ref(), meu_lid.as_ref()) {
                item.eu = true;
                item.nome = "Você".to_owned();
                info.sou_admin = item.admin;
            } else {
                sem_nome.push((
                    info.participantes.len(),
                    item.jid.clone(),
                    format!("+{}", pj.user),
                    item.telefone.clone(),
                ));
            }
            info.participantes.push(item);
        }
        let posicoes: Vec<usize> = sem_nome.iter().map(|(i, ..)| *i).collect();
        let nomes = self
            .servico
            .banco()
            .ler(move |h| {
                Ok(sem_nome
                    .into_iter()
                    .map(|(_, jid, so_numero, telefone)| {
                        let nome = h.nome_de(&jid);
                        if nome == so_numero && !telefone.is_empty() {
                            h.nome_de(&telefone)
                        } else {
                            nome
                        }
                    })
                    .collect::<Vec<_>>())
            })
            .await
            .unwrap_or_default();
        for (i, nome) in posicoes.into_iter().zip(nomes) {
            info.participantes[i].nome = nome;
        }
        info.pode_editar = info.sou_admin || !g.so_admins_editam;
        Ok(info)
    }

    /// Adiciona, remove, promove a admin ou rebaixa membros; devolve os que o WhatsApp recusou,
    /// com o motivo (os demais foram alterados). Sair do grupo (remover a si mesmo) fica de fora,
    /// por ser irreversível.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] quando a conversa não é grupo, a ação é desconhecida, ninguém foi
    /// escolhido, um membro não é pessoa ou é a própria conta; [`ErroAcao::Motor`] e
    /// [`ErroAcao::Prazo`] quando o pedido falha.
    pub async fn alterar_membros(
        &self,
        conversa: &str,
        acao: &str,
        membros: &[String],
    ) -> Result<Vec<FalhaMembro>, ErroAcao> {
        let jid = grupo_de(conversa)?;
        let mudanca = match acao {
            "adicionar" => MudancaParticipantes::Adicionar,
            "remover" => MudancaParticipantes::Remover,
            "promover" => MudancaParticipantes::Promover,
            "rebaixar" => MudancaParticipantes::Rebaixar,
            _ => return Err(invalido("ação desconhecida")),
        };
        if membros.is_empty() {
            return Err(invalido("escolha pelo menos uma pessoa"));
        }
        let eu = self.motor().eu();
        let mut pessoas = Vec::with_capacity(membros.len());
        for membro in membros {
            let pessoa = pessoa(membro)?;
            if mudanca != MudancaParticipantes::Adicionar
                && eu.as_ref().is_some_and(|eu| eu.user == pessoa.user)
            {
                return Err(invalido("não é possível alterar a si mesmo por aqui"));
            }
            pessoas.push(pessoa);
        }
        let resultado = self
            .prazo(self.motor().alterar_participantes(&jid, &pessoas, mudanca))
            .await?;
        let mut falhas = Vec::new();
        for r in resultado {
            if let Some(codigo) = r.erro {
                let jid = r.jid.to_non_ad().to_string();
                falhas.push(FalhaMembro {
                    nome: self.nome_de(&jid).await,
                    jid,
                    motivo: motivo_membro(&codigo),
                });
            }
        }
        Ok(falhas)
    }

    /// Troca o nome do grupo e grava no histórico.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] quando a conversa não é grupo ou o nome está vazio ou passa de 100
    /// caracteres; [`ErroAcao::Motor`] e [`ErroAcao::Prazo`] quando o pedido falha.
    pub async fn renomear_grupo(&self, conversa: &str, nome: &str) -> Result<(), ErroAcao> {
        let jid = grupo_de(conversa)?;
        let nome = nome.trim();
        if nome.is_empty() {
            return Err(invalido("o nome do grupo não pode ficar vazio"));
        }
        if nome.chars().count() > MAX_NOME_GRUPO {
            return Err(invalido(format!(
                "o nome do grupo aceita até {MAX_NOME_GRUPO} caracteres"
            )));
        }
        self.prazo(self.motor().definir_nome_grupo(&jid, nome))
            .await?;
        let conversa = Conversa {
            jid: jid.to_string(),
            nome: nome.to_owned(),
            tipo: "grupo".to_owned(),
            numero: String::new(),
        };
        if let Err(erro) = self
            .servico
            .banco()
            .usar(move |h| h.salvar_conversa(&conversa))
            .await
        {
            log::warn!("nome do grupo trocado, mas não gravado: {erro}");
        }
        self.servico.publicar_conversa(&jid.to_string());
        Ok(())
    }

    /// Troca a descrição do grupo; vazia apaga.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] quando a conversa não é grupo ou a descrição passa de 2048
    /// caracteres; [`ErroAcao::Motor`] e [`ErroAcao::Prazo`] quando o pedido falha.
    pub async fn descrever_grupo(&self, conversa: &str, texto: &str) -> Result<(), ErroAcao> {
        let jid = grupo_de(conversa)?;
        let texto = texto.trim();
        if texto.chars().count() > MAX_DESCRICAO_GRUPO {
            return Err(invalido(format!(
                "a descrição aceita até {MAX_DESCRICAO_GRUPO} caracteres"
            )));
        }
        let descricao = (!texto.is_empty()).then_some(texto);
        self.prazo(self.motor().definir_descricao_grupo(&jid, descricao))
            .await
    }

    /// Sai do grupo, marca a saída e deixa o aviso "Você saiu".
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] quando a conversa não é grupo; [`ErroAcao::Motor`] e
    /// [`ErroAcao::Prazo`] quando o pedido falha.
    pub async fn sair_do_grupo(&self, conversa: &str) -> Result<(), ErroAcao> {
        let jid = grupo_de(conversa)?;
        self.prazo(self.motor().sair_do_grupo(&jid)).await?;
        let conversa = jid.to_string();
        let c = conversa.clone();
        if let Err(erro) = self
            .servico
            .banco()
            .usar(move |h| h.definir_saiu(&c, true))
            .await
        {
            log::warn!("saiu do grupo, mas não gravou a saída: {erro}");
        }
        self.aviso(&conversa, "Você saiu").await;
        Ok(())
    }

    /// Cria o grupo com as pessoas escolhidas e deixa o aviso de criação. Quem o WhatsApp não
    /// adicionou volta em `falhas`, com o motivo pelo código que o servidor deu à pessoa
    /// (`ParticipanteGrupo::erro`).
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] com nome vazio ou longo demais, sem pessoas ou com uma que não é
    /// pessoa; [`ErroAcao::Motor`] e [`ErroAcao::Prazo`] quando o pedido falha.
    pub async fn criar_grupo(
        &self,
        nome: &str,
        membros: &[String],
    ) -> Result<GrupoCriado, ErroAcao> {
        let nome = nome.trim();
        if nome.is_empty() {
            return Err(invalido("dê um nome ao grupo"));
        }
        if nome.chars().count() > MAX_NOME_GRUPO {
            return Err(invalido(format!(
                "o nome do grupo aceita até {MAX_NOME_GRUPO} caracteres"
            )));
        }
        if membros.is_empty() {
            return Err(invalido("escolha pelo menos uma pessoa"));
        }
        let pessoas = membros
            .iter()
            .map(|m| pessoa(m))
            .collect::<Result<Vec<_>, _>>()?;
        let info = self.prazo(self.motor().criar_grupo(nome, &pessoas)).await?;
        let criado = info.jid.to_non_ad().to_string();
        let grupo = Grupo {
            jid: criado.clone(),
            nome: nome.to_owned(),
            sou_admin: true,
            ..Grupo::default()
        };
        if let Err(erro) = self
            .servico
            .banco()
            .usar(move |h| h.salvar_grupo(&grupo))
            .await
        {
            log::warn!("grupo criado, mas não gravado: {erro}");
        }
        // Falha é o participante que o servidor devolveu com erro.
        let mut falhas = Vec::new();
        for p in &info.participantes {
            if let Some(erro) = &p.erro {
                let jid = p.jid.to_non_ad().to_string();
                falhas.push(FalhaMembro {
                    nome: self.nome_de(&jid).await,
                    jid,
                    motivo: motivo_membro(erro),
                });
            }
        }
        self.aviso(&criado, &format!("Você criou o grupo \"{nome}\""))
            .await;
        Ok(GrupoCriado {
            jid: criado,
            falhas,
        })
    }

    /// O grupo do link de convite, sem entrar.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] quando o texto não tem link de convite; [`ErroAcao::Recusado`]
    /// com o convite inválido ou redefinido; [`ErroAcao::Motor`] e [`ErroAcao::Prazo`].
    pub async fn previa_convite(&self, link: &str) -> Result<PreviaConvite, ErroAcao> {
        let codigo = codigo_convite(link)?;
        let g = self.prazo(self.motor().consultar_convite(&codigo)).await?;
        let membros = match g.quantidade_participantes {
            Some(n) if n > 0 => i64::from(n),
            _ => i64::try_from(g.participantes.len()).unwrap_or(i64::MAX),
        };
        Ok(PreviaConvite {
            jid: g.jid.to_non_ad().to_string(),
            nome: g.nome,
            descricao: g.descricao.unwrap_or_default(),
            membros,
            precisa_aprovacao: g.aprovacao_entrada,
        })
    }

    /// Entra no grupo pelo link de convite. Quando o grupo pede aprovação, a entrada fica
    /// pendente: a conta ainda não é membro, e nada é gravado.
    ///
    /// # Errors
    ///
    /// Os de [`Acoes::previa_convite`].
    pub async fn entrar_por_link(&self, link: &str) -> Result<Entrada, ErroAcao> {
        let codigo = codigo_convite(link)?;
        let entrada = self.prazo(self.motor().entrar_por_convite(&codigo)).await?;
        let jid = match entrada {
            EntradaGrupo::Pendente(jid) => {
                return Ok(Entrada {
                    jid: jid.to_non_ad().to_string(),
                    pendente: true,
                });
            }
            EntradaGrupo::Entrou(jid) => jid,
        };
        let conversa = jid.to_non_ad().to_string();
        let Ok(Ok(info)) =
            tokio::time::timeout(super::PRAZO_ENVIO, self.motor().buscar_grupo(&jid)).await
        else {
            // Sem os dados, a conta ainda não é membro: o admin precisa aprovar.
            return Ok(Entrada {
                jid: conversa,
                pendente: true,
            });
        };
        let grupo = grupo_para_banco(
            &info,
            self.motor().eu().as_ref(),
            self.motor().meu_lid().as_ref(),
        );
        let c = conversa.clone();
        if let Err(erro) = self
            .servico
            .banco()
            .usar(move |h| {
                h.salvar_grupo(&grupo)?;
                h.definir_saiu(&c, false)
            })
            .await
        {
            log::warn!("entrou no grupo, mas não gravou: {erro}");
        }
        self.aviso(
            &conversa,
            "Você entrou usando o link de convite deste grupo",
        )
        .await;
        Ok(Entrada {
            jid: conversa,
            pendente: false,
        })
    }

    /// Aplica as permissões pedidas, uma por vez: só admins enviam, só admins editam e aprovação
    /// para entrar. Se uma falhar, as anteriores já valem no WhatsApp.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Invalido`] sem nenhuma permissão no pedido ou quando a conversa não é grupo;
    /// [`ErroAcao::SemConexao`]; [`ErroAcao::Motor`] e [`ErroAcao::Prazo`] na primeira que
    /// falhar.
    pub async fn configurar_grupo(
        &self,
        conversa: &str,
        config: ConfigGrupo,
    ) -> Result<(), ErroAcao> {
        if config.so_admins_enviam.is_none()
            && config.so_admins_editam.is_none()
            && config.aprovacao.is_none()
        {
            return Err(invalido(
                "nada a alterar: informe soAdminsEnviam, soAdminsEditam ou aprovacao",
            ));
        }
        let jid = grupo_de(conversa)?;
        self.garantir_conexao().await?;
        if let Some(ligar) = config.so_admins_enviam {
            self.prazo(self.motor().definir_so_admins_enviam(&jid, ligar))
                .await?;
            let c = jid.to_string();
            if let Err(erro) = self
                .servico
                .banco()
                .usar(move |h| h.definir_so_admins(&c, ligar))
                .await
            {
                log::warn!("erro ao gravar só admins do grupo {jid}: {erro}");
            }
            self.servico.publicar_conversa(&jid.to_string());
        }
        if let Some(ligar) = config.so_admins_editam {
            self.prazo(self.motor().definir_so_admins_editam(&jid, ligar))
                .await?;
        }
        if let Some(ligar) = config.aprovacao {
            self.prazo(self.motor().definir_aprovacao_entrada(&jid, ligar))
                .await?;
        }
        Ok(())
    }

    /// O nome da pessoa na agenda ou o telefone formatado; vazio se a leitura falhar.
    pub(super) async fn nome_de(&self, jid: &str) -> String {
        let j = jid.to_owned();
        self.servico
            .banco()
            .ler(move |h| Ok(h.nome_de(&j)))
            .await
            .unwrap_or_default()
    }

    /// Grava um aviso do sistema na conversa e publica.
    pub(super) async fn aviso(&self, conversa: &str, texto: &str) {
        let (c, t) = (conversa.to_owned(), texto.to_owned());
        let agora = self.servico.relogio().agora();
        let gravado = self
            .servico
            .banco()
            .usar(move |h| h.salvar_aviso(&c, &t, agora.as_second(), agora))
            .await;
        match gravado {
            Ok(id) => {
                if let Some(mensagem) = self.mensagem_ui(conversa, &id).await {
                    self.servico
                        .publicar(zap_api::Evento::Mensagem(Box::new(mensagem)));
                }
            }
            Err(erro) => log::warn!("erro ao gravar aviso: {erro}"),
        }
        self.servico.publicar_conversa(conversa);
    }
}

/// O JID do grupo da conversa.
fn grupo_de(conversa: &str) -> Result<Jid, ErroAcao> {
    parse_jid(conversa)
        .ok()
        .filter(Jid::is_group)
        .ok_or_else(|| invalido("não é um grupo"))
}

/// O membro escolhido, que precisa ser pessoa (telefone ou `@lid`).
fn pessoa(membro: &str) -> Result<Jid, ErroAcao> {
    parse_jid(membro)
        .ok()
        .filter(|j| j.is_pn() || j.is_lid())
        .map(|j| j.to_non_ad())
        .ok_or_else(|| invalido(format!("contato inválido: {membro}")))
}

/// Explica o código que o WhatsApp devolve por participante.
fn motivo_membro(codigo: &str) -> String {
    match codigo {
        "403" => "a privacidade da pessoa não permite adicioná-la; só por link de convite",
        "408" => "a pessoa saiu do grupo há pouco tempo; só por link de convite",
        "409" => "a pessoa já está no grupo",
        "401" => "você não tem permissão (precisa ser admin)",
        "404" => "a pessoa não está no grupo ou não tem WhatsApp",
        "406" => "não é possível alterar o criador do grupo",
        _ => return format!("o WhatsApp recusou (código {codigo})"),
    }
    .to_owned()
}

/// O código do convite no texto, sem expressão regular: o primeiro `chat.whatsapp.com/` (com ou
/// sem `invite/`) seguido de 10 a 40 letras e dígitos que terminam numa fronteira de palavra.
fn codigo_convite(link: &str) -> Result<String, ErroAcao> {
    let mut resto = link.trim();
    while let Some(i) = resto.find(DOMINIO_CONVITE) {
        resto = &resto[i + DOMINIO_CONVITE.len()..];
        let candidatos = [resto.strip_prefix("invite/"), Some(resto)];
        for candidato in candidatos.into_iter().flatten() {
            let codigo: String = candidato
                .chars()
                .take_while(char::is_ascii_alphanumeric)
                .collect();
            let fronteira = candidato[codigo.len()..]
                .chars()
                .next()
                .is_none_or(|c| c != '_');
            if (10..=40).contains(&codigo.len()) && fronteira {
                return Ok(codigo);
            }
        }
    }
    Err(invalido(
        "link de convite inválido (use um link chat.whatsapp.com)",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codigo_convite_como_a_expressao_do_go() {
        let codigo = |l: &str| codigo_convite(l).ok();
        assert_eq!(
            codigo("Entra aí: https://chat.whatsapp.com/AbCdEf123456789?mode=r_c").as_deref(),
            Some("AbCdEf123456789")
        );
        assert_eq!(
            codigo("chat.whatsapp.com/invite/AbCdEf123456789").as_deref(),
            Some("AbCdEf123456789")
        );
        assert_eq!(
            codigo(&format!("chat.whatsapp.com/{}", "a".repeat(41))),
            None,
            "longo demais"
        );
        assert_eq!(
            codigo("chat.whatsapp.com/AbCdEf123456789_x"),
            None,
            "sem fronteira"
        );
        assert_eq!(codigo("chat.whatsapp.com/curto"), None);
        assert_eq!(
            codigo("chat.whatsapp.com/x chat.whatsapp.com/AbCdEf123456789").as_deref(),
            Some("AbCdEf123456789"),
            "o primeiro link válido"
        );
    }

    #[test]
    fn motivo_membro_explica_os_codigos() {
        assert_eq!(motivo_membro("409"), "a pessoa já está no grupo");
        assert_eq!(motivo_membro("500"), "o WhatsApp recusou (código 500)");
    }
}
