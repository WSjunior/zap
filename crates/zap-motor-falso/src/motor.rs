//! O [`MotorFalso`]: grava cada chamada e devolve as respostas programadas.

use std::any::Any;
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use wacore_binary::Jid;
use waproto::whatsapp as wa;

use zap_motor_contrato::{
    AlcaChamada, AlvoFoto, CanaisAudio, CanaisVideo, CategoriaPrivacidade, ChamadaRecebida,
    ColecaoAppState, ConfiguracaoPrivacidade, ConsultaFoto, EntradaGrupo, ErroMotor,
    EstadoConversa, InfoCanal, InfoGrupo, InfoUsuario, MidiaBaixavel, MidiaEnviada,
    ModoRessincronizacao, Motor, MudancaParticipantes, ParLidTelefone, PedidoEnvio, Presenca,
    RefEnquete, RefMensagem, RelatorioSincronizacao, ResultadoEnvio, ResultadoNumero,
    ResultadoParticipante, Silencio, TamanhoFoto, TipoLeitura, TipoMidia, async_trait,
};

use crate::chamada::{AlcaFalsa, ChamadaFalsa};
use crate::download::DownloadFalso;

/// Telefone da conta fictícia do motor falso.
pub const TELEFONE_PROPRIO: &str = "5562900000000@s.whatsapp.net";

/// `@lid` da mesma conta fictícia.
pub const LID_PROPRIO: &str = "100000000000000@lid";

/// Uma chamada feita ao motor falso.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chamada {
    /// Nome do método da trait [`Motor`].
    pub metodo: &'static str,
    /// Os argumentos, formatados com `Debug`.
    pub detalhe: String,
}

/// Motor que não fala com o WhatsApp: grava cada chamada e devolve as respostas programadas, na
/// ordem em que foram programadas para cada método.
///
/// Sem resposta programada, os métodos que devolvem `Result<(), _>` dão `Ok(())`, os outros com
/// `Result` dão [`ErroMotor::Motor`] com o nome do método, e os de leitura direta descrevem uma
/// conta fictícia pareada e conectada: `conectado` é `true`, `eu` é [`TELEFONE_PROPRIO`] e
/// `meu_lid` é [`LID_PROPRIO`].
///
/// Com [`MotorFalso::ecoar_envios`], `enviar`, `editar`, `revogar` e `votar_enquete` sem resposta
/// programada respondem como o WhatsApp aceitando o pedido: o ID pedido, ou `NOVA1`, `NOVA2`...
/// na ordem, e a mensagem que foi enviada.
///
/// Com [`MotorFalso::travar`], `definir_presenca`, `enviar` e `parear_por_codigo` (estes dois
/// depois de gravar a chamada) não respondem nunca e `esperar_conexao` espera o prazo inteiro e
/// desiste, como o WhatsApp que não responde ou não volta.
///
/// Com [`MotorFalso::gerar_ids_em_sequencia`], `gerar_id_mensagem` sem resposta programada dá
/// IDs distintos; com [`MotorFalso::entregar_envios`], cada `enviar` aceito passa pela entrega
/// antes de responder (a borda de transporte que liga duas contas falsas no teste integrado).
#[derive(Default)]
pub struct MotorFalso {
    travados: Mutex<HashSet<&'static str>>,
    chamadas: Mutex<Vec<Chamada>>,
    respostas: Mutex<HashMap<&'static str, VecDeque<Box<dyn Any + Send>>>>,
    ganchos: Mutex<HashMap<&'static str, VecDeque<Gancho>>>,
    eco: AtomicBool,
    ids: AtomicUsize,
    enviados: Mutex<Vec<PedidoEnvio>>,
    proprio: Mutex<Option<Jid>>,
    prefixo_ids: Mutex<Option<String>>,
    ids_gerados: AtomicUsize,
    entrega: Mutex<Option<Arc<Entrega>>>,
    tocando: Mutex<HashMap<String, Jid>>,
    chamadas_voz: Mutex<Vec<Arc<ChamadaFalsa>>>,
    ids_saida: AtomicUsize,
}

