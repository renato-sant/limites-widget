# Limites

Widget de canto de tela para Windows que mostra o uso dos limites de ferramentas de IA. É uma "gota" em preto piano grudada na lateral da tela, com um anel em relevo por limite. No mesmo estilo do [MonitorBT](https://github.com/renato-sant/monitor-bluetooth).

| Anel | Serviço | Conexão |
|---|---|---|
| **5H** / **7D** (laranja) | Claude Pro/Max: janela de 5 h e semanal (+ Opus/Sonnet se o plano tiver) | automática, pelo login do Claude Code |
| **5H** / **7D** (verde) | Codex / ChatGPT: janela de 5 h e semanal | automática, pelo login do Codex CLI |
| **5H** / **7D** (azul-claro) | Antigravity (Google AI Pro/Ultra): janela de 5 h e semanal dos modelos Gemini; o detalhe mostra a cota separada de Claude/GPT | automática, pelo Antigravity CLI (`agy`) instalado e com login |
| **EL** (roxo) | ElevenLabs: créditos do mês | chave de API (User → Read) |
| **OR** (azul) | OpenRouter: limite de crédito da chave (ou gasto do mês) | chave de API |

Cor do anel: cor do serviço; amarelo ≥ 70 %; vermelho ≥ 90 %; cinza = dado desatualizado ou erro.

Rust + Win32 puro (janela em camadas, DirectWrite, WinHTTP, DPAPI). ~600 KB, ~4 MB de memória, sem CPU quando parado.

## Instalação

Basta abrir o `limites-widget.exe`. Na primeira execução ele oferece se instalar em `%LOCALAPPDATA%\Programs\LimitesWidget\`, só para o seu usuário e sem administrador, e pergunta se deve iniciar com o Windows. Depois abre a cópia instalada; o arquivo baixado pode ser apagado.

Para atualizar, abra o `.exe` novo e escolha "Atualizar": a versão em uso é fechada e substituída.

## Uso

- **Passe o mouse**: a gota se alarga e mostra %, tempo até o reset e detalhes de cada limite.
- **Arraste**: a gota se descola da borda; solte perto da borda esquerda ou direita de qualquer monitor e ela volta a grudar. A posição fica salva.
- **Clique**: atualiza agora.
- **Botão direito**: menu com uma chave liga/desliga para cada serviço, página de chaves de API, atualizar, iniciar com o Windows e sair. Ligar um serviço de chave sem chave abre a janela **Conectar**.

As chaves são cifradas com DPAPI (só o seu usuário do Windows decifra) em `%APPDATA%\limites-widget\config.json`. Alternativa: variáveis `ELEVENLABS_API_KEY` e `OPENROUTER_API_KEY`.

Claude e Codex usam endpoints **não oficiais** (os mesmos que os CLIs usam) e só leem os arquivos de login, sem nunca renovar nem gravar tokens. Se mudarem, o anel fica cinza com um aviso.

O Antigravity é consultado pelo comando oficial `agy usage`, em segundo plano; o widget não lê o login do Google.

Consultas: Claude e Codex a cada 3 min, Antigravity e serviços com chave a cada 5 min, e ao passar o mouse se o dado tiver mais de 1 min.

## Compilar

```powershell
rustup default stable-x86_64-pc-windows-gnu   # não precisa do Visual Studio
cargo build --release
cargo test --release
.\target\release\limites-widget.exe
```

A crate `windows` está fixada em 0.58 (como no MonitorBT): a partir da 0.61 o toolchain GNU exige binutils.

Variáveis úteis para desenvolvimento: `LIMITES_NO_INSTALL=1` pula a oferta de instalação; `LIMITES_CLAUDE_CREDENTIALS` e `LIMITES_CODEX_AUTH` apontam para outros arquivos de login; `LIMITES_AGY` aponta para outro `agy.exe`.

## Adicionar um serviço

Inclua um `Provider` em `PROVIDERS` (`src/providers.rs`) com uma função `fetch` que devolve `Vec<Limit>` (texto do anel, título, %, reset, detalhe). Se tiver `key: Some(KeyInfo { .. })`, o menu já oferece "Conectar".

## Estrutura

| Arquivo | O que faz |
|---|---|
| `src/main.rs` | janela da gota, animações, menu |
| `src/render.rs` | desenho com antialiasing: gota, anéis, painéis |
| `src/text.rs` | texto com DirectWrite (Segoe UI Variable) |
| `src/popup.rs` | painel de menu e diálogos no estilo do widget |
| `src/providers.rs` | serviços e chamadas de API |
| `src/install.rs` | instalação por usuário e atualização |
| `src/connect.rs` | janela para colar a chave de API |
| `src/store.rs` | configuração, DPAPI, iniciar com o Windows |
| `src/http.rs` | GET HTTPS via WinHTTP |
