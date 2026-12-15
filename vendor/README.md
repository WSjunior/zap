# vendor/

Só entra aqui cópia de crate do motor (a whatsapp-rust e os crates dela) que
precisamos alterar. Crate que usamos sem mudança fica no `Cargo.toml` raiz,
fixado por versão ou commit, e não é copiado.

Regras de cada cópia:

- Fica em `vendor/<crate>/`, com o nome do crate de origem.
- Tem um `ORIGEM.md` com o repositório e o commit de onde foi copiada e o motivo
  da alteração (o que muda e por que não dá para resolver no nosso código).
- É ligada pelo `[patch]` do `Cargo.toml` raiz, que aponta para `vendor/<crate>`.
- Não é membro do workspace: `vendor/*` está em `exclude`, para os lints e
  perfis da casa não valerem sobre o código de terceiros.

Quando a correção entrar no motor, a cópia sai e o `[patch]` também (decisão no
ADR 0002).
