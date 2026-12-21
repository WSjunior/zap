//! Mensagens, edições, revogações, reações, votos, recibos e presença.

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use wacore_binary::{Jid, Server};
use waproto::protobuf::Message as _;
use waproto::whatsapp as wa;
use waproto::whatsapp::message::protocol_message::Type as TipoProtocolo;

use zap_api::{Contato, Evento, EventoPresenca, EventoRecibo, MensagemUI, Reacao, Voto};
use zap_historico::{Conversa, ErroHistorico, Mensagem, tipo_do_jid};
use zap_motor_contrato::{
    EstadoConversa, InfoMensagem, MensagemRecebida, PresencaContato, PresencaConversa, Recibo,
    RefEnquete, RefMensagem, TipoRecibo,
};
use zap_regras::midia::opcoes_enquete;

use crate::erro::ErroServico;
use crate::gravador::conteudo::{extrair_conteudo, precisa_bruto, serializar};
use crate::gravador::{AntesDeGravar, Gravador, META_VOTOS_ERRO, MensagemInserida, e_da_conta};

impl Gravador {
    /// Grava um lote de mensagens, o lote inteiro de uma vez.
    ///
    /// 1. A [`crate::ExtensaoGravacao`] vê cada mensagem antes de tudo e pode trocá-la ou
    ///    consumi-la.
    /// 2. As mensagens com conteúdo vão ao histórico numa chamada só: os contatos e as conversas
    ///    delas (inserção idempotente) e depois o lote, numa transação que, ao vivo, inclui as
    ///    regras de mensagem nova ([`zap_historico::Historico::salvar_lote_ao_vivo`]). Uma falha
    ///    aqui volta como erro e o motor entrega o lote de novo.
    /// 3. Depois do commit, cada mensagem inserida de fato passa pela extensão e, ao vivo, pela
    ///    publicação. Reentrega não repete nada.
    /// 4. Por fim, edições, revogações, reações e votos, na ordem do lote, cada um na própria
    ///    chamada ao histórico. Todos são tentados; erro de dado vai só para o log, para o lote
    ///    não ficar sem ACK para sempre, e erro transitório do banco (ocupado, travado, E/S) volta
    ///    como erro no fim, para o motor entregar de novo. A reentrega reaplica as atualizações,
    ///    que são idempotentes, sem repetir os efeitos das mensagens já gravadas.
    ///
    /// `do_historico` indica lote de histórico: sem publicar e sem as regras de mensagem nova.
    ///
    /// # Errors
    ///
    /// O erro da gravação do lote, ou o primeiro erro transitório das atualizações.
    pub(super) async fn gravar_mensagens(
        &self,
        lote: &[MensagemRecebida],
        do_historico: bool,
    ) -> Result<(), ErroServico> {
        let mut gravaveis: Vec<(Mensagem, MensagemRecebida)> = Vec::new();
        let mut contatos = Vec::new();
        let mut conversas = Vec::new();
        let mut atualizacoes = Vec::new();
        for original in lote {
            let recebida = match self
                .nucleo
                .extensao
                .antes_de_gravar(original, do_historico)
                .await
            {
                AntesDeGravar::Gravar => original.clone(),
                AntesDeGravar::Trocar(mensagem) => MensagemRecebida {
                    mensagem,
                    ..original.clone()
                },
                AntesDeGravar::Consumida => continue,
            };
            let origem = &recebida.info.origem;
            let alternativo = if origem.de_mim {
                origem.destinatario_alt.as_ref()
            } else {
                origem.remetente_alt.as_ref()
            };
            let conversa = self.conversa_direta(&origem.chat, alternativo).await?;
            let conteudo = &recebida.mensagem;
            if conteudo.protocol_message.is_set()
                || conteudo.poll_update_message.is_set()
                || conteudo.reaction_message.is_set()
            {
                atualizacoes.push((conversa.to_string(), recebida));
                continue;
            }
            let Some(extraido) = extrair_conteudo(conteudo) else {
                continue;
            };
            let remetente = origem.remetente.to_non_ad();
            if !origem.de_mim {
                contatos.push(Contato {
                    jid: remetente.to_string(),
                    numero: self.numero(&remetente, origem.remetente_alt.as_ref()).await,
                    nome: recebida.info.push_name.clone(),
                    ..Default::default()
                });
            }
            let jid_conversa = conversa.to_string();
            conversas.push(Conversa {
                tipo: tipo_do_jid(&jid_conversa).to_owned(),
                numero: numero_do_telefone(&conversa),
                jid: jid_conversa.clone(),
                nome: String::new(),
            });
            let bruto = if extraido.tipo != "interativo" && precisa_bruto(conteudo) {
                serializar(conteudo)
            } else {
                Vec::new()
            };
            let estado = if origem.de_mim && !do_historico {
                "enviada"
            } else {
                ""
            };
            gravaveis.push((
                Mensagem {
                    conversa: jid_conversa,
                    id: recebida.info.id.clone(),
                    remetente: remetente.to_string(),
                    de_mim: origem.de_mim,
                    em: recebida.info.em,
                    tipo: extraido.tipo.to_owned(),
                    texto: extraido.texto,
                    cita_id: extraido.cita,
                    estado: estado.to_owned(),
                    bruto,
                },
                recebida,
            ));
        }

        let (mensagens, recebidas): (Vec<Mensagem>, Vec<MensagemRecebida>) =
            gravaveis.into_iter().unzip();
        // Só as mensagens novas ao vivo entram na fila do agente, e só numa conta de agente.
        let politica = if do_historico || mensagens.is_empty() {
            None
        } else {
            self.servico().politica().await
        };
        let (mensagens, inseridas) = self
            .servico()
            .banco()
            .usar(move |h| {
                for contato in &contatos {
                    h.salvar_contato(contato, false)?;
                }
                for conversa in &conversas {
                    h.salvar_conversa(conversa)?;
                }
                let inseridas = if do_historico {
                    h.salvar_lote(&mensagens, None)?
                } else {
                    h.salvar_lote_ao_vivo(&mensagens, politica.as_ref())?
                };
                Ok((mensagens, inseridas))
            })
            .await?;

        for ((gravada, recebida), inseriu) in mensagens.into_iter().zip(recebidas).zip(inseridas) {
            if !inseriu {
                continue;
            }
            let inserida = MensagemInserida {
                gravada,
                recebida,
                do_historico,
            };
            self.nucleo.extensao.mensagem_inserida(&inserida).await;
            if !do_historico {
                self.publicar_mensagem(&inserida.gravada.conversa, &inserida.gravada.id)
                    .await;
            }
        }

        let mut transitorio = None;
        for (conversa, recebida) in atualizacoes {
            if let Err(erro) = self
                .aplicar_atualizacao(&conversa, &recebida, do_historico)
                .await
            {
                log::warn!(
                    "erro ao aplicar a mensagem {} na conversa {conversa}: {erro}",
                    recebida.info.id
                );
                if erro.transitorio() && transitorio.is_none() {
                    transitorio = Some(erro);
                }
            }
        }
        match transitorio {
            Some(erro) => Err(erro),
            None => Ok(()),
        }
    }