/// O que a entrega devolve: a espera até a mensagem chegar ao outro lado.
pub type EsperaEntrega = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Ação que o teste roda quando o método é chamado, antes da resposta.
type Gancho = Box<dyn FnOnce() + Send>;

/// Para onde vai cada envio aceito (ver [`MotorFalso::entregar_envios`]).
type Entrega = dyn Fn(ResultadoEnvio) -> EsperaEntrega + Send + Sync;

impl MotorFalso {
    /// Programa a próxima resposta do método. O tipo é o do retorno do método na trait.
    pub fn programar<T: Send + 'static>(&self, metodo: &'static str, resposta: T) {
        self.respostas
            .lock()
            .expect("trava das respostas")
            .entry(metodo)
            .or_default()
            .push_back(Box::new(resposta));
    }

    /// As chamadas feitas até agora, em ordem.
    pub fn chamadas(&self) -> Vec<Chamada> {
        self.chamadas.lock().expect("trava das chamadas").clone()
    }

    /// Roda `gancho` na próxima chamada do método, depois de gravá-la e antes de responder.
    pub fn ao_chamar(&self, metodo: &'static str, gancho: impl FnOnce() + Send + 'static) {
        self.ganchos
            .lock()
            .expect("trava dos ganchos")
            .entry(metodo)
            .or_default()
            .push_back(Box::new(gancho));
    }

    /// O método deixa de responder (ver [`MotorFalso`]).
    pub fn travar(&self, metodo: &'static str) {
        self.travados
            .lock()
            .expect("trava dos travados")
            .insert(metodo);
    }

    fn travado(&self, metodo: &'static str) -> bool {
        self.travados
            .lock()
            .expect("trava dos travados")
            .contains(metodo)
    }

    /// Passa a aceitar os envios sem resposta programada (ver [`MotorFalso`]).
    pub fn ecoar_envios(&self) {
        self.eco.store(true, Ordering::SeqCst);
    }

    /// Troca o telefone da conta que `eu` devolve sem resposta programada.
    pub fn definir_proprio(&self, telefone: &str) {
        *self.proprio.lock().expect("trava do próprio") = Some(jid(telefone));
    }

    /// Passa a gerar os IDs de mensagem `<prefixo>1`, `<prefixo>2`... no `gerar_id_mensagem` sem
    /// resposta programada, no lugar do ID fixo: cada menu enviado ganha um ID próprio.
    pub fn gerar_ids_em_sequencia(&self, prefixo: &str) {
        *self.prefixo_ids.lock().expect("trava do prefixo") = Some(prefixo.to_owned());
    }

    /// Entrega cada envio aceito por `enviar` a `entrega` e espera a entrega terminar antes de
    /// responder, como a borda de transporte do teste integrado: quando a resposta volta, a
    /// mensagem já foi gravada do outro lado. O envio recusado não é entregue.
    pub fn entregar_envios(
        &self,
        entrega: impl Fn(ResultadoEnvio) -> EsperaEntrega + Send + Sync + 'static,
    ) {
        *self.entrega.lock().expect("trava da entrega") = Some(Arc::new(entrega));
    }

    /// Os pedidos recebidos por `enviar`, em ordem.
    pub fn enviados(&self) -> Vec<PedidoEnvio> {
        self.enviados.lock().expect("trava dos enviados").clone()
    }

    /// Uma chamada de `de` começa a tocar: `atender` e `recusar` passam a aceitá-la. Devolve o
    /// que o motor publicaria (`em` zero), para o teste entregar ao serviço como
    /// [`EventoMotor::ChamadaRecebida`](zap_motor_contrato::EventoMotor::ChamadaRecebida).
    pub fn chamar_entrada(&self, id: &str, de: Jid) -> ChamadaRecebida {
        self.tocando
            .lock()
            .expect("trava das chamadas tocando")
            .insert(id.to_owned(), de.clone());
        ChamadaRecebida {
            id: id.to_owned(),
            de,
            video: false,
            grupo: false,
            em: 0,
        }
    }

    /// A chamada atendida ou feita com esse ID.
    pub fn chamada(&self, id: &str) -> Option<Arc<ChamadaFalsa>> {
        self.chamadas_voz
            .lock()
            .expect("trava das chamadas de voz")
            .iter()
            .find(|chamada| chamada.id() == id)
            .cloned()
    }

    /// A última chamada atendida ou feita.
    pub fn ultima_chamada(&self) -> Option<Arc<ChamadaFalsa>> {
        self.chamadas_voz
            .lock()
            .expect("trava das chamadas de voz")
            .last()
            .cloned()
    }

    /// A resposta de envio aceito, no modo eco, ou o erro de método sem resposta.
    fn eco(
        &self,
        metodo: &'static str,
        para: &Jid,
        id: Option<&str>,
        mensagem: wa::Message,
    ) -> Result<ResultadoEnvio, ErroMotor> {
        if !self.eco.load(Ordering::SeqCst) {
            return sem_resposta(metodo);
        }
        let id = id.map_or_else(
            || format!("NOVA{}", self.ids.fetch_add(1, Ordering::SeqCst) + 1),
            str::to_owned,
        );
        Ok(ResultadoEnvio {
            id,
            para: para.clone(),
            remetente: jid(TELEFONE_PROPRIO),
            mensagem: Arc::new(mensagem),
        })
    }

    /// Grava a chamada e devolve a próxima resposta programada do método, ou o padrão.
    ///
    /// # Panics
    ///
    /// Quando a resposta programada não é do tipo de retorno do método: erro do próprio teste.
    fn responder<T: 'static>(
        &self,
        metodo: &'static str,
        detalhe: String,
        padrao: impl FnOnce() -> T,
    ) -> T {
        self.registrar(metodo, detalhe);
        let gancho = self
            .ganchos
            .lock()
            .expect("trava dos ganchos")
            .get_mut(metodo)
            .and_then(VecDeque::pop_front);
        if let Some(gancho) = gancho {
            gancho();
        }
        let programada = self
            .respostas
            .lock()
            .expect("trava das respostas")
            .get_mut(metodo)
            .and_then(VecDeque::pop_front);
        match programada {
            Some(resposta) => *resposta.downcast::<T>().unwrap_or_else(|_| {
                panic!(
                    "MotorFalso: a resposta programada para {metodo} não é {}",
                    std::any::type_name::<T>()
                )
            }),
            None => padrao(),
        }
    }

    /// Guarda a chamada para o teste e devolve a alça ao serviço.
    fn guardar(&self, chamada: Arc<ChamadaFalsa>) -> Box<dyn AlcaChamada> {
        self.chamadas_voz
            .lock()
            .expect("trava das chamadas de voz")
            .push(Arc::clone(&chamada));
        Box::new(AlcaFalsa(chamada))
    }

    /// Anota a chamada, na ordem em que chegou.
    fn registrar(&self, metodo: &'static str, detalhe: String) {
        self.chamadas
            .lock()
            .expect("trava das chamadas")
            .push(Chamada { metodo, detalhe });
    }
}

