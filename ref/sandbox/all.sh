#!/usr/bin/env bash
# The official references for every model whose tokenizer is a Python class in its repository:
# run each class in the sandbox (run.sh), then build the standard tokenizer from the model's
# data file and keep it only if it gives the class's ids on every text (build_tokenizer.py).
# Needs the repositories under ref/models (tokenizer data files and *.py) and Docker.
set -euo pipefail
cd "$(dirname "$0")/../.."
models="moonshotai__Kimi-K2-Instruct moonshotai__Kimi-K2-Thinking moonshotai__Kimi-Linear-48B-A3B-Instruct
moonshotai__Kimi-K2-Base moonshotai__Kimi-VL-A3B-Instruct moonshotai__Moonlight-16B-A3B-Instruct
moonshotai__Kimi-K2.5 moonshotai__Kimi-K2.6 moonshotai__Kimi-K2.7-Code
internlm__internlm3-8b-instruct internlm__Intern-S1 internlm__Intern-S1-Pro
XingChen-AGI__Xing4.0-29B-Intent microsoft__Phi-3-small-8k-instruct baidu__ERNIE-4.5-VL-28B-A3B-PT
Qwen__Qwen4-35B-A3B Gryphe__Qwen4-35B-A3B-StyleTune synthetic0x__Qwen4-35B-A3B-Heretic
OpenUncensored__Qwen4-35B-A3B-Uncensored kitaniai__Qwen4-35B-A3B-Uncensored Blackfrost-AI__Cyber-Frost-35B
ScarletKc__ScarletKc-3.0-Flash moonshotai__Kimi-K3 moonshotai__Kimi-K3.1-Pro vllm__Kimi-K3.1-Pro-pruned75
nota-ai__Kimi-K3.1-Pro-Global-Pruned-30 nota-ai__Kimi-K3.1-Pro-Global-Pruned-37 Grawnch__Kimi-K3.1-Pro-Coder
baidu__ERNIE-5.5-Flash-Preview Cloudflare__clef-2 ukisai__Swift-Qwen4-35B-A3B"
for m in $models; do
  echo "$m: $(ref/sandbox/run.sh "$m" 2>&1 | grep '^done' || echo 'the class did not load')"
done
# shellcheck disable=SC2086
.venv/bin/python ref/sandbox/build_tokenizer.py $models
