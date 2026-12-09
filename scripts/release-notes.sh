#!/usr/bin/env bash
# Print the release notes for one version: its CHANGELOG.md section, then how to verify
# the download. Usage: scripts/release-notes.sh v0.1.1
set -euo pipefail

tag="${1:?usage: release-notes.sh <tag>}"
version="${tag#v}"
changelog="$(dirname "$0")/../CHANGELOG.md"

section="$(awk -v v="$version" '
  index($0, "## [" v "]") == 1 { on = 1; next }
  on && /^## \[/               { exit }
  on && /^\[[^]]+\]: /         { exit }
  on                           { print }
' "$changelog")"

if [ -z "$(printf '%s' "$section" | tr -d '[:space:]')" ]; then
  echo "release-notes: CHANGELOG.md has no section for ${version}" >&2
  exit 1
fi

archive="tremor-${tag}-x86_64-unknown-linux-gnu.tar.gz"
printf '%s\n' "$section" | sed '/./,$!d' | sed -e :a -e '/^\n*$/{$d;N;ba' -e '}'
cat <<EOF

### Install

Download \`${archive}\` and its \`.sha256\` file, then:

\`\`\`bash
sha256sum -c ${archive}.sha256
tar xzf ${archive}
./tremor-${tag}-x86_64-unknown-linux-gnu/tremor
\`\`\`

The binary is for x86-64 Linux and was built on Ubuntu 24.04.
EOF
