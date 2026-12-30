#!/bin/sh
# Takes the name of the account it was built in out of a program that is given to others:
# Rust writes down where each of the libraries it is made of lay ("/Users/<name>/.cargo/
# registry/..."), to say so where one of them stops. As many letters x stand there after it,
# so nothing else in the file moves. (Before it is signed: a signature is of all of it.)
#   sh tools/tanpa-nama.sh <file>...
set -e
name="$(basename "$HOME")"
for file; do
  NAME="$name" LC_ALL=C perl -0777 -pi -e 's{((?:Users|home)[/\\])\Q$ENV{NAME}\E(?=[/\\])}{$1 . "x" x length $ENV{NAME}}ge' "$file"
  if LC_ALL=C grep -a -q -F "$name" "$file"; then
    echo "$file still holds the account's name" >&2
    exit 1
  fi
done
