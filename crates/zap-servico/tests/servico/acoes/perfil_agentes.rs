//! Foto de perfil da conta dos agentes pelo socket.

use std::io::Cursor;
use std::path::Path;
use std::sync::{Arc, Mutex};

use zap_motor_contrato::{AlvoFoto, ConsultaFoto, ErroMotor, InfoFoto};
use zap_servico::{BaixadorFoto, ErroAcao, ErroBaixarFoto, PerfilAgentes};

use super::AmbienteAcoes;

/// O CDN falso: devolve a foto guardada ou falha, e anota as URLs pedidas.
#[derive(Default)]
struct CdnFalso {
    foto: Option<Vec<u8>>,
    urls: Mutex<Vec<String>>,
}

impl BaixadorFoto for CdnFalso {
    fn baixar(&self, url: &str, _limite: u64) -> Result<Vec<u8>, ErroBaixarFoto> {
        self.urls
            .lock()
            .expect("trava das URLs")
            .push(url.to_owned());
        self.foto
            .clone()
            .ok_or_else(|| ErroBaixarFoto::Rede("URL inválida".to_owned()))
    }
}

/// Um JPEG quadrado e preto de `lado` pixels.
fn jpeg(lado: u32) -> Vec<u8> {
    let imagem = image::RgbImage::new(lado, lado);
    let mut saida = Cursor::new(Vec::new());
    imagem
        .write_to(&mut saida, image::ImageFormat::Jpeg)
        .expect("gerar JPEG");
    saida.into_inner()
}

fn encontrada(id: &str) -> Result<ConsultaFoto, ErroMotor> {
    Ok(ConsultaFoto::Encontrada(InfoFoto {
        id: id.to_owned(),
        url: "https://pps.whatsapp.net/foto".to_owned(),
        direct_path: None,
    }))
}

fn sem_foto() -> Result<ConsultaFoto, ErroMotor> {
    Err(ErroMotor::FotoNaoDefinida)
}

fn perfil(ambiente: &AmbienteAcoes, pasta: &Path, cdn: CdnFalso) -> PerfilAgentes {
    PerfilAgentes::novo(ambiente.servico.clone(), pasta.to_path_buf()).com_baixador(Arc::new(cdn))
}

fn arquivos(pasta: &Path) -> Vec<std::path::PathBuf> {
    match std::fs::read_dir(pasta) {
        Ok(entradas) => entradas
            .map(|e| e.expect("entrada da pasta").path())
            .collect(),
        Err(_) => Vec::new(),
    }
}

#[tokio::test]
async fn perfil_guardas_e_falhas() {
    for caso in [
        "invalid JPEG",
        "server rejects",
        "remote ID mismatch",
        "backup unavailable",
    ] {
        let ambiente = AmbienteAcoes::novo();
        let pasta = tempfile::tempdir().expect("pasta dos backups");
        let cdn = CdnFalso::default();
        let mut dados = jpeg(96);
        match caso {
            "invalid JPEG" => dados = b"no".to_vec(),
            "server rejects" => {
                ambiente.motor.programar("buscar_foto", sem_foto());
                ambiente.motor.programar(
                    "definir_foto",
                    Err::<String, _>(ErroMotor::Servidor {
                        codigo: 406,
                        texto: "rejected".to_owned(),
                    }),
                );
            }
            "remote ID mismatch" => {
                ambiente.motor.programar("buscar_foto", sem_foto());
                ambiente
                    .motor
                    .programar("definir_foto", Ok::<_, ErroMotor>("new".to_owned()));
                ambiente
                    .motor
                    .programar("buscar_foto", encontrada("different"));
            }
            _ => ambiente.motor.programar("buscar_foto", encontrada("old")),
        }
        let perfil = perfil(&ambiente, pasta.path(), cdn);

        let r = perfil.trocar_foto(dados).await;

        match caso {
            "invalid JPEG" => assert!(matches!(r, Err(ErroAcao::Invalido(_))), "{caso}: {r:?}"),
            _ => assert!(
                matches!(r, Err(ErroAcao::Motor(_) | ErroAcao::Disco(_))),
                "{caso}: {r:?}"
            ),
        }
        if matches!(caso, "invalid JPEG" | "backup unavailable") {
            assert!(
                ambiente.chamadas("definir_foto").is_empty(),
                "{caso}: troca sem as guardas"
            );
        }
    }
}

#[tokio::test]
async fn perfil_leitura_sem_foto() {
    let ambiente = AmbienteAcoes::novo();
    let pasta = tempfile::tempdir().expect("pasta dos backups");
    ambiente.motor.programar("buscar_foto", sem_foto());

    let foto = perfil(&ambiente, pasta.path(), CdnFalso::default())
        .foto()
        .await
        .expect("leitura");

    assert!(foto.is_none(), "{foto:?}");
}

#[tokio::test]
async fn perfil_leitura_traz_id_e_jpeg() {
    let ambiente = AmbienteAcoes::novo();
    let pasta = tempfile::tempdir().expect("pasta dos backups");
    ambiente.motor.programar("buscar_foto", encontrada("atual"));
    let cdn = CdnFalso {
        foto: Some(b"foto atual".to_vec()),
        ..CdnFalso::default()
    };

    let foto = perfil(&ambiente, pasta.path(), cdn)
        .foto()
        .await
        .expect("leitura")
        .expect("com foto");

    assert_eq!(foto.id, "atual");
    assert_eq!(foto.jpeg, b"foto atual");
}

#[tokio::test]
async fn perfil_sem_foto_anterior_nao_inventa_backup() {
    let ambiente = AmbienteAcoes::novo();
    let pasta = tempfile::tempdir().expect("pasta dos backups");
    ambiente.motor.programar("buscar_foto", sem_foto());
    ambiente
        .motor
        .programar("definir_foto", Ok::<_, ErroMotor>("new".to_owned()));
    ambiente.motor.programar("buscar_foto", encontrada("new"));

    let salva = perfil(&ambiente, pasta.path(), CdnFalso::default())
        .trocar_foto(jpeg(96))
        .await
        .expect("troca");

    assert_eq!(salva.id, "new");
    assert!(salva.verificado);
    assert_eq!(salva.backup, "");
    assert!(arquivos(pasta.path()).is_empty());
}

#[tokio::test]
async fn perfil_atualiza_somente_proprio_com_backup_e_verificacao() {
    let ambiente = AmbienteAcoes::novo();
    let pasta = tempfile::tempdir().expect("pasta dos backups");
    let backups = pasta.path().join("perfil-backups");
    ambiente.motor.programar("buscar_foto", encontrada("old"));
    ambiente
        .motor
        .programar("definir_foto", Ok::<_, ErroMotor>("new".to_owned()));
    ambiente.motor.programar("buscar_foto", encontrada("new"));
    let cdn = CdnFalso {
        foto: Some(b"old photo".to_vec()),
        ..CdnFalso::default()
    };
    let dados = jpeg(640);

    let salva = perfil(&ambiente, &backups, cdn)
        .trocar_foto(dados.clone())
        .await
        .expect("troca");

    assert_eq!(
        ambiente.chamadas("definir_foto"),
        vec![format!("{:?}", (AlvoFoto::Propria, dados.len()))],
        "a troca é só da própria conta, com a imagem recebida"
    );
    let salvos = arquivos(&backups);
    assert_eq!(salvos.len(), 1, "backups: {salvos:?}");
    assert_eq!(salva.backup, salvos[0].to_string_lossy());
    assert_eq!(std::fs::read(&salvos[0]).expect("ler backup"), b"old photo");
}
