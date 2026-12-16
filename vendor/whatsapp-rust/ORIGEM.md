# Origem da cópia do whatsapp-rust

- Repositório: https://github.com/oxidezap/whatsapp-rust
- Commit: `79fdb0087ef76329b8fe136fbb5346d1c7207428` (o mesmo fixado no `Cargo.toml` raiz).
- Crate copiado: `whatsapp-rust` (a raiz do repositório): `src/`, `README.md` (o `lib.rs` o
  inclui como rustdoc) e `LICENSE` (MIT), sem os alvos de bench, teste e exemplo.
- Ligação: `[patch."https://github.com/oxidezap/whatsapp-rust"]` do `Cargo.toml` raiz. Os crates
  irmãos (`wacore`, `wacore-binary`, `waproto`, `whatsapp-rust-sqlite-storage`, os de transporte
  e de HTTP) continuam vindo do git no mesmo commit, então existe uma cópia só de cada um no grafo
  (`cargo tree -d` não mostra nenhum deles).

## Motivo

O envio de uma enquete precisa devolver a identidade com que a conta assinou o envio (`@lid` ou
telefone): o voto é cifrado com ela, e o `ResultadoEnvio.remetente` do contrato a leva ao serviço,
como o `resp.Sender` do whatsmeow (`internal/wa/enquete.go`). No commit fixado:

- o `send_creation_message` (`src/send/mod.rs:1885`), que captura essa identidade, é `pub(crate)`
  e sempre envia com `SendOptions::default()`;
- o `SendResult` público não traz a identidade;
- o único caminho público que a devolve é o `polls().create` (`CreatedPoll::creator`), que não
  aceita o ID nem a expiração efêmera que o serviço escolhe.

Não dá para resolver no nosso código: a identidade sai do ramo de cifra do envio, e deduzi-la
depois (pelo modo de endereçamento do grupo) pode divergir da que o envio usou.

## Alteração 1: identidade do envio de criação

Uma função pública nova, `Client::send_creation_message_with_options`, com o corpo do
`send_creation_message`, recebendo as `SendOptions`; o `send_creation_message` passa a chamá-la
com `SendOptions::default()`, sem mudar de comportamento.

```diff
--- src/send/mod.rs (79fdb00)
+++ src/send/mod.rs (vendor)
@@ -1887,6 +1887,20 @@
         to: &Jid,
         message: wa::Message,
     ) -> Result<(SendResult, Jid), SendError> {
+        self.send_creation_message_with_options(to, message, SendOptions::default())
+            .await
+    }
+
+    /// zapPessoal: o `send_creation_message` com as [`SendOptions`] de quem
+    /// chama (ID da mensagem, expiração efêmera). Devolve também a identidade
+    /// com que o envio assinou, como o `polls().create` faz pelo
+    /// `CreatedPoll::creator`.
+    pub async fn send_creation_message_with_options(
+        &self,
+        to: &Jid,
+        message: wa::Message,
+        options: SendOptions,
+    ) -> Result<(SendResult, Jid), SendError> {
         // These references address E2E creations. Raw newsletter publication
         // remains available through send_message and the newsletter facade.
         if to.is_newsletter() || to.is_broadcast_list() || to.is_status_broadcast() {
@@ -1898,7 +1912,7 @@
         let result = Box::pin(self.send_encrypted_message_inner(
             to.clone(),
             std::sync::Arc::new(message),
-            SendOptions::default(),
+            options,
             Some(&mut creator),
         ))
         .await?;
```

## Alteração 2: erros por participante na criação de grupo

O Go conta como falha da criação de grupo o participante que o servidor devolve com o atributo
`error` (`p.Error` em `internal/wa/grupos_admin.go`, `motivoMembro`: 403 privacidade, 408 saiu há
pouco). No commit fixado o parser do `<participant>` da resposta
(`GroupParticipantResponse::try_from_node_ref`, `wacore/src/iq/groups.rs:790`) ignora esse
atributo, e o `CreateGroupResult` não o traz.