/// JID a partir do texto.
fn jid(texto: &str) -> Jid {
    texto.parse().expect("JID do motor falso")
}

fn nao_toca(id: &str) -> ErroMotor {
    ErroMotor::PedidoInvalido(format!("a chamada {id} não está tocando"))
}

fn sem_resposta<T>(metodo: &'static str) -> Result<T, ErroMotor> {
    Err(ErroMotor::Motor(format!(
        "MotorFalso: sem resposta programada para {metodo}"
    )))
}

#[async_trait]
impl Motor for MotorFalso {
    fn gerar_id_mensagem(&self) -> String {
        self.responder("gerar_id_mensagem", String::new(), || {
            match self
                .prefixo_ids
                .lock()
                .expect("trava do prefixo")
                .as_deref()
            {
                Some(prefixo) => {
                    let n = self.ids_gerados.fetch_add(1, Ordering::SeqCst) + 1;
                    format!("{prefixo}{n}")
                }
                None => "3EB0FALSO".to_owned(),
            }
        })
    }

    fn conectado(&self) -> bool {
        self.responder("conectado", String::new(), || true)
    }

    async fn esperar_conexao(&self, prazo: Duration) -> bool {
        if self.travado("esperar_conexao") {
            tokio::time::sleep(prazo).await;
            return self.responder("esperar_conexao", format!("{prazo:?}"), || false);
        }
        self.responder("esperar_conexao", format!("{prazo:?}"), || true)
    }

