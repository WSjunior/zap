//! Mensagem gravada com o bruto e o estado no esquema atual (a migração do banco v2 fica no
//! `src/esquema.rs`, porque monta o banco v2 com as DDL internas).

use crate::apoio::{abrir_teste, linha, msg};

#[test]
fn salvar_mensagem_com_bruto_e_estado() {
    let b = abrir_teste();
    let mut m = msg("A1", "oi");
    m.de_mim = true;
    m.estado = "enviada".to_owned();
    m.bruto = vec![1, 2, 3];
    b.db.salvar_mensagem(&m).expect("salvar");
    assert_eq!(
        linha(
            &b.db,
            "SELECT estado, hex(bruto) FROM mensagens WHERE id = 'A1'"
        ),
        ["enviada", "010203"]
    );
}
