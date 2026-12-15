//! Automação da conta guardada em `meta`, isolada por banco.

use zap_api::Automacao;
use zap_historico::Historico;
use zap_regras::contas;

use crate::apoio::{CHAVE, abrir_teste};

#[test]
fn automacao_persiste_isolada_por_banco() {
    let agentes = abrir_teste();
    let pessoal = abrir_teste();
    let c = Automacao {
        silenciar_arquivar: true,
        permitidas: vec!["5511999999999".to_owned()],
    };
    agentes.db.salvar_automacao(&c).expect("salvar");
    let leitura = Historico::abrir_leitura(&agentes.caminho, &CHAVE).expect("abrir_leitura");
    let obtida = leitura.automacao().expect("automacao");
    assert!(
        !contas::arquivar(&obtida, "5511999999999@s.whatsapp.net")
            && contas::arquivar(&obtida, "123@g.us"),
        "configuração perdida: {obtida:?}"
    );
    let outro = pessoal.db.automacao().expect("automacao");
    assert!(
        !outro.silenciar_arquivar && outro.permitidas.is_empty(),
        "a configuração vazou para a conta pessoal: {outro:?}"
    );
}
