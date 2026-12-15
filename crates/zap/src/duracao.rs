//! Durações como `30s`, `2m`, `1h30m` e `500ms`, o formato das flags `--espera`.

use std::time::Duration;

use crate::texto::citar;

/// Lê a duração. A negativa vale zero: a espera do socket com valor negativo tenta conectar uma
/// vez, como a espera zero.
///
/// # Errors
///
/// O texto do erro (`time: invalid duration "x"`, `time: missing unit in duration "1"`, `time:
/// unknown unit "d" in duration "1d"`).
pub(crate) fn analisar(texto: &str) -> Result<Duration, String> {
    let invalida = || format!("time: invalid duration {}", citar(texto));
    let (negativa, mut resto) = match texto.as_bytes().first() {
        Some(b'-') => (true, &texto[1..]),
        Some(b'+') => (false, &texto[1..]),
        _ => (false, texto),
    };
    if resto == "0" {
        return Ok(Duration::ZERO);
    }
    if resto.is_empty() {
        return Err(invalida());
    }
    let mut total: u128 = 0;
    while !resto.is_empty() {
        let numero_fim = resto
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(resto.len());
        let (inteiro, fracao) = resto[..numero_fim]
            .split_once('.')
            .unwrap_or((&resto[..numero_fim], ""));
        if (inteiro.is_empty() && fracao.is_empty()) || fracao.contains('.') {
            return Err(invalida());
        }
        resto = &resto[numero_fim..];
        let unidade_fim = resto
            .find(|c: char| c.is_ascii_digit() || c == '.')
            .unwrap_or(resto.len());
        let unidade = &resto[..unidade_fim];
        resto = &resto[unidade_fim..];
        let nanos: u128 = match unidade {
            "" => {
                return Err(format!("time: missing unit in duration {}", citar(texto)));
            }
            "ns" => 1,
            "us" | "µs" | "μs" => 1_000,
            "ms" => 1_000_000,
            "s" => 1_000_000_000,
            "m" => 60_000_000_000,
            "h" => 3_600_000_000_000,
            outra => {
                return Err(format!(
                    "time: unknown unit {} in duration {}",
                    citar(outra),
                    citar(texto)
                ));
            }
        };
        let inteiro: u128 = if inteiro.is_empty() {
            0
        } else {
            inteiro.parse().map_err(|_| invalida())?
        };
        // A fração além do nanossegundo é cortada.
        let fracao = &fracao[..fracao.len().min(18)];
        let parte_fracao = if fracao.is_empty() {
            0
        } else {
            let digitos: u128 = fracao.parse().map_err(|_| invalida())?;
            digitos * nanos / 10u128.pow(u32::try_from(fracao.len()).unwrap_or(18))
        };
        total = inteiro
            .checked_mul(nanos)
            .and_then(|v| v.checked_add(parte_fracao))
            .and_then(|v| total.checked_add(v))
            .ok_or_else(invalida)?;
    }
    if negativa {
        return Ok(Duration::ZERO);
    }
    u64::try_from(total)
        .map(Duration::from_nanos)
        .map_err(|_| invalida())
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::analisar;

    #[test]
    fn aceita_as_duracoes_do_go() {
        assert_eq!(analisar("30s"), Ok(Duration::from_secs(30)));
        assert_eq!(analisar("2m"), Ok(Duration::from_secs(120)));
        assert_eq!(analisar("1h30m"), Ok(Duration::from_secs(5400)));
        assert_eq!(analisar("0"), Ok(Duration::ZERO));
        assert_eq!(analisar("0s"), Ok(Duration::ZERO));
        assert_eq!(analisar("1.5s"), Ok(Duration::from_millis(1500)));
        assert_eq!(analisar("500ms"), Ok(Duration::from_millis(500)));
        assert_eq!(analisar("+2s"), Ok(Duration::from_secs(2)));
        assert_eq!(analisar("10us"), Ok(Duration::from_micros(10)));
        assert_eq!(analisar("10µs"), Ok(Duration::from_micros(10)));
        assert_eq!(analisar("7ns"), Ok(Duration::from_nanos(7)));
        assert_eq!(analisar("-5s"), Ok(Duration::ZERO));
    }

    #[test]
    fn recusa_com_o_texto_do_go() {
        assert_eq!(analisar(""), Err("time: invalid duration \"\"".to_owned()));
        assert_eq!(
            analisar("x"),
            Err("time: invalid duration \"x\"".to_owned())
        );
        assert_eq!(
            analisar("1"),
            Err("time: missing unit in duration \"1\"".to_owned())
        );
        assert_eq!(
            analisar("1d"),
            Err("time: unknown unit \"d\" in duration \"1d\"".to_owned())
        );
        assert_eq!(
            analisar("."),
            Err("time: invalid duration \".\"".to_owned())
        );
    }
}
