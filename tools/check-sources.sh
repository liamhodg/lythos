#!/bin/sh
# Keep a reviewable list of the Git revisions in Cargo's generated lockfile.
set -eu
cd "$(dirname "$0")/.."
export LC_ALL=C
actual=$(mktemp)
trap 'rm -f "$actual"' EXIT
awk -F '"' '/^source = "git\+/ {print $2}' Cargo.lock | sort -u > "$actual"
diff -u tools/git-sources.txt "$actual"
for notice in LICENSE-APACHE LICENSE-MIT NOTICE \
    crates/web/framework/lib/three.LICENSE crates/chrome/fonts/Inter-OFL.txt \
    licenses/KaTeX-MIT.txt licenses/Carlito-OFL.txt licenses/Montserrat-OFL.txt \
    licenses/GUST-FONT-LICENSE.txt licenses/pdf-writer/LICENSE-ICC.txt
do
    if ! test -s "$notice" || ! grep -Fq "$(basename "$notice")" ATTRIBUTION.md; then
        echo "Missing notice or attribution for $notice" >&2
        exit 1
    fi
done
