# Install Prism Agent

This procedure installs Prism Agent on the machine you run on. It is written for a coding agent that installs Prism for a person. Do the steps in order and run the check after each step. Stop and tell the person when a check fails.

Prism Agent has two parts. `prism-server` is the runtime, and it runs as a background service. `prism` is the terminal UI. The runtime serves a web UI at <http://localhost:3003>.

## 1. Choose the install method

- On macOS (arm64 or x64) or Linux (x64 or arm64), use the native installer in step 3a.
- On Windows (x64), use the native installer in step 3b.
- Use Docker (step 3c) when the person asks for it, or when they want the agent's desktop or its browser. Those features need the container image.

## 2. Get a model provider credential

Prism Agent needs one model provider. The default is Amazon Bedrock, with a Bedrock API key in `AWS_BEARER_TOKEN_BEDROCK`.

Check the environment first. Both checks report whether the key is set without printing it.

```bash
printenv AWS_BEARER_TOKEN_BEDROCK >/dev/null && echo bedrock-key-set
```

On Windows, in PowerShell:

```powershell
if ($env:AWS_BEARER_TOKEN_BEDROCK) { 'bedrock-key-set' }
```

If no key is set, ask the person which provider they use and for its key. Do not invent a key, and do not print a key in your output. Other providers:

| Provider | Variables to set in the config file |
|----------|--------------------------------------|
| Anthropic API | `LLM_PROVIDER=anthropic`, `ANTHROPIC_API_KEY` |
| OpenAI API | `LLM_PROVIDER=openai`, `OPENAI_API_KEY` |
| OpenRouter | `LLM_PROVIDER=openrouter`, `OPENROUTER_API_KEY` |
| Azure AI Foundry (Claude) | `LLM_PROVIDER=azure`, `AZURE_API_KEY`, `AZURE_RESOURCE_NAME` |
| LiteLLM proxy | `LLM_PROVIDER=litellm`, `LITELLM_API_KEY`, `LITELLM_BASE_URL` |
| OpenCode Go | `LLM_PROVIDER=opencode`, `OPENCODE_API_KEY` |
| llama.cpp server | `LLM_PROVIDER=llama-cpp`, optional `LLAMA_CPP_BASE_URL` (default `http://127.0.0.1:8080/v1`) |
| ChatGPT subscription | `LLM_PROVIDER=chatgpt`, then sign in from **Profile → ChatGPT subscription** in the web UI |

The configuration reference lists every variable: <https://docs.lenshq.io/prism-agent/reference/configuration/>

## 3a. Install on macOS or Linux

With a Bedrock key, export it before the installer runs. The installer then writes it into the config file:

```bash
export AWS_BEARER_TOKEN_BEDROCK=<key>
curl -fsSL https://raw.githubusercontent.com/Mirantis/prism/main/install.sh | bash
```

The installer puts `prism` and `prism-server` in `~/.prism`, links `prism` into `/usr/local/bin` (or `~/.local/bin` when that is not writable), writes `~/.prism/.env`, and registers the runtime as a background service (launchd on macOS, a systemd user service on Linux).

Check that the shell finds `prism`:

```bash
command -v prism
```

If it prints nothing, add `~/.local/bin` to the `PATH` in the person's shell profile, or use `~/.local/bin/prism` in step 5.

The installer writes `~/.prism/.env` only on a first install. If the file was already there, the exported key is not in it: set `AWS_BEARER_TOKEN_BEDROCK` in `~/.prism/.env`, then restart the service.

For another provider, add its variables from the table in step 2 to `~/.prism/.env`, then restart the service:

```bash
# macOS
launchctl kickstart -k "gui/$(id -u)/com.prism.server"
# Linux
systemctl --user restart prism-server.service
```

## 3b. Install on Windows

In PowerShell:

```powershell
$env:AWS_BEARER_TOKEN_BEDROCK="<key>"
irm https://raw.githubusercontent.com/Mirantis/prism/main/install.ps1 | iex
```

The installer needs no administrator rights. It installs into `%USERPROFILE%\.prism` and registers a Scheduled Task named `PrismServer`. It writes `%USERPROFILE%\.prism\.env` only on a first install, so on a machine that had Prism before, set `AWS_BEARER_TOKEN_BEDROCK` in that file and restart the task. For another provider, add its variables to `%USERPROFILE%\.prism\.env`, then restart the task:

```powershell
Stop-ScheduledTask -TaskName PrismServer; Start-Sleep -Seconds 1; Start-ScheduledTask -TaskName PrismServer
```

## 3c. Run with Docker

The image `ghcr.io/mirantis/prism:latest` runs on linux/amd64 and linux/arm64. This command starts the runtime and opens the terminal UI. The `prism-data` volume keeps the agent between runs:

```bash
export AWS_BEARER_TOKEN_BEDROCK=<key>
docker run -it -p 127.0.0.1:3003:3003 -v prism-data:/home/node -e AWS_BEARER_TOKEN_BEDROCK \
  ghcr.io/mirantis/prism:latest /bin/sh -c './start.sh > /dev/null 2>&1 & exec prism'
```

For another provider, pass its variables with `-e` in place of `AWS_BEARER_TOKEN_BEDROCK`. To run the runtime without the terminal UI, run the image with its default entrypoint and `-d`. Docker guide: <https://docs.lenshq.io/prism-agent/installation/docker/>

## 4. Check the runtime

```bash
curl -fsS http://localhost:3003/health
```

On Windows, in PowerShell:

```powershell
Invoke-RestMethod http://localhost:3003/health
```

The answer `{"status":"ok",…}` (in PowerShell, a `status` of `ok`) means the runtime is up. If the request fails on a native install, read the log: `~/.prism/server.log` on macOS, `journalctl --user -u prism-server.service` on Linux. The health check does not use the model, so a wrong credential shows as an error reply to the first chat message.

## 5. Hand over to the person

Tell the person to open <http://localhost:3003> in a browser, or to run `prism` in a terminal. On the first conversation, the agent asks who they are and what it should do for them. Let the person answer those questions.

On a Mac with Apple silicon and macOS 26 or later, offer the native app too. It uses the runtime that you installed:

```bash
curl -fsSL https://raw.githubusercontent.com/Mirantis/prism/main/install-mac.sh | bash
```

## Next steps to offer

- Slack: <https://docs.lenshq.io/prism-agent/channels/slack/>
- Microsoft Teams: <https://docs.lenshq.io/prism-agent/channels/teams/>