Não dá para resolver no nosso código sem copiar o `wacore`: o `create_group` também resolve o
telefone dos participantes `@lid`, normaliza a lista e anexa os tokens de privacidade por funções
internas, e só ele vê a resposta. A cópia troca o `GroupCreateIq` por um envoltório que delega a
montagem e a leitura a ele e lê, da mesma resposta, o `error` de cada `<participant>`:

```diff
--- src/features/groups.rs (79fdb00)
+++ src/features/groups.rs (vendor)
 pub struct CreateGroupResult {
     pub metadata: GroupMetadata,
+    pub participant_errors: Vec<(Jid, String)>,
 }
+
+struct GroupCreateWithErrorsIq(GroupCreateIq);
+
+impl wacore::iq::spec::IqSpec for GroupCreateWithErrorsIq {
+    // build_iq e parse_response delegam ao GroupCreateIq; o parse_response acrescenta
+    // create_group_participant_errors(response).
+}
+
+pub fn create_group_participant_errors(
+    response: &wacore_binary::NodeRef<'_>,
+) -> Vec<(Jid, String)> {
+    // (jid, error) de cada <participant error="..."> do <group> ou <community>.
+}
@@ Groups::create_group
-        let group = self.client.execute(GroupCreateIq::new(options)).await?;
+        let (group, participant_errors) = self
+            .client
+            .execute(GroupCreateWithErrorsIq(GroupCreateIq::new(options)))
+            .await?;
 
         Ok(CreateGroupResult {
             metadata: GroupMetadata::from(group),
+            participant_errors,
         })
```

O `src/features/mod.rs` e o `src/lib.rs` reexportam o `create_group_participant_errors`, com o
comentário `zapPessoal`.

## Alteração 3: aceite de chamada 1:1 sem `voip_settings`

Quando a chamada negocia o Opus padrão, o `build_answer_signaling` (`wacore`) põe no `<accept>` um
`<voip_settings uncompressed="1">` com o JSON curto do `standard_opus_voip_settings`. O servidor
confirma (ack) o `<preaccept>` e o `<terminate>` da mesma chamada, mas descarta esse `<accept>` sem
ack. Quem ligou nunca recebe o aceite: não troca a chave de leitura para o aparelho que atendeu, não
decifra o áudio que chega e não publica `MediaConnected`. A chamada fica "atendida" de um lado e
"recusada" do outro.

Medido em 16/12/2026 entre duas contas nesta biblioteca, nos dois sentidos, com log de cada `<call>`
enviado e de cada ack recebido: com o `<voip_settings>`, nenhum ack do `<accept>`; sem ele, o ack
chega, quem ligou passa a "atendida" e o áudio sai decifrado. O caminho do MLow, que não põe o
`<voip_settings>`, não muda.

Não dá para resolver no nosso código: o `<accept>` é montado e enviado dentro do
`start_direct_accept` (`src/voip/facade.rs`). A alteração é o `accept_without_voip_settings`, que
tira o filho antes do envio:

```diff
     )?;
+    let accept = accept_without_voip_settings(accept);
     teardown.arm();
```

## Manifesto

O `Cargo.toml` original herda do workspace do repositório (`rust-version.workspace`, dependências
`workspace = true`) e usa os crates irmãos por caminho. Na cópia ele foi reescrito: as dependências
externas levam a versão e as features que o workspace de origem dava, os crates irmãos vêm por git
no commit fixado, e saíram os alvos de bench, teste e exemplo, as dev-dependencies e os lints do
workspace de origem. As features são as do original, sem mudança.

Copiar o repositório inteiro (com o workspace dele) evitaria reescrever o manifesto, mas são cerca
de 75 MB, com ferramentas que dependem de outros repositórios git, e cada crate irmão usado
precisaria de uma entrada própria no `[patch]`. Copiar só este crate são 15 MB e uma entrada.

## Saída

Quando a whatsapp-rust publicar um caminho para enviar uma criação com `SendOptions` e receber a
identidade (ou o `SendResult` passar a trazê-la), a cópia e o `[patch]` saem, e o `zap-motor` passa
a chamar a fachada pública. O mesmo vale para os erros por participante da criação de grupo: quando
o `CreateGroupResult` (ou o participante da resposta) passar a trazê-los, sai a alteração 2. E a alteração 3 sai quando o `<accept>` do Opus padrão chegar a quem ligou sem ela.