    fn eu(&self) -> Option<Jid> {
        let proprio = self.proprio.lock().expect("trava do próprio").clone();
        self.responder("eu", String::new(), || {
            proprio.or_else(|| Some(jid(TELEFONE_PROPRIO)))
        })
    }

    fn meu_lid(&self) -> Option<Jid> {
        self.responder("meu_lid", String::new(), || Some(jid(LID_PROPRIO)))
    }

    fn nome_proprio(&self) -> String {
        self.responder("nome_proprio", String::new(), String::new)
    }

    async fn parear_por_codigo(&self, telefone: &str) -> Result<String, ErroMotor> {
        if self.travado("parear_por_codigo") {
            self.registrar("parear_por_codigo", format!("{telefone:?}"));
            std::future::pending::<()>().await;
        }
        self.responder("parear_por_codigo", format!("{telefone:?}"), || {
            sem_resposta("parear_por_codigo")
        })
    }

    async fn sair(&self) -> Result<(), ErroMotor> {
        if self.travado("sair") {
            self.registrar("sair", String::new());
            std::future::pending::<()>().await;
        }
        self.responder("sair", String::new(), || Ok(()))
    }

    async fn enviar(&self, pedido: PedidoEnvio) -> Result<ResultadoEnvio, ErroMotor> {
        self.enviados
            .lock()
            .expect("trava dos enviados")
            .push(pedido.clone());
        if self.travado("enviar") {
            self.registrar("enviar", format!("{pedido:?}"));
            std::future::pending::<()>().await;
        }
        let resultado = self.responder("enviar", format!("{pedido:?}"), || {
            self.eco(
                "enviar",
                &pedido.para,
                pedido.id.as_deref(),
                pedido.mensagem,
            )
        });
        let entrega = self.entrega.lock().expect("trava da entrega").clone();
        if let (Ok(aceito), Some(entrega)) = (&resultado, entrega) {
            entrega(aceito.clone()).await;
        }
        resultado
    }

    async fn editar(
        &self,
        alvo: &RefMensagem,
        nova: wa::Message,
    ) -> Result<ResultadoEnvio, ErroMotor> {
        self.responder("editar", format!("{:?}", (alvo, &nova)), || {
            self.eco("editar", alvo.chat(), None, nova)
        })
    }

    async fn revogar(&self, alvo: &RefMensagem) -> Result<ResultadoEnvio, ErroMotor> {
        self.responder("revogar", format!("{alvo:?}"), || {
            self.eco("revogar", alvo.chat(), None, wa::Message::default())
        })
    }

    fn montar_enquete(
        &self,
        pergunta: &str,
        opcoes: &[String],
        escolhas: u32,
    ) -> Result<wa::Message, ErroMotor> {
        self.responder(
            "montar_enquete",
            format!("{:?}", (pergunta, opcoes, escolhas)),
            || sem_resposta("montar_enquete"),
        )
    }

    async fn votar_enquete(
        &self,
        enquete: &RefEnquete,
        opcoes: &[String],
    ) -> Result<ResultadoEnvio, ErroMotor> {
        self.responder("votar_enquete", format!("{:?}", (enquete, opcoes)), || {
            self.eco(
                "votar_enquete",
                enquete.mensagem.chat(),
                None,
                wa::Message::default(),
            )
        })
    }

    async fn decifrar_voto(
        &self,
        voto: &wa::message::PollUpdateMessage,
        enquete: &RefEnquete,
        eleitor: &Jid,
    ) -> Result<Vec<Vec<u8>>, ErroMotor> {
        self.responder(
            "decifrar_voto",
            format!("{:?}", (voto, enquete, eleitor)),
            || sem_resposta("decifrar_voto"),
        )
    }

