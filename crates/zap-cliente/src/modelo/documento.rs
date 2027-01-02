//! O documento no balão como no WhatsApp Web: a extensão, o ícone do tipo e se tem prévia
//! (módulos `WAWebDocumentFileIcon` e `WAWebMimeTypes`).

/// A folha colorida do tipo do arquivo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Folha {
    Word,
    Pdf,
    Ppt,
    Xls,
    Texto,
    Csv,
    Keynote,
    Geral,
    SemExtensao,
}

/// Tipos que o WhatsApp conhece: o `mime`, a extensão e a folha.
const TIPOS: &[(&str, &str, Folha)] = &[
    ("application/pdf", "pdf", Folha::Pdf),
    ("application/msword", "doc", Folha::Word),
    (
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "docx",
        Folha::Word,
    ),
    ("application/vnd.ms-excel", "xls", Folha::Xls),
    (
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "xlsx",
        Folha::Xls,
    ),
    ("application/vnd.ms-powerpoint", "ppt", Folha::Ppt),
    (
        "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        "pptx",
        Folha::Ppt,
    ),
    ("text/plain", "txt", Folha::Texto),
    ("text/rtf", "rtf", Folha::Texto),
    ("text/csv", "csv", Folha::Csv),
    ("application/x-iwork-keynote-sffkey", "key", Folha::Keynote),
];

/// A extensão em minúsculas: a do nome do arquivo ou, sem ela, a do `mime` conhecido.
pub(crate) fn extensao(nome: &str, mime: &str) -> String {
    let do_nome = nome
        .rsplit_once('.')
        .filter(|(base, ext)| !base.is_empty() && !ext.is_empty() && !ext.contains(' '))
        .map(|(_, ext)| ext.to_lowercase());
    do_nome.unwrap_or_else(|| {
        TIPOS
            .iter()
            .find(|(m, ..)| *m == mime)
            .map(|(_, ext, _)| (*ext).to_owned())
            .unwrap_or_default()
    })
}

/// A folha e o que vai escrito nela (vazio nas que já trazem o desenho).
pub(crate) fn folha(nome: &str, mime: &str) -> (Folha, String) {
    let ext = extensao(nome, mime);
    if ext.is_empty() {
        return (Folha::SemExtensao, String::new());
    }
    let tipo = TIPOS
        .iter()
        .find(|(_, conhecida, _)| *conhecida == ext)
        .map_or(Folha::Geral, |(.., tipo)| *tipo);
    let letra = match tipo {
        Folha::Pdf => "PDF".to_owned(),
        Folha::Word => "W".to_owned(),
        Folha::Xls => "X".to_owned(),
        Folha::Ppt => "P".to_owned(),
        Folha::Geral => ext.chars().take(3).collect::<String>().to_uppercase(),
        Folha::Texto | Folha::Csv | Folha::Keynote | Folha::SemExtensao => String::new(),
    };
    (tipo, letra)
}

/// PDF, que abre dentro da janela.
pub(crate) fn e_pdf(nome: &str, mime: &str) -> bool {
    folha(nome, mime).0 == Folha::Pdf
}

/// Documento com páginas, que mostra a prévia em cima do nome.
pub(crate) fn tem_previa(nome: &str, mime: &str) -> bool {
    matches!(
        folha(nome, mime).0,
        Folha::Pdf | Folha::Word | Folha::Xls | Folha::Ppt
    )
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn extensao_do_nome_ou_do_tipo() {
        assert_eq!(extensao("Nota.PDF", "application/pdf"), "pdf");
        assert_eq!(extensao("contrato", "application/msword"), "doc");
        assert_eq!(extensao("backup.tar.gz", "application/gzip"), "gz");
        assert_eq!(extensao("sem ponto", "application/octet-stream"), "");
        assert_eq!(extensao(".config", "application/octet-stream"), "");
    }

    #[test]
    fn folha_e_letra_por_tipo() {
        assert_eq!(
            folha("nota.pdf", "application/pdf"),
            (Folha::Pdf, "PDF".into())
        );
        // O nome vale mais que o tipo genérico que alguns aparelhos mandam.
        assert_eq!(
            folha("planilha.xlsx", "application/octet-stream"),
            (Folha::Xls, "X".into())
        );
        assert_eq!(
            folha("texto.docx", "application/octet-stream"),
            (Folha::Word, "W".into())
        );
        assert_eq!(
            folha("leia.txt", "text/plain"),
            (Folha::Texto, String::new())
        );
        assert_eq!(
            folha("pacote.torrent", "application/octet-stream"),
            (Folha::Geral, "TOR".into())
        );
        assert_eq!(
            folha("arquivo", "application/octet-stream"),
            (Folha::SemExtensao, String::new())
        );
    }

    #[test]
    fn pdf_pelo_nome_ou_pelo_tipo() {
        assert!(e_pdf("Exame.PDF", "application/octet-stream"));
        assert!(e_pdf("exame", "application/pdf"));
        assert!(!e_pdf("exame.docx", "application/octet-stream"));
    }

    #[test]
    fn previa_so_de_pdf_e_office() {
        assert!(tem_previa("nota.pdf", "application/pdf"));
        assert!(tem_previa("slides.pptx", "application/octet-stream"));
        assert!(!tem_previa("leia.txt", "text/plain"));
        assert!(!tem_previa("dados.zip", "application/zip"));
    }
}
