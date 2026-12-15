# 0003: Ponte de agente genérica e conta de agente marcada

Data: 15/12/2026. Situação: aceita.

## Contexto

O repositório vai ser publicado. A integração com agentes de IA nasceu para o Hermes e
para um uso só: as rotas `/hermes/*` existem apenas na conta de nome `agentes`, o papel
da conta vem do nome da pasta (umas 30 comparações com `"agentes"` no código), e a
autorização é "o dono e um grupo só", com o dono e o grupo informados pelo próprio
plugin do Hermes (`POST /hermes/grupo`). Os remetentes autorizados das conversas
diretas ficam na configuração de automação do zap, e o destino dos avisos, no
`agentes.json` da raiz. Quem instalar o zap não saberia que o nome da pasta muda o
comportamento, e a ponte não serviria a outro agente.

## Alternativas

1. Manter a ponte como está, atrás de uma feature do Cargo desligada por padrão.
2. Tirar a ponte do repositório público e manter uma versão à parte.
3. Ponte genérica: rotas sem nome de produto, papel marcado na conta, autorização
   configurada no zap.

Para cada peça da alternativa 3 também houve escolha:

- Marca: na pasta da conta ou no `config.toml` central.
- Quantidade: várias contas de agente ou uma só.
- Rotas: `/agente/*`, `/bot/*` ou `/ponte/*`.
- Autorização: autorizados e grupos; autorizados por grupo; ou só conversa direta.
- Listas: no zap ou mandadas pelo agente.
- Aprovação: um dono por conta ou qualquer autorizado.
- Conta principal: pode ou não ser de agente.

## Decisão

Alternativa 3:

| Tema | Decisão |
|---|---|
| Marca | `contas/<nome>/conta.toml` com `tipo = "agente"`; sai junto com a conta. A marca liga a ponte. |
| Quantidade | Várias contas de agente, cada uma com a própria ponte no próprio socket. |
| Conta principal | Nunca é conta de agente. |
| Rotas | `/agente/*`, no lugar de `/hermes/*`, sem camada de compatibilidade: o único cliente é o plugin do `hermes-zappessoal`, atualizado junto. |
| Autorização | Lista de remetentes autorizados (conversa direta) e lista de grupos autorizados, onde vale a menção direta à conta feita por um autorizado, nunca pela própria conta. |
| Listas | No `conta.toml`, editadas pela tela de Configurações ou pelo `zap contas`; o agente só lê. |
| Dono | Um por conta de agente, no `conta.toml`, sempre autorizado. Recebe os avisos (antes no `agentes.json`) e os menus de aprovação, e só a escolha dele vale. |

## Consequências

- O nome `agentes` deixa de ser especial: as comparações por nome viram "a conta é de
  agente?".
- O plugin do Hermes deixa de mandar dono e grupo ao zap e passa a chamar `/agente/*`.
  A configuração `grupo_mencao` e `consulta_dono` dele sai ou passa a vir do zap.
- Um agente com defeito não amplia quem pode pedir: a lista é do zap, e o cliente do agente só
  usa as rotas `/agente/*`.
- Limite: o `POST /conta`, que a tela usa para gravar as listas, fica no mesmo socket da ponte.
  O socket e o `conta.toml` são do mesmo usuário do sistema, então o que roda com esse usuário
  (inclusive um agente com acesso ao terminal) pode mudar as listas pelo socket ou pelo arquivo.
  Uma rota separada não fecharia essa porta; a barreira é rodar o agente com outro usuário.
- O estado atual (destino do `agentes.json`, autorizados da automação, dono e grupo do
  Hermes) passa uma vez para o `conta.toml` da conta `agentes` na implantação.
