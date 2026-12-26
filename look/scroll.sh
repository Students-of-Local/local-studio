#!/bin/bash
out=$RUNNER_TEMP/out
failed=0
for variant in base visible fit pin edgeless base; do
  n=$((n + 1))
  LOOK_SCROLL=$variant bash look/run.sh plain +smoke-swarm "$out/scroll-$n-$variant" || failed=1
  mv "$out/run+smoke-swarm.log" "$out/scroll-$n-$variant.log"
  grep -c '^SCROLL' "$out/scroll-$n-$variant.log"
done
exit $failed