    /// Recibo de entrega, leitura ou reprodução.
    pub(super) async fn tratar_recibo(&self, recibo: Recibo) {
        if let Err(erro) = self.aplicar_recibo(recibo).await {
            log::warn!("erro ao gravar recibo: {erro}");
        }
    }

    /// Digitando, gravando ou parou numa conversa.
    pub(super) async fn tratar_presenca_conversa(&self, presenca: PresencaConversa) {
        let origem = &presenca.origem;
        let jid = match self
            .conversa_direta(&origem.chat, origem.remetente_alt.as_ref())
            .await
        {
            Ok(jid) => jid.to_string(),
            Err(erro) => {
                log::warn!("erro ao resolver a conversa da presença: {erro}");
                return;
            }
        };
        let estado = match presenca.estado {
            EstadoConversa::Digitando => "digitando",
            EstadoConversa::GravandoAudio => "gravando",
            EstadoConversa::Pausado => "parou",
        };
        let autor = if origem.grupo {
            origem.remetente.to_non_ad().to_string()
        } else {
            String::new()
        };
        self.publicar(Evento::Presenca(EventoPresenca {
            jid,
            autor,
            estado: estado.to_owned(),
            visto: 0,
        }));
    }

    /// Online ou visto por último de um contato.
    pub(super) async fn tratar_presenca(&self, presenca: PresencaContato) {
        let jid = match self.conversa_direta(&presenca.jid, None).await {
            Ok(jid) => jid.to_string(),
            Err(erro) => {
                log::warn!("erro ao resolver a conversa da presença: {erro}");
                return;
            }
        };
        let (estado, visto) = if presenca.online {
            ("online", 0)
        } else {
            ("offline", presenca.visto_em.unwrap_or(0))
        };
        self.publicar(Evento::Presenca(EventoPresenca {
            jid,
            autor: String::new(),
            estado: estado.to_owned(),
            visto,
        }));
    }

