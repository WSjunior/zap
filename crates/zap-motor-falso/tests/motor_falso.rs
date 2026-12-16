//! O motor falso: grava as chamadas e devolve as respostas programadas.

use std::sync::Arc;
use std::time::Duration;

use wacore_binary::Jid;
use waproto::whatsapp as wa;

use zap_motor_contrato::{
    ConsultaFoto, ErroMotor, Motor, PedidoEnvio, ResultadoEnvio, TamanhoFoto,
};
use zap_motor_falso::MotorFalso;

fn contato() -> Jid {
    "5562900000001@s.whatsapp.net"
        .parse()
        .expect("JID de contato")
}

fn texto(conteudo: &str) -> wa::Message {
    let mut mensagem = wa::Message::default();
    mensagem.conversation = Some(conteudo.to_owned());
    mensagem
}

#[tokio::test]
async fn envio_devolve_a_resposta_programada_e_fica_gravado() {
    let falso = Arc::new(MotorFalso::default());
    let enviado = ResultadoEnvio {
        id: "3EB0TESTE".to_owned(),
        para: contato(),
        remetente: "100000000000000@lid".parse().expect("JID @lid"),
        mensagem: Arc::new(texto("oi")),
    };
    falso.programar::<Result<ResultadoEnvio, ErroMotor>>("enviar", Ok(enviado.clone()));
    let motor: Arc<dyn Motor> = falso.clone();

    let resultado = motor
        .enviar(PedidoEnvio::new(contato(), texto("oi")).com_id("3EB0TESTE"))
        .await;

    assert_eq!(resultado, Ok(enviado));
    let chamadas = falso.chamadas();
    assert_eq!(
        chamadas.iter().map(|c| c.metodo).collect::<Vec<_>>(),
        ["enviar"]
    );
    assert!(
        chamadas[0].detalhe.contains("3EB0TESTE"),
        "o ID pedido fica no registro: {chamadas:?}"
    );
}

#[tokio::test]
async fn respostas_saem_na_ordem_e_depois_vem_o_padrao() {
    let falso = MotorFalso::default();
    falso.programar::<Result<ConsultaFoto, ErroMotor>>(
        "buscar_foto",
        Err(ErroMotor::FotoNaoDefinida),
    );
    falso.programar::<Result<ConsultaFoto, ErroMotor>>("buscar_foto", Ok(ConsultaFoto::Inalterada));
    falso.programar::<bool>("conectado", false);

    let primeira = falso
        .buscar_foto(&contato(), TamanhoFoto::Previa, None)
        .await;
    let segunda = falso
        .buscar_foto(&contato(), TamanhoFoto::Previa, Some("123"))
        .await;
    let terceira = falso
        .buscar_foto(&contato(), TamanhoFoto::Previa, None)
        .await;

    assert_eq!(primeira, Err(ErroMotor::FotoNaoDefinida));
    assert_eq!(segunda, Ok(ConsultaFoto::Inalterada));
    assert!(
        matches!(terceira, Err(ErroMotor::Motor(ref m)) if m.contains("buscar_foto")),
        "sem resposta programada, o erro diz o método: {terceira:?}"
    );
    assert_eq!(
        (falso.conectado(), falso.conectado()),
        (false, true),
        "a leitura direta usa a resposta programada e depois o padrão"
    );
    assert_eq!(
        falso.fixar_conversa(&contato(), true).await,
        Ok(()),
        "ação sem retorno dá certo por padrão"
    );
    assert_eq!(
        falso.chamadas().len(),
        6,
        "cada chamada fica gravada, inclusive as de leitura direta"
    );
}

#[test]
fn conta_do_motor_falso_tem_telefone_e_lid_da_mesma_conta() {
    let falso = MotorFalso::default();

    let telefone = falso.eu().expect("telefone da conta");
    let lid = falso.meu_lid().expect("@lid da conta");

    assert_eq!(
        (telefone.to_string(), lid.to_string()),
        (
            "5562900000000@s.whatsapp.net".to_owned(),
            "100000000000000@lid".to_owned()
        )
    );
    assert_eq!(
        falso.eu(),
        Some(telefone),
        "a leitura direta repete o mesmo valor"
    );
}

