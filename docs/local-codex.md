# Test a local Codex provider

The [CLI-only build](../README.md#build) launches the installed Codex executable
for generation. Codex sends requests to a model server. llama.cpp loads the GGUF
file. The [Codex CLI](https://developers.openai.com/codex/cli/reference/) lists
Ollama and LM Studio for `--oss`. A custom provider can connect directly to
[llama-server](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md)
when it supports streaming `/v1/responses`.

## Check the server first

Use a disposable project containing only synthetic source. Choose a free
loopback port. This example assumes a trusted single-user test machine.
The server has no authentication. Stop it after testing and keep it off
shared interfaces. In a separate terminal, replace the model path and run

```sh
llama-server -m model.gguf -a litho-local --host 127.0.0.1 --port 18498 --no-webui --no-agent -c 8192 -np 1 --reasoning off --temp 0
```

Check the loader log for the actual weights, quantization and GPU offload.
An alias alone cannot identify a model. In one E4B trial, build 13876 loaded
the Q4 model but rejected a converted NVFP4 file with a missing
`blk.0.attn_q.scale`. Build 12814 accepted that file. Verify the conversion
before trusting its accuracy. Keep the runtime version with the results.

## Test a separate Codex home

Create an empty directory outside the project. In a fresh terminal set
`CODEX_HOME` to its absolute path for this session only. Save the following
in that directory as `config.toml`. Leave normal account settings alone.

```toml
model = "litho-local"
model_provider = "local_llama"
model_context_window = 8192
sandbox_mode = "read-only"

[model_providers.local_llama]
name = "Isolated loopback"
base_url = "http://127.0.0.1:18498/v1"
wire_api = "responses"
request_max_retries = 0
stream_max_retries = 0
```

From the disposable directory run

```sh
codex exec --ephemeral --sandbox read-only --skip-git-repo-check --output-last-message answer.txt "Do not use tools. Return only the identifier in pub fn litho_probe_47() -> bool { true }"
```

Confirm the selected provider, the request in the local server log and the
contents of `answer.txt`. Verify that stopping the server makes the request fail.
Do not send private sources during this check. A local model setting alone
does not isolate other integrations, credentials or tool calls.

## Check generated documentation

Before using generation, verify that the [subprocess adapter](../crates/litho-codex/src/exec.rs)
includes [the read-only transport](https://github.com/David-Martel/litho-workspace/pull/14).
If your checkout still passes `--full-auto`, limit the build to extraction
and search until you have the transport update.
Set `CODEX_BINARY_PATH` to the native executable when needed. From the same
terminal use a small Git fixture with public functions and a fresh output path.

```sh
litho extract ./fixture --format summary
litho generate ./fixture --provider codex-exec --model litho-local --output ./trial-docs
```

Check that extraction found the expected files before running generation.
Check for a new, nonempty Markdown file. Compare its function names and paths
against the fixture and check for invented interfaces. Count input tokens in
the server log. One short prompt used about 6,500 tokens through Codex with
its instructions and tool definitions. Increase both context settings together
if the [Litho prompt](../crates/litho-codex/src/prompts.rs) leaves too little
room for the answer. Benchmark direct requests separately from Codex sessions.