    fn hash_opcao_enquete(&self, opcao: &str) -> [u8; 32] {
        self.responder("hash_opcao_enquete", format!("{opcao:?}"), || [0; 32])
    }

    async fn arquivar_conversa(
        &self,
        chat: &Jid,
        arquivar: bool,
        intervalo: Option<wa::sync_action_value::SyncActionMessageRange>,
    ) -> Result<(), ErroMotor> {
        self.responder(
            "arquivar_conversa",
            format!("{:?}", (chat, arquivar, intervalo)),
            || Ok(()),
        )
    }

    async fn fixar_conversa(&self, chat: &Jid, fixar: bool) -> Result<(), ErroMotor> {
        self.responder("fixar_conversa", format!("{:?}", (chat, fixar)), || Ok(()))
    }

    async fn silenciar_conversa(&self, chat: &Jid, silencio: Silencio) -> Result<(), ErroMotor> {
        self.responder(
            "silenciar_conversa",
            format!("{:?}", (chat, silencio)),
            || Ok(()),
        )
    }

    async fn marcar_conversa_lida(
        &self,
        chat: &Jid,
        lida: bool,
        intervalo: Option<wa::sync_action_value::SyncActionMessageRange>,
    ) -> Result<(), ErroMotor> {
        self.responder(
            "marcar_conversa_lida",
            format!("{:?}", (chat, lida, intervalo)),
            || Ok(()),
        )
    }

    async fn marcar_estrela(&self, alvo: &RefMensagem, estrela: bool) -> Result<(), ErroMotor> {
        self.responder(
            "marcar_estrela",
            format!("{:?}", (alvo, estrela)),
            || Ok(()),
        )
    }

    async fn apagar_conversa(
        &self,
        chat: &Jid,
        apagar_midia: bool,
        intervalo: Option<wa::sync_action_value::SyncActionMessageRange>,
    ) -> Result<(), ErroMotor> {
        self.responder(
            "apagar_conversa",
            format!("{:?}", (chat, apagar_midia, intervalo)),
            || Ok(()),
        )
    }

    async fn limpar_conversa(
        &self,
        chat: &Jid,
        apagar_estreladas: bool,
        apagar_midia: bool,
        intervalo: Option<wa::sync_action_value::SyncActionMessageRange>,
    ) -> Result<(), ErroMotor> {
        self.responder(
            "limpar_conversa",
            format!("{:?}", (chat, apagar_estreladas, apagar_midia, intervalo)),
            || Ok(()),
        )
    }

    async fn apagar_mensagem_para_mim(
        &self,
        alvo: &RefMensagem,
        apagar_midia: bool,
        em: Option<i64>,
    ) -> Result<(), ErroMotor> {
        self.responder(
            "apagar_mensagem_para_mim",
            format!("{:?}", (alvo, apagar_midia, em)),
            || Ok(()),
        )
    }

    async fn definir_nome(&self, nome: &str) -> Result<(), ErroMotor> {
        self.responder("definir_nome", format!("{nome:?}"), || Ok(()))
    }

    async fn manter_arquivadas(&self, manter: bool) -> Result<(), ErroMotor> {
        self.responder("manter_arquivadas", format!("{manter:?}"), || Ok(()))
    }

    async fn definir_favoritas(&self, conversas: &[Jid]) -> Result<(), ErroMotor> {
        self.responder("definir_favoritas", format!("{conversas:?}"), || Ok(()))
    }

    async fn ressincronizar_app_state(
        &self,
        colecoes: &[ColecaoAppState],
        modo: ModoRessincronizacao,
    ) -> Result<RelatorioSincronizacao, ErroMotor> {
        self.responder(
            "ressincronizar_app_state",
            format!("{:?}", (colecoes, modo)),
            || sem_resposta("ressincronizar_app_state"),
        )
    }