#[tokio::test]
async fn eco_aceita_os_envios_com_ids_na_ordem_e_guarda_o_pedido() {
    let falso = MotorFalso::default();
    falso.ecoar_envios();

    let primeiro = falso
        .enviar(PedidoEnvio::new(contato(), texto("um")))
        .await
        .expect("eco");
    let segundo = falso
        .enviar(PedidoEnvio::new(contato(), texto("dois")).com_id("MEU"))
        .await
        .expect("eco");
    let terceiro = falso
        .enviar(PedidoEnvio::new(contato(), texto("três")))
        .await
        .expect("eco");

    assert_eq!(
        [
            primeiro.id.as_str(),
            segundo.id.as_str(),
            terceiro.id.as_str()
        ],
        ["NOVA1", "MEU", "NOVA2"]
    );
    assert_eq!(primeiro.mensagem.conversation.as_deref(), Some("um"));
    assert_eq!(
        falso
            .enviados()
            .iter()
            .map(|p| p.mensagem.conversation.clone().unwrap_or_default())
            .collect::<Vec<_>>(),
        ["um", "dois", "três"]
    );
}

#[tokio::test]
async fn sem_eco_o_envio_sem_resposta_continua_erro() {
    let falso = MotorFalso::default();

    let resultado = falso.enviar(PedidoEnvio::new(contato(), texto("oi"))).await;

    assert!(
        matches!(resultado, Err(ErroMotor::Motor(_))),
        "{resultado:?}"
    );
}

