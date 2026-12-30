# Beaver

O Beaver roda na sua máquina e executa pequenas tarefas de código para você. Você escreve o que quer mudar em um cartão, um agente faz a mudança em uma cópia separada do projeto, as checagens rodam e o resultado espera a sua revisão.

**Nada entra no projeto sozinho.** Uma pessoa coloca o cartão na fila, revisa a mudança e decide se ela entra.

## Instalação

Faça os passos na ordem. No Windows, comece pelo passo 0. No macOS e no Linux, comece pelo passo 1.

### 0. Só no Windows: instalar o WSL

O Beaver não roda direto no Windows. Ele roda dentro do WSL, que é um Linux dentro do Windows.

1. Abra o **PowerShell como administrador** e rode:

   ```powershell
   wsl --install
   ```

2. Reinicie o computador.
3. Abra o aplicativo **Ubuntu** no menu Iniciar e crie um usuário e uma senha.
4. Faça todos os próximos passos dentro do Ubuntu, seguindo as instruções de Linux.

### 1. Instalar as ferramentas de compilação

O Rust precisa delas para montar o programa.

**macOS (Terminal)**

```sh
xcode-select --install
```

Clique em **Instalar** na janela que abrir. Se aparecer que já está instalado, siga em frente.

**Linux ou WSL (Ubuntu/Debian)**

```sh
sudo apt update && sudo apt install -y build-essential curl git
```

### 2. Instalar o Rust

O comando é o mesmo no macOS, no Linux e no WSL. Ele vem do [site oficial do Rust](https://rust-lang.org/tools/install/).

1. Rode o instalador:

   ```sh
   curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh
   ```

2. Quando ele perguntar, aperte **Enter** para aceitar a instalação padrão.
3. Feche o terminal e abra outro.
4. Confira:

   ```sh
   cargo --version
   ```

   Deu certo se aparecer algo como `cargo 1.100.1`.

**Se aparecer `command not found: cargo`**

- Instalou com o comando acima: rode `. "$HOME/.cargo/env"` e confira de novo.
- Instalou o `rustup` pelo Homebrew: ele não entra no caminho do terminal sozinho. Rode uma vez e abra outro terminal:

  ```sh
  echo 'export PATH="$(brew --prefix rustup)/bin:$HOME/.cargo/bin:$PATH"' >> ~/.zshrc
  ```

**Para atualizar o Rust depois:** `rustup update`.

### 3. Instalar o Node e o Claude Code

1. Instale o Node 20 ou mais novo pelo [site oficial](https://nodejs.org/en/download) e confira com `node --version`.
2. Instale o [Claude Code](https://code.claude.com/docs/en/setup):

   ```sh
   curl -fsSL https://claude.ai/install.sh | bash
   ```

3. Entre na sua conta:

   ```sh
   claude auth login
   ```

O Beaver só abre o programa `claude`. Ele nunca lê nem guarda a sua senha.

### 4. Montar o Beaver

Dentro da pasta `cw-beaver`:

```sh
cargo build --release
cd web && npm ci && npm run build && cd ..
```

A primeira vez leva alguns minutos. As próximas são rápidas.

## Como usar

1. Na pasta `cw-beaver`, ligue o Beaver:

   ```sh
   ./target/release/beaver serve --web web/dist
   ```

2. Abra <http://127.0.0.1:7778> no navegador.
3. Adicione o projeto em que você quer trabalhar. O Beaver sugere as checagens dele.
4. Crie um cartão dizendo o que deve mudar.
5. Arraste o cartão para **Ready**. O agente começa a trabalhar.
6. Quando o cartão chegar em **Review**, abra, leia a mudança e decida.

Para desligar, volte ao terminal e aperte `Ctrl + C`.

| Coluna | O que significa |
|---|---|
| Backlog | Rascunho. Nada roda. |
| Ready | Na fila, esperando um agente. |
| Running | O agente está trabalhando. |
| Review | As checagens passaram. Falta a sua decisão. |
| Failed | Não deu certo. O cartão mostra o motivo. |
| Done | A mudança entrou. |

## Configuração de um projeto

Cada projeto tem um arquivo `beaver.toml` na raiz. Um começo seguro:

```toml
checks = ["npm run lint", "npm test"]  # precisa passar antes da revisão
max_cost_usd = 3                       # para o cartão quando gastar isso

[review]
enabled = true     # outro agente revisa a mudança antes de você

[autopilot]
queue = false      # só uma pessoa coloca cartões na fila
land = "review"    # só uma pessoa aprova; use "pr" para abrir um pull request
push = "off"       # não envia nada para o GitHub
```

**Não use `land = "merge"`** em projetos em que a branch principal vai direto para produção.

Todas as opções estão no [manual técnico](docs/manual.md).

## Para quem mexe no código do Beaver

O programa fica em `crates/beaver` (Rust) e a tela em `web/` (React). Antes de cada commit, tudo isto precisa passar:

```sh
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
cargo test --locked
sh scripts/check-web.sh
```

As regras para agentes estão em [AGENTS.md](AGENTS.md).

## Licença

MIT. Veja [LICENSE](LICENSE).