    /// Manda a mensagem como está no histórico (com citação, reações e votos) e avisa que a
    /// conversa mudou.
    pub(super) async fn publicar_mensagem(&self, conversa: &str, id: &str) {
        self.servico().publicar_mensagem(conversa, id).await;
    }

    /// Votos que o histórico traz junto da enquete, já decifrados.
    pub(super) async fn votos_do_historico(
        &self,
        conversa: &str,
        enquete_id: &str,
        votos: &[wa::PollUpdate],
    ) -> Result<(), ErroServico> {
        if votos.is_empty() {
            return Ok(());
        }
        let opcoes = self.opcoes_da_enquete(conversa, enquete_id).await?;
        if opcoes.is_empty() {
            return Ok(());
        }
        let eu = self.servico().motor().eu().map(|j| j.to_non_ad());
        for voto in votos {
            let chave = voto.poll_update_message_key.as_option();
            let participante = chave
                .and_then(|c| c.participant.clone())
                .unwrap_or_default();
            let de_mim = chave.and_then(|c| c.from_me).unwrap_or(false);
            let mut votante = match (&eu, de_mim) {
                (Some(eu), true) => eu.to_string(),
                _ if participante.is_empty() => {
                    // Conversa direta: quem votou é a outra pessoa.
                    chave.and_then(|c| c.remote_jid.clone()).unwrap_or_default()
                }
                _ => participante,
            };
            if let Ok(jid) = votante.parse::<Jid>() {
                votante = jid.to_non_ad().to_string();
            }
            let escolhidas = voto
                .vote
                .as_option()
                .map(|v| v.selected_options.as_slice())
                .unwrap_or_default();
            let em = voto.sender_timestamp_ms.unwrap_or(0) / 1000;
            self.salvar_voto_por_hash(conversa, enquete_id, votante, &opcoes, escolhidas, em)
                .await?;
        }
        Ok(())
    }

    /// Edição, revogação, temporizador, reação ou voto.
    async fn aplicar_atualizacao(
        &self,
        conversa: &str,
        recebida: &MensagemRecebida,
        do_historico: bool,
    ) -> Result<(), ErroServico> {
        let conteudo = &recebida.mensagem;
        if let Some(protocolo) = conteudo.protocol_message.as_option() {
            self.tratar_protocolo(conversa, protocolo, &recebida.info, do_historico)
                .await
        } else if let Some(voto) = conteudo.poll_update_message.as_option() {
            self.tratar_voto(conversa, voto, recebida, do_historico)
                .await
        } else if let Some(reacao) = conteudo.reaction_message.as_option() {
            self.tratar_reacao(conversa, reacao, &recebida.info, do_historico)
                .await
        } else {
            Ok(())
        }
    }

