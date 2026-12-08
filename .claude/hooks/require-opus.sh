#!/bin/bash
# PreToolUse hook for Agent: a High-effort subagent must be Opus (CLAUDE.md).
in=$(cat)
effort=$(printf '%s' "$in" | jq -r '.tool_input.effort // empty')
model=$(printf '%s' "$in" | jq -r '.tool_input.model // empty')
if [ "$effort" = "high" ] && [ "$model" != "opus" ]; then
  echo 'BackOtter rule: a High-effort subagent must be Opus. Pass model: "opus" on the Agent call.' >&2
  exit 2
fi
exit 0