    async fn marcar_lidas(
        &self,
        chat: &Jid,
        remetente: Option<&Jid>,
        ids: &[String],
        tipo: TipoLeitura,
    ) -> Result<(), ErroMotor> {
        self.responder(
            "marcar_lidas",
            format!("{:?}", (chat, remetente, ids, tipo)),
            || Ok(()),
        )
    }

    async fn enviar_estado_conversa(
        &self,
        chat: &Jid,
        estado: EstadoConversa,
    ) -> Result<(), ErroMotor> {
        self.responder(
            "enviar_estado_conversa",
            format!("{:?}", (chat, estado)),
            || Ok(()),
        )
    }

    async fn definir_presenca(&self, presenca: Presenca) -> Result<(), ErroMotor> {
        if self.travado("definir_presenca") {
            std::future::pending::<()>().await;
        }
        self.responder("definir_presenca", format!("{presenca:?}"), || Ok(()))
    }

    async fn assinar_presenca(&self, jid: &Jid) -> Result<(), ErroMotor> {
        self.responder("assinar_presenca", format!("{jid:?}"), || Ok(()))
    }

    async fn buscar_foto(
        &self,
        jid: &Jid,
        tamanho: TamanhoFoto,
        id_existente: Option<&str>,
    ) -> Result<ConsultaFoto, ErroMotor> {
        self.responder(
            "buscar_foto",
            format!("{:?}", (jid, tamanho, id_existente)),
            || sem_resposta("buscar_foto"),
        )
    }

    async fn definir_foto(&self, alvo: &AlvoFoto, jpeg: Vec<u8>) -> Result<String, ErroMotor> {
        self.responder("definir_foto", format!("{:?}", (alvo, jpeg.len())), || {
            sem_resposta("definir_foto")
        })
    }

    async fn remover_foto(&self, alvo: &AlvoFoto) -> Result<(), ErroMotor> {
        self.responder("remover_foto", format!("{alvo:?}"), || Ok(()))
    }

    async fn subir_midia(
        &self,
        dados: Vec<u8>,
        tipo: TipoMidia,
    ) -> Result<MidiaEnviada, ErroMotor> {
        self.responder("subir_midia", format!("{:?}", (dados.len(), tipo)), || {
            sem_resposta("subir_midia")
        })
    }

    /// A resposta programada é um [`DownloadFalso`], não o `Result` da trait: o download falso
    /// grava o conteúdo no destino e pode esperar um portão.
    async fn baixar_midia(&self, midia: &MidiaBaixavel, destino: &Path) -> Result<u64, ErroMotor> {
        let download = self.responder("baixar_midia", format!("{:?}", (midia, destino)), || {
            DownloadFalso::falha(ErroMotor::Motor(
                "MotorFalso: sem resposta programada para baixar_midia".to_owned(),
            ))
        });
        assert!(
            !download.panico,
            "MotorFalso: pânico programado no baixar_midia"
        );
        let gravar = || {
            std::fs::write(destino, &download.conteudo)
                .map_err(|erro| ErroMotor::Motor(format!("gravando o download falso: {erro}")))
        };
        if download.resultado.is_ok() && download.gravar_antes {
            gravar()?;
        }
        if let Some(mut portao) = download.portao {
            // Portão fechado sem remetente: o teste desistiu, e o download segue.
            let _ = portao.wait_for(|aberto| *aberto).await;
        }
        if download.resultado.is_ok() && !download.gravar_antes {
            gravar()?;
        }
        download.resultado
    }

    async fn baixar_inicio(&self, midia: &MidiaBaixavel, bytes: u64) -> Result<Vec<u8>, ErroMotor> {
        self.responder("baixar_inicio", format!("{:?}", (midia, bytes)), || {
            sem_resposta("baixar_inicio")
        })
    }

    async fn reenviar_midia(
        &self,
        alvo: &RefMensagem,
        chave_midia: &[u8; 32],
    ) -> Result<String, ErroMotor> {
        self.responder(
            "reenviar_midia",
            format!("{:?}", (alvo, chave_midia)),
            || sem_resposta("reenviar_midia"),
        )
    }

