#!/usr/bin/env sh
# Usage: some-agent-command | sh capture-stdin.sh cursor my-project
AGENT="${1:-unknown}"
PROJECT="${2:-}"
if [ -n "$PROJECT" ]; then
  pam capture --agent "$AGENT" --project "$PROJECT" --source stdin-wrapper
else
  pam capture --agent "$AGENT" --source stdin-wrapper
fi