    /// Edições, revogações e o temporizador da conversa.
    ///
    /// Só o autor da mensagem original pode editar ou apagar: o conteúdo é cifrado de ponta a
    /// ponta e o servidor não confere isso, então um participante qualquer poderia reescrever o
    /// histórico. Revogação feita por administrador de grupo fica de fora (a mensagem continua).
    async fn tratar_protocolo(
        &self,
        conversa: &str,
        protocolo: &wa::message::ProtocolMessage,
        info: &InfoMensagem,
        do_historico: bool,
    ) -> Result<(), ErroServico> {
        let alvo = protocolo
            .key
            .as_option()
            .and_then(|k| k.id.clone())
            .unwrap_or_default();
        // Tipo ausente vale o padrão do protobuf (revogação).
        let tipo = protocolo.r#type.unwrap_or_default();
        match tipo {
            TipoProtocolo::EPHEMERAL_SETTING => {
                // Mensagens temporárias ligadas ou desligadas na conversa (por mim ou pela outra
                // pessoa).
                let segundos = protocolo.ephemeral_expiration.unwrap_or(0);
                let c = conversa.to_owned();
                self.servico()
                    .banco()
                    .usar(move |h| h.definir_temporarias(&c, segundos))
                    .await?;
                if !do_historico {
                    self.servico().publicar_conversa(conversa);
                }
                Ok(())
            }
            TipoProtocolo::REVOKE | TipoProtocolo::MESSAGE_EDIT => {
                let Some(original) = self.mensagem_gravada(conversa, &alvo).await? else {
                    return Ok(());
                };
                if !self.mesmo_autor(&original, info).await {
                    return Ok(());
                }
                let (c, a) = (conversa.to_owned(), alvo.clone());
                if tipo == TipoProtocolo::REVOKE {
                    self.servico()
                        .banco()
                        .usar(move |h| h.apagar_mensagem(&c, &a))
                        .await?;
                } else {
                    let texto = protocolo
                        .edited_message
                        .as_option()
                        .and_then(extrair_conteudo)
                        .map(|e| e.texto)
                        .unwrap_or_default();
                    self.servico()
                        .banco()
                        .usar(move |h| h.editar_mensagem(&c, &a, &texto))
                        .await?;
                }
                if !do_historico {
                    self.publicar_mensagem(conversa, &alvo).await;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Se quem mandou a edição ou revogação é o autor da original, aceitando a mesma pessoa em
    /// forma de `@lid` e de telefone.
    async fn mesmo_autor(&self, original: &MensagemUI, info: &InfoMensagem) -> bool {
        let origem = &info.origem;
        if original.de_mim || origem.de_mim {
            return original.de_mim && origem.de_mim;
        }
        let remetente = origem.remetente.to_non_ad();
        if original.remetente == remetente.to_string() {
            return true;
        }
        let Ok(jid_original) = original.remetente.parse::<Jid>() else {
            return false;
        };
        let a = self.numero(&jid_original, None).await;
        let b = self.numero(&remetente, origem.remetente_alt.as_ref()).await;
        !a.is_empty() && a == b
    }

    async fn tratar_reacao(
        &self,
        conversa: &str,
        reacao: &wa::message::ReactionMessage,
        info: &InfoMensagem,
        do_historico: bool,
    ) -> Result<(), ErroServico> {
        let em = reacao
            .sender_timestamp_ms
            .filter(|ms| *ms > 0)
            .map_or(info.em, |ms| ms / 1000);
        let alvo = reacao
            .key
            .as_option()
            .and_then(|k| k.id.clone())
            .unwrap_or_default();
        // Minha reação pode chegar do celular com o @lid; a página grava com o telefone. Um JID
        // só evita duas reações "minhas" na mesma mensagem.
        let remetente = self.autor_proprio_ou(info);
        let gravada = Reacao {
            remetente,
            emoji: reacao.text.clone().unwrap_or_default(),
            em,
        };
        let (c, a) = (conversa.to_owned(), alvo.clone());
        self.servico()
            .banco()
            .usar(move |h| h.salvar_reacao(&c, &a, &gravada))
            .await?;
        if do_historico {
            return Ok(());
        }
        // A reação ao álbum inteiro aparece em cada item dele.
        let (c, a) = (conversa.to_owned(), alvo.clone());
        let itens = self
            .servico()
            .banco()
            .ler(move |h| match h.mensagem_por_id(&c, &a) {
                Err(ErroHistorico::NaoEncontrado) => h.itens_do_album(&c, &a),
                _ => Ok(Vec::new()),
            })
            .await?;
        if itens.is_empty() {
            self.publicar_mensagem(conversa, &alvo).await;
        }
        for item in itens {
            self.publicar_mensagem(conversa, &item).await;
        }
        Ok(())
    }

    /// Decifra o voto numa enquete (vem cifrado com o segredo da enquete) e grava as opções
    /// escolhidas pelo nome, o que permite contar sem guardar os hashes.
    async fn tratar_voto(
        &self,
        conversa: &str,
        voto: &wa::message::PollUpdateMessage,
        recebida: &MensagemRecebida,
        do_historico: bool,
    ) -> Result<(), ErroServico> {
        let enquete_id = voto
            .poll_creation_message_key
            .as_option()
            .and_then(|k| k.id.clone())
            .unwrap_or_default();
        let (c, e) = (conversa.to_owned(), enquete_id.clone());
        let (bruto, original) = self
            .servico()
            .banco()
            .usar(move |h| {
                let bruto = h.bruto_de(&c, &e)?;
                let original = match h.mensagem_por_id(&c, &e) {
                    Ok(mensagem) => Some(mensagem),
                    Err(ErroHistorico::NaoEncontrado) => None,
                    Err(erro) => return Err(erro),
                };
                Ok((bruto, original))
            })
            .await?;
        let bruto = bruto.unwrap_or_default();
        let opcoes = opcoes_enquete(&bruto);
        let Some(original) = original.filter(|_| !opcoes.is_empty()) else {
            return Ok(()); // enquete que não está no histórico
        };
        let info = &recebida.info;
        let escolhidas = match self.enquete_de(&bruto, &original, info) {
            Some(enquete) => self
                .servico()
                .motor()
                .decifrar_voto(voto, &enquete, &info.origem.remetente)
                .await
                .map_err(|erro| erro.to_string()),
            None => Err("a enquete gravada não tem o segredo".to_owned()),
        };
        let escolhidas = match escolhidas {
            Ok(escolhidas) => escolhidas,
            Err(erro) => {
                log::warn!("não foi possível decifrar voto na enquete {enquete_id}: {erro}");
                self.definir_meta_votos(format!("falha ao decifrar voto: {enquete_id}"))
                    .await?;
                return Ok(());
            }
        };
        let votante = self.autor_proprio_ou(info);
        let em = voto
            .sender_timestamp_ms
            .filter(|ms| *ms > 0)
            .map_or(info.em, |ms| ms / 1000);
        let gravou = self
            .salvar_voto_por_hash(conversa, &enquete_id, votante, &opcoes, &escolhidas, em)
            .await?;
        if gravou && !do_historico {
            self.publicar_mensagem(conversa, &enquete_id).await;
        }
        Ok(())
    }

    /// A referência da enquete para decifrar o voto: o segredo do bruto gravado e o autor
    /// gravado com ele (ver [`RefEnquete`]).
    fn enquete_de(
        &self,
        bruto: &[u8],
        original: &MensagemUI,
        info: &InfoMensagem,
    ) -> Option<RefEnquete> {
        let gravada = wa::Message::decode_from_slice(bruto).ok()?;
        let segredo = gravada
            .message_context_info
            .as_option()?
            .message_secret
            .clone()
            .filter(|s| !s.is_empty())?;
        let criador = original.remetente.parse::<Jid>().ok()?.to_non_ad();
        let mensagem = RefMensagem::nova(
            info.origem.chat.to_non_ad(),
            original.id.clone(),
            Some(criador.clone()),
            original.de_mim,
        )
        .ok()?;
        Some(RefEnquete {
            mensagem,
            criador,
            segredo,
        })
    }

    /// Grava o voto trocando os hashes das opções pelos nomes. Devolve se gravou.
    async fn salvar_voto_por_hash(
        &self,
        conversa: &str,
        enquete_id: &str,
        votante: String,
        opcoes: &[String],
        hashes: &[Vec<u8>],
        em: i64,
    ) -> Result<bool, ErroServico> {
        let motor = self.servico().motor();
        let mut por_hash = HashMap::new();
        for opcao in opcoes {
            por_hash.insert(motor.hash_opcao_enquete(opcao).to_vec(), opcao.clone());
        }
        let mut escolhidas = Vec::with_capacity(hashes.len());
        for hash in hashes {
            match por_hash.get(hash) {
                Some(nome) => escolhidas.push(nome.clone()),
                None => {
                    self.definir_meta_votos(format!("hash de voto desconhecido: {enquete_id}"))
                        .await?;
                    return Ok(false);
                }
            }
        }
        let voto = Voto {
            votante,
            nome: String::new(),
            opcoes: escolhidas,
            em,
        };
        let (c, e) = (conversa.to_owned(), enquete_id.to_owned());
        let gravado = self
            .servico()
            .banco()
            .usar(move |h| h.salvar_voto(&c, &e, &voto))
            .await;
        match gravado {
            Ok(()) => Ok(true),
            Err(erro) => {
                log::error!("erro ao gravar voto: {erro}");
                self.nucleo.offline_completo.store(false, Ordering::SeqCst);
                self.definir_meta_votos(format!("falha ao gravar voto: {enquete_id}"))
                    .await?;
                Ok(false)
            }
        }
    }

    async fn definir_meta_votos(&self, motivo: String) -> Result<(), ErroServico> {
        self.servico()
            .banco()
            .usar(move |h| h.definir_meta(META_VOTOS_ERRO, &motivo))
            .await
    }

    /// O telefone da conta quando a mensagem é minha (as minhas reações e votos ficam sempre
    /// com ele), senão o autor.
    fn autor_proprio_ou(&self, info: &InfoMensagem) -> String {
        let eu = if info.origem.de_mim {
            self.servico().motor().eu()
        } else {
            None
        };
        eu.unwrap_or_else(|| info.origem.remetente.clone())
            .to_non_ad()
            .to_string()
    }

    /// A mensagem gravada, ou `None` quando não está no histórico.
    async fn mensagem_gravada(
        &self,
        conversa: &str,
        id: &str,
    ) -> Result<Option<MensagemUI>, ErroServico> {
        let (c, i) = (conversa.to_owned(), id.to_owned());
        match self
            .servico()
            .banco()
            .usar(move |h| h.mensagem_por_id(&c, &i))
            .await
        {
            Ok(mensagem) => Ok(Some(mensagem)),
            Err(ErroServico::Historico(ErroHistorico::NaoEncontrado)) => Ok(None),
            Err(erro) => Err(erro),
        }
    }

    async fn opcoes_da_enquete(
        &self,
        conversa: &str,
        enquete_id: &str,
    ) -> Result<Vec<String>, ErroServico> {
        let (c, e) = (conversa.to_owned(), enquete_id.to_owned());
        let bruto = self
            .servico()
            .banco()
            .usar(move |h| h.bruto_de(&c, &e))
            .await?;
        Ok(opcoes_enquete(&bruto.unwrap_or_default()))
    }

    async fn aplicar_recibo(&self, recibo: Recibo) -> Result<(), ErroServico> {
        let origem = &recibo.origem;
        let alternativo = if origem.de_mim {
            origem.destinatario_alt.as_ref()
        } else {
            origem
                .remetente_alt
                .as_ref()
                .or(origem.destinatario_alt.as_ref())
        };
        let direta = self.conversa_direta(&origem.chat, alternativo).await?;
        let conversa = self.conversa_de(&direta).await?;
        let estado = match recibo.tipo {
            TipoRecibo::Entregue => "entregue",
            // Com confirmações habilitadas, a leitura própria também chega como lida ou tocada.
            TipoRecibo::Lida | TipoRecibo::Tocada if !origem.de_mim => "lida",
            TipoRecibo::Lida
            | TipoRecibo::Tocada
            | TipoRecibo::LidaPorMim
            | TipoRecibo::TocadaPorMim => {
                return self.lido_em_outro_aparelho(conversa, recibo.ids).await;
            }
            TipoRecibo::Outro => return Ok(()),
        };
        // Quem recebeu, leu ou ouviu a mensagem minha no grupo (o "Dados da mensagem"); o estado
        // do participante nunca volta atrás.
        if origem.grupo {
            return self.recibo_de_grupo(conversa, recibo).await;
        }
        let (c, ids) = (conversa.clone(), recibo.ids.clone());
        self.servico()
            .banco()
            .usar(move |h| h.atualizar_estado(&c, &ids, estado).map(drop))
            .await?;
        self.publicar(Evento::Recibo(EventoRecibo {
            conversa: conversa.clone(),
            ids: recibo.ids,
            estado: estado.to_owned(),
        }));
        self.servico().publicar_conversa(&conversa);
        Ok(())
    }

    /// Recibo de um membro do grupo: grava quem recebeu, leu ou ouviu a mensagem minha (o "Dados
    /// da mensagem", sem voltar atrás) e muda o tique só quando todos os membros chegaram lá. O
    /// recibo de outro aparelho meu não é de membro.
    async fn recibo_de_grupo(&self, conversa: String, recibo: Recibo) -> Result<(), ErroServico> {
        let mut membro = recibo.origem.remetente.to_non_ad();
        let motor = self.servico().motor();
        if e_da_conta(&membro, motor.eu().as_ref(), motor.meu_lid().as_ref()) {
            return Ok(());
        }
        // O mesmo membro chega pelo telefone ou pelo `@lid`: guardado pelo telefone quando ele é
        // conhecido, para contar uma vez só.
        if membro.server == Server::Lid {
            let numero = self
                .numero(&membro, recibo.origem.remetente_alt.as_ref())
                .await;
            if !numero.is_empty() {
                membro = Jid::pn(numero);
            }
        }
        let estado = match recibo.tipo {
            TipoRecibo::Lida => "lida",
            TipoRecibo::Tocada => "tocada",
            _ => "entregue",
        };
        let (c, ids, em) = (conversa.clone(), recibo.ids.clone(), recibo.em);
        let mudaram = self
            .servico()
            .banco()
            .usar(move |h| {
                h.salvar_recibo(&c, &ids, &membro.to_string(), estado, em)?;
                h.estado_pelos_recibos(&c, &ids)
            })
            .await?;
        if mudaram.is_empty() {
            return Ok(());
        }
        for (id, estado) in mudaram {
            self.publicar(Evento::Recibo(EventoRecibo {
                conversa: conversa.clone(),
                ids: vec![id],
                estado: estado.to_owned(),
            }));
        }
        self.servico().publicar_conversa(&conversa);
        Ok(())
    }

    /// Avança a leitura até a mensagem mais recente das lidas no celular.
    async fn lido_em_outro_aparelho(
        &self,
        conversa: String,
        ids: Vec<String>,
    ) -> Result<(), ErroServico> {
        let c = conversa.clone();
        let avancou = self
            .servico()
            .banco()
            .usar(move |h| {
                let mut maior = 0;
                for id in &ids {
                    if let Ok(mensagem) = h.mensagem_por_id(&c, id) {
                        maior = maior.max(mensagem.em);
                    }
                }
                if maior == 0 {
                    return Ok(false);
                }
                h.marcar_lida_ate(&c, maior)?;
                Ok(true)
            })
            .await?;
        if avancou {
            self.servico().publicar_conversa(&conversa);
        }
        Ok(())
    }
}

/// O número da conversa a gravar: o usuário do telefone; vazio para grupos e `@lid` sem número.
fn numero_do_telefone(conversa: &Jid) -> String {
    if conversa.server == Server::Pn {
        conversa.user.to_string()
    } else {
        String::new()
    }
}