    async fn buscar_grupo(&self, grupo: &Jid) -> Result<InfoGrupo, ErroMotor> {
        self.responder("buscar_grupo", format!("{grupo:?}"), || {
            sem_resposta("buscar_grupo")
        })
    }

    async fn listar_grupos(&self) -> Result<Vec<InfoGrupo>, ErroMotor> {
        self.responder("listar_grupos", String::new(), || {
            sem_resposta("listar_grupos")
        })
    }

    async fn alterar_participantes(
        &self,
        grupo: &Jid,
        participantes: &[Jid],
        mudanca: MudancaParticipantes,
    ) -> Result<Vec<ResultadoParticipante>, ErroMotor> {
        self.responder(
            "alterar_participantes",
            format!("{:?}", (grupo, participantes, mudanca)),
            || sem_resposta("alterar_participantes"),
        )
    }

    async fn definir_nome_grupo(&self, grupo: &Jid, nome: &str) -> Result<(), ErroMotor> {
        self.responder("definir_nome_grupo", format!("{:?}", (grupo, nome)), || {
            Ok(())
        })
    }

    async fn definir_descricao_grupo(
        &self,
        grupo: &Jid,
        descricao: Option<&str>,
    ) -> Result<(), ErroMotor> {
        self.responder(
            "definir_descricao_grupo",
            format!("{:?}", (grupo, descricao)),
            || Ok(()),
        )
    }

    async fn sair_do_grupo(&self, grupo: &Jid) -> Result<(), ErroMotor> {
        self.responder("sair_do_grupo", format!("{grupo:?}"), || Ok(()))
    }

    async fn criar_grupo(&self, nome: &str, participantes: &[Jid]) -> Result<InfoGrupo, ErroMotor> {
        self.responder(
            "criar_grupo",
            format!("{:?}", (nome, participantes)),
            || sem_resposta("criar_grupo"),
        )
    }

    async fn consultar_convite(&self, codigo: &str) -> Result<InfoGrupo, ErroMotor> {
        self.responder("consultar_convite", format!("{codigo:?}"), || {
            sem_resposta("consultar_convite")
        })
    }

    async fn entrar_por_convite(&self, codigo: &str) -> Result<EntradaGrupo, ErroMotor> {
        self.responder("entrar_por_convite", format!("{codigo:?}"), || {
            sem_resposta("entrar_por_convite")
        })
    }

    async fn link_de_convite(&self, grupo: &Jid, redefinir: bool) -> Result<String, ErroMotor> {
        self.responder(
            "link_de_convite",
            format!("{:?}", (grupo, redefinir)),
            || sem_resposta("link_de_convite"),
        )
    }

    async fn definir_so_admins_enviam(&self, grupo: &Jid, ligar: bool) -> Result<(), ErroMotor> {
        self.responder(
            "definir_so_admins_enviam",
            format!("{:?}", (grupo, ligar)),
            || Ok(()),
        )
    }

    async fn definir_so_admins_editam(&self, grupo: &Jid, ligar: bool) -> Result<(), ErroMotor> {
        self.responder(
            "definir_so_admins_editam",
            format!("{:?}", (grupo, ligar)),
            || Ok(()),
        )
    }

    async fn definir_aprovacao_entrada(&self, grupo: &Jid, ligar: bool) -> Result<(), ErroMotor> {
        self.responder(
            "definir_aprovacao_entrada",
            format!("{:?}", (grupo, ligar)),
            || Ok(()),
        )
    }

    async fn definir_temporizador(&self, chat: &Jid, segundos: u32) -> Result<(), ErroMotor> {
        self.responder(
            "definir_temporizador",
            format!("{:?}", (chat, segundos)),
            || Ok(()),
        )
    }

    async fn buscar_usuarios(&self, jids: &[Jid]) -> Result<Vec<InfoUsuario>, ErroMotor> {
        self.responder("buscar_usuarios", format!("{jids:?}"), || {
            sem_resposta("buscar_usuarios")
        })
    }