#[tokio::test]
async fn gancho_roda_uma_vez_na_chamada_do_metodo() {
    let falso = MotorFalso::default();
    let rodou = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let contador = Arc::clone(&rodou);
    falso.ao_chamar("enviar_estado_conversa", move || {
        contador.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    });

    for _ in 0..2 {
        falso
            .enviar_estado_conversa(&contato(), zap_motor_contrato::EstadoConversa::Digitando)
            .await
            .expect("estado");
    }

    assert_eq!(rodou.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[test]
fn proprio_definido_troca_o_eu_e_a_resposta_programada_ainda_vence() {
    let motor = MotorFalso::default();
    motor.definir_proprio("5511900000001@s.whatsapp.net");

    assert_eq!(
        motor.eu().map(|j| j.to_string()).as_deref(),
        Some("5511900000001@s.whatsapp.net")
    );
    motor.programar("eu", None::<Jid>);
    assert_eq!(motor.eu(), None, "a resposta programada vence");
    assert_eq!(
        motor.eu().map(|j| j.to_string()).as_deref(),
        Some("5511900000001@s.whatsapp.net"),
        "depois volta ao próprio definido"
    );
}

#[tokio::test(start_paused = true)]
async fn travado_nao_responde_e_a_espera_da_conexao_vence_o_prazo() {
    let falso = MotorFalso::default();
    falso.travar("definir_presenca");
    falso.travar("esperar_conexao");

    let presenca = tokio::time::timeout(
        Duration::from_secs(3600),
        falso.definir_presenca(zap_motor_contrato::Presenca::Disponivel),
    )
    .await;
    let inicio = tokio::time::Instant::now();
    let conexao = falso.esperar_conexao(Duration::from_secs(60)).await;

    assert!(presenca.is_err(), "a presença travada respondeu");
    assert!(!conexao, "a conexão travada voltou");
    assert_eq!(inicio.elapsed(), Duration::from_secs(60));
}

#[tokio::test(start_paused = true)]
async fn travado_nao_gera_o_codigo_de_pareamento() {
    let falso = MotorFalso::default();
    falso.programar(
        "parear_por_codigo",
        Ok::<_, ErroMotor>("ABCD-1234".to_owned()),
    );
    falso.travar("parear_por_codigo");

    let codigo = tokio::time::timeout(
        Duration::from_secs(3600),
        falso.parear_por_codigo("5562999999999"),
    )
    .await;

    assert!(
        codigo.is_err(),
        "o pareamento travado respondeu: {codigo:?}"
    );
    assert_eq!(
        falso
            .chamadas()
            .iter()
            .map(|chamada| chamada.metodo)
            .collect::<Vec<_>>(),
        ["parear_por_codigo"],
        "a chamada fica gravada"
    );
}

#[test]
fn ids_em_sequencia_no_gerar_id_mensagem_e_a_resposta_programada_ainda_vence() {
    let falso = MotorFalso::default();
    assert_eq!(
        falso.gerar_id_mensagem(),
        "3EB0FALSO",
        "o padrão sem sequência"
    );
    falso.gerar_ids_em_sequencia("MENU-");
    falso.programar("gerar_id_mensagem", "PROGRAMADO".to_owned());

    let ids: Vec<String> = (0..3).map(|_| falso.gerar_id_mensagem()).collect();

    assert_eq!(ids, ["PROGRAMADO", "MENU-1", "MENU-2"]);
}

#[tokio::test]
async fn entrega_recebe_o_envio_aceito_antes_da_resposta_e_nunca_o_recusado() {
    let falso = MotorFalso::default();
    falso.ecoar_envios();
    let entregues = Arc::new(std::sync::Mutex::new(Vec::<ResultadoEnvio>::new()));
    let destino = Arc::clone(&entregues);
    falso.entregar_envios(move |resultado| {
        let destino = Arc::clone(&destino);
        Box::pin(async move {
            destino.lock().expect("trava dos entregues").push(resultado);
        })
    });
    falso.programar::<Result<ResultadoEnvio, ErroMotor>>(
        "enviar",
        Err(ErroMotor::Motor("recusado".to_owned())),
    );

    let recusado = falso
        .enviar(PedidoEnvio::new(contato(), texto("não")))
        .await;
    let aceito = falso
        .enviar(PedidoEnvio::new(contato(), texto("sim")).com_id("ID-1"))
        .await
        .expect("eco");

    assert!(recusado.is_err(), "{recusado:?}");
    let entregues = entregues.lock().expect("trava dos entregues").clone();
    assert_eq!(
        entregues,
        [aceito],
        "só o envio aceito, já entregue na volta"
    );
    assert_eq!(entregues[0].id, "ID-1");
}

fn canais_de_teste() -> (
    zap_motor_contrato::CanaisAudio,
    async_channel::Sender<Vec<i16>>,
    async_channel::Receiver<Vec<i16>>,
) {
    let (microfone_tx, microfone_rx) = async_channel::bounded(5);
    let (alto_tx, alto_rx) = async_channel::bounded(zap_motor_contrato::PEDACOS_NO_ALTO_FALANTE);
    let canais = zap_motor_contrato::CanaisAudio {
        microfone: microfone_rx,
        alto_falante: alto_tx,
    };
    (canais, microfone_tx, alto_rx)
}

#[tokio::test]
async fn chamada_entrada_atendida_liga_o_audio_e_grava_mudo_e_desligar() {
    use zap_motor_contrato::{EventoChamada, MotivoFim};

    let falso = MotorFalso::default();
    let recebida = falso.chamar_entrada("CHAMADA1", contato());
    assert_eq!(recebida.id, "CHAMADA1");
    assert_eq!(recebida.de, contato());
    let (canais, microfone, alto_falante) = canais_de_teste();

    let alca = falso
        .atender("CHAMADA1", canais, None)
        .await
        .expect("atender");
    let chamada = falso.chamada("CHAMADA1").expect("chamada registrada");
    assert!(!chamada.saida());
    assert_eq!(chamada.com(), &contato());

    microfone.send(vec![7; 960]).await.expect("microfone");
    assert_eq!(
        chamada.microfone().recv().await.expect("quadro"),
        vec![7; 960]
    );
    chamada
        .alto_falante()
        .send(vec![3; 320])
        .await
        .expect("fala");
    assert_eq!(alto_falante.recv().await.expect("pedaço"), vec![3; 320]);

    chamada.conectar();
    assert_eq!(alca.eventos().recv().await, Ok(EventoChamada::Conectada));
    alca.mudo(true).await.expect("mudo");
    assert!(chamada.mudo());

    alca.desligar().await;
    assert!(chamada.desligada());
    assert_eq!(
        alca.eventos().recv().await,
        Ok(EventoChamada::Encerrada(MotivoFim::Desligou))
    );
    assert!(alca.eventos().recv().await.is_err(), "nada depois do fim");
    assert!(
        matches!(alca.mudo(false).await, Err(ErroMotor::PedidoInvalido(_))),
        "mudo depois do fim"
    );
}

#[tokio::test]
async fn chamada_entrada_que_nao_toca_nao_atende_nem_recusa() {
    let falso = MotorFalso::default();
    let (canais, _microfone, _alto) = canais_de_teste();

    assert!(matches!(
        falso.atender("NENHUMA", canais, None).await,
        Err(ErroMotor::PedidoInvalido(_))
    ));
    assert!(matches!(
        falso.recusar("NENHUMA").await,
        Err(ErroMotor::PedidoInvalido(_))
    ));
}

#[tokio::test]
async fn chamada_entrada_recusada_para_de_tocar() {
    let falso = MotorFalso::default();
    falso.chamar_entrada("CHAMADA1", contato());

    falso.recusar("CHAMADA1").await.expect("recusar");

    let (canais, _microfone, _alto) = canais_de_teste();
    assert!(falso.atender("CHAMADA1", canais, None).await.is_err());
    assert!(falso.chamada("CHAMADA1").is_none());
}

#[tokio::test]
async fn chamada_entrada_com_falha_programada_no_atender_devolve_o_erro() {
    let falso = MotorFalso::default();
    falso.chamar_entrada("CHAMADA1", contato());
    falso.programar::<Result<(), ErroMotor>>("atender", Err(ErroMotor::Desconectado));
    let (canais, _microfone, _alto) = canais_de_teste();

    assert!(matches!(
        falso.atender("CHAMADA1", canais, None).await,
        Err(ErroMotor::Desconectado)
    ));
    falso
        .recusar("CHAMADA1")
        .await
        .expect("a chamada continua tocando depois da falha");
}

#[tokio::test]
async fn chamada_saida_ganha_id_em_sequencia_e_acaba_do_outro_lado() {
    use zap_motor_contrato::{EventoChamada, MotivoFim};

    let falso = MotorFalso::default();
    let (canais, _microfone, _alto) = canais_de_teste();

    let alca = falso.ligar(&contato(), canais, None).await.expect("ligar");
    assert_eq!(alca.id(), "SAIDA1");
    let chamada = falso.ultima_chamada().expect("chamada registrada");
    assert!(chamada.saida());
    assert_eq!(chamada.com(), &contato());

    chamada.encerrar(MotivoFim::Recusada);
    chamada.encerrar(MotivoFim::Queda);
    assert_eq!(
        alca.eventos().recv().await,
        Ok(EventoChamada::Encerrada(MotivoFim::Recusada))
    );
    assert!(alca.eventos().recv().await.is_err(), "um fim só");
    assert!(!chamada.desligada(), "quem acabou foi o outro lado");
}

fn video_de_teste() -> (
    zap_motor_contrato::CanaisVideo,
    async_channel::Sender<zap_motor_contrato::QuadroCamera>,
    async_channel::Receiver<zap_motor_contrato::QuadroRecebido>,
) {
    let (camera_tx, camera_rx) = async_channel::bounded(4);
    let (tela_tx, tela_rx) = async_channel::bounded(4);
    let video = zap_motor_contrato::CanaisVideo {
        camera: camera_rx,
        quadros_por_segundo: 20,
        tela: tela_tx,
    };
    (video, camera_tx, tela_rx)
}

#[tokio::test]
async fn chamada_de_video_leva_a_camera_liga_desliga_e_conta_quadros_chave() {
    use zap_motor_contrato::{EventoChamada, QuadroCamera, QuadroRecebido};

    let falso = MotorFalso::default();
    falso.chamar_entrada("CHAMADA1", contato());
    let (canais, _microfone, _alto_falante) = canais_de_teste();
    let (video, camera, tela) = video_de_teste();

    let alca = falso
        .atender("CHAMADA1", canais, Some(video))
        .await
        .expect("atender");
    let chamada = falso.chamada("CHAMADA1").expect("chamada registrada");
    let quadro = QuadroCamera {
        dados: vec![0, 0, 0, 1, 0x65],
        tempo: 4500,
    };
    camera.send(quadro.clone()).await.expect("câmera");
    let levado = chamada.video().expect("câmera ligada");
    assert_eq!(levado.camera.recv().await.expect("quadro"), quadro);
    let recebido = QuadroRecebido {
        dados: vec![0, 0, 0, 1, 0x67],
        chave: true,
        orientacao: 1,
    };
    levado.tela.send(recebido.clone()).await.expect("tela");
    assert_eq!(tela.recv().await.expect("quadro do outro lado"), recebido);

    alca.desligar_camera().await.expect("desligar câmera");
    assert!(chamada.video().is_none());
    let (de_novo, _, _) = video_de_teste();
    alca.ligar_camera(de_novo).await.expect("ligar câmera");
    assert!(chamada.video().is_some());

    alca.pedir_quadro_chave();
    alca.pedir_quadro_chave();
    assert_eq!(chamada.pedidos_de_quadro_chave(), 2);

    chamada.publicar(EventoChamada::VideoDoOutroLado(false));
    assert_eq!(
        alca.eventos().recv().await.expect("evento"),
        EventoChamada::VideoDoOutroLado(false)
    );
}
