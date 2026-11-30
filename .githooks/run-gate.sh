#!/bin/sh
# Runs the publication gate with whichever Python is available.
# A missing Python is a failure, never a silent pass.
for candidate in python3 python; do
  if command -v "$candidate" >/dev/null 2>&1 && "$candidate" -c "import sys" >/dev/null 2>&1; then
    exec "$candidate" "$(git rev-parse --show-toplevel)/tools/publication_gate.py" "$@"
  fi
done
echo "publication gate: no Python found, so nothing can be checked" >&2
exit 1
