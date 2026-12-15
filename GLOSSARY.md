# Glossário

## Conta

Identidade do WhatsApp conectada ao zap. A conta principal fica na raiz da pasta de
dados e as outras em `contas/<nome>`; cada uma tem sessão, histórico e socket próprios. Uma configuração vinculada a uma conta não autoriza
ações pela outra. Veja [a resolução dos dados](crates/zap-regras/src/contas.rs).

## Conta de agente

Conta marcada para atender um agente de IA pela [ponte de agente](#ponte-de-agente). A
marca fica na pasta da conta (`contas/<nome>/conta.toml`, `tipo = "agente"`) e sai junto
com ela; o nome da conta não define o papel. Pode haver várias contas de agente, cada uma
com a própria ponte no próprio socket. Exemplo: uma conta `loja` marcada como agente
atende o bot da loja, e a conta `agentes` atende o assistente pessoal.

O `conta.toml` também guarda o [dono](#dono-da-conta-de-agente), os
[remetentes autorizados](#remetente-autorizado) e os [grupos autorizados](#grupo-autorizado).
A marca liga a ponte da conta.

Limites: a conta principal (a da raiz da pasta de dados, com bandeja e notificações)
nunca é conta de agente. Marcar uma conta não autoriza ninguém a pedir nada ao agente;
isso é dos remetentes autorizados. Veja [a decisão](docs/adr/0003-ponte-de-agente-generica.md).

## Dono da conta de agente

O número responsável por uma conta de agente, um por conta. Recebe os avisos que a conta
manda e os menus de aprovação do agente, e só a escolha dele num menu vale. É sempre um
remetente autorizado, mesmo fora da lista. Exemplo: o número pessoal do usuário é o dono
da conta `agentes`.

## Conversa permitida

Pessoa ou grupo escolhido pelo usuário para continuar visível quando a restrição
de conversas daquela conta estiver habilitada. As demais pessoas e grupos são
silenciados e arquivados automaticamente, incluindo conversas existentes e novas.
Exemplo: numa conta de agente, as exceções costumam ser o dono e os grupos autorizados.

Permitir uma conversa não autoriza seus participantes a fazer pedidos ao agente.

## Remetente autorizado

Número de telefone que pode fazer pedidos ao agente de uma conta de agente: na conversa
direta com a conta e, nos grupos autorizados, pela menção direta à conta. A lista fica no
`conta.toml` da conta, editada pela tela de Configurações ou pelo `zap contas`; o agente só
a lê. Nome de exibição e participação em grupo não comprovam essa autorização.

## Grupo autorizado

Grupo em que a menção direta à conta de agente, feita por um remetente autorizado, vira
pedido ao agente. Mensagem sem menção, menção de quem não é autorizado e mensagem da
própria conta ficam fora. A lista fica no `conta.toml`, como a dos remetentes.

## Ponte de agente

Integração bidirecional entre uma conta de agente no zap e um agente de IA externo, pelas
rotas `/agente/*` do socket da conta. O zap mantém a conexão com o WhatsApp, filtra os
pedidos pelos remetentes e grupos autorizados e põe na fila; o agente assume os pedidos,
responde com envio que não se repete pela mesma chave e pede aprovação ao dono. A ponte
transporta texto, áudio, imagens e arquivos. O Hermes é um agente que usa a ponte pelo
plugin do repositório `hermes-zappessoal`; o zap não depende dele.

## Ligação de agente

Chamada de voz do WhatsApp entre uma conta de agente e uma pessoa, falada pela voz do
agente. O zap atende e faz a chamada e repassa o áudio pela ponte de agente; quem fala é o
agente (o Hermes usa a voz do Codex, no login do ChatGPT). Atende só o dono e os
remetentes autorizados; a de outra pessoa é recusada e fica registrada como perdida. Por
conta própria o agente liga só para o dono, quando precisa dele ou quando o dono pediu; sem
resposta, desiste e manda por mensagem o que queria dizer. A transcrição fica guardada no
histórico, presa ao registro da chamada, sem ser mandada no WhatsApp.

## Registro de chamada

Linha que uma ligação deixa na conversa, nas duas contas, como no WhatsApp: chamada de
voz com a duração, perdida ou recusada. Cada conta tem uma chamada por vez; a que chega
durante outra é recusada como ocupado e fica registrada como perdida.

## Resultado incerto

Situação em que uma interrupção impede confirmar se um pedido foi executado ou
uma mensagem foi enviada. Um resultado incerto não autoriza repetição automática,
pois a execução ou o envio anterior pode ter ocorrido.

## Cliente nativo

Aplicativo desktop em Rust com GPUI que mostra as conversas da conta pessoal,
copiando o visual e o comportamento do WhatsApp Web. Fala só com a API local e os
eventos do `zap serve`; não acessa o histórico nem o motor diretamente. Veja
[a decisão](docs/adr/0001-cliente-nativo-gpui.md).