    async fn numeros_no_whatsapp(
        &self,
        telefones: &[Jid],
    ) -> Result<Vec<ResultadoNumero>, ErroMotor> {
        self.responder("numeros_no_whatsapp", format!("{telefones:?}"), || {
            sem_resposta("numeros_no_whatsapp")
        })
    }

    async fn lista_de_bloqueio(&self) -> Result<Vec<Jid>, ErroMotor> {
        self.responder("lista_de_bloqueio", String::new(), || {
            sem_resposta("lista_de_bloqueio")
        })
    }

    async fn bloquear(&self, jid: &Jid, bloquear: bool) -> Result<(), ErroMotor> {
        self.responder("bloquear", format!("{:?}", (jid, bloquear)), || Ok(()))
    }

    async fn definir_recado(&self, texto: &str) -> Result<(), ErroMotor> {
        self.responder("definir_recado", format!("{texto:?}"), || Ok(()))
    }

    async fn buscar_privacidade(&self) -> Result<Vec<ConfiguracaoPrivacidade>, ErroMotor> {
        self.responder("buscar_privacidade", String::new(), || {
            sem_resposta("buscar_privacidade")
        })
    }

    async fn definir_privacidade(
        &self,
        categoria: &CategoriaPrivacidade,
        valor: &str,
    ) -> Result<(), ErroMotor> {
        self.responder(
            "definir_privacidade",
            format!("{:?}", (categoria, valor)),
            || Ok(()),
        )
    }

    async fn listar_canais(&self) -> Result<Vec<InfoCanal>, ErroMotor> {
        self.responder("listar_canais", String::new(), || {
            sem_resposta("listar_canais")
        })
    }

    async fn par_lid(&self, jid: &Jid) -> Result<Option<ParLidTelefone>, ErroMotor> {
        self.responder("par_lid", format!("{jid:?}"), || sem_resposta("par_lid"))
    }

    async fn pedir_mensagens_antigas(
        &self,
        mais_antiga: &RefMensagem,
        em_segundos: i64,
        quantidade: i32,
    ) -> Result<String, ErroMotor> {
        self.responder(
            "pedir_mensagens_antigas",
            format!("{:?}", (mais_antiga, em_segundos, quantidade)),
            || sem_resposta("pedir_mensagens_antigas"),
        )
    }

    /// Só atende a chamada que [`MotorFalso::chamar_entrada`] pôs para tocar. A falha programada
    /// é um `Result<(), ErroMotor>`.
    async fn atender(
        &self,
        id: &str,
        audio: CanaisAudio,
        video: Option<CanaisVideo>,
    ) -> Result<Box<dyn AlcaChamada>, ErroMotor> {
        self.responder::<Result<(), ErroMotor>>("atender", format!("{id:?}"), || Ok(()))?;
        let de = self
            .tocando
            .lock()
            .expect("trava das chamadas tocando")
            .remove(id)
            .ok_or_else(|| nao_toca(id))?;
        Ok(self.guardar(ChamadaFalsa::nova(id.to_owned(), de, false, audio, video)))
    }

    async fn recusar(&self, id: &str) -> Result<(), ErroMotor> {
        self.responder("recusar", format!("{id:?}"), || {
            self.tocando
                .lock()
                .expect("trava das chamadas tocando")
                .remove(id)
                .map(drop)
                .ok_or_else(|| nao_toca(id))
        })
    }

    /// Os IDs saem `SAIDA1`, `SAIDA2`... A falha programada é um `Result<(), ErroMotor>`.
    async fn ligar(
        &self,
        para: &Jid,
        audio: CanaisAudio,
        video: Option<CanaisVideo>,
    ) -> Result<Box<dyn AlcaChamada>, ErroMotor> {
        self.responder::<Result<(), ErroMotor>>("ligar", format!("{para:?}"), || Ok(()))?;
        let id = format!("SAIDA{}", self.ids_saida.fetch_add(1, Ordering::SeqCst) + 1);
        Ok(self.guardar(ChamadaFalsa::nova(id, para.clone(), true, audio, video)))
    }
}
