#!/bin/bash
mode=$1; flag=$2; shift 2
here=$(cd "$(dirname "$0")" && pwd)
out=$RUNNER_TEMP/out
root=$(mktemp -d "$RUNNER_TEMP/s.XXXXXX")
port=18777
mkdir -p "$out" "$root/home" "$root/agent" "$root/data"
cat > "$root/agent/models.json" <<EOF
{"providers":{"anthropic":{"name":"Anthropic","baseUrl":"http://127.0.0.1:$port/v1","api":"openai-completions","apiKey":"none","models":[{"id":"claude-haiku-5-5","input":["text","image"],"reasoning":true,"contextWindow":200000,"maxTokens":32000,"cost":{"input":1,"output":5,"cacheRead":0.1,"cacheWrite":1.25}}]}}}
EOF
echo '{}' > "$root/agent/auth.json"
echo '{"defaultProvider":"anthropic","defaultModel":"claude-haiku-5-5","defaultThinkingLevel":"low"}' > "$root/agent/settings.json"
chmod 600 "$root"/agent/*.json
python3 -B "$here/stub.py" $port > "$out/stub$flag.log" 2>&1 & stub=$!
asked=$(date +%s)
until curl -fsS -m 2 "http://127.0.0.1:$port/v1/models" > /dev/null 2>&1; do
  [ $(($(date +%s) - asked)) -lt 90 ] || { echo "the stand-in model did not start"; exit 9; }
  sleep 0.5
done
echo "== the stand-in model answered after $(($(date +%s) - asked)) s"
began=$(date +%s)
HOME=$root/home LOCAL_STUDIO_DATA_DIR=$root/data EUKHE_CODING_AGENT_DIR=$root/agent EUKHE_DAEMON_SOCKET=$root/d.sock PYTHONDONTWRITEBYTECODE=1 \
  perl -e 'alarm 900; exec @ARGV' "$RUNNER_TEMP/LocalStudio.app/Contents/MacOS/LocalStudio" "$flag" "$@" > "$out/run$flag.log" 2>&1 & app=$!
if [ "$mode" = film ]; then
  mkdir -p "$out/film"
  for n in $(seq -w 1 400); do
    kill -0 $app 2>/dev/null || break
    screencapture -x -t jpg "$out/film/$n.jpg" 2>> "$out/film.err"
    sleep 1
  done
fi
wait $app; code=$?
echo "== $flag exit $code after $(($(date +%s) - began)) s"
grep -E '^(ok|PASS|FAIL|     picture)' "$out/run$flag.log" | cut -c1-600
kill $stub
pkill -f "$root/d.sock"
exit $code
