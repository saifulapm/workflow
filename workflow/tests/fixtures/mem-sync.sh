# What `mem sync --json` prints, for test fakes: sh mem-sync.sh <outbox> [stuck] [<seq>].
# Shaped like mem/src/verbs.rs `sync`; tests/fake_mem_sync.rs holds it to
# mem/schemas/sync.json.
n=$1
seq=${3:-9}
if [ "${2:-}" = stuck ]; then
  printf '{"sync":"not performed","detail":"the store'"'"'s writes stopped landing here after sequence %s: a test said so","outbox":%s,"seq":%s,"top":%s}\n' "$seq" "$n" "$seq" "$seq"
elif [ "$n" -gt 0 ]; then
  printf '{"sync":"not performed","detail":"outbox %s, which the hub has not taken yet; last share sequence %s","outbox":%s,"seq":%s,"top":%s}\n' "$n" "$seq" "$n" "$seq" "$seq"
else
  printf '{"sync":"performed","detail":"outbox 0, last share sequence %s","outbox":0,"seq":%s,"top":%s}\n' "$seq" "$seq" "$seq"
fi
