#!/usr/bin/env bash
# rustc wrapper for CI's coverage run (RUSTC_WRAPPER): leaves the code Slint
# generates for the windows (openrage-ui) without coverage instrumentation.
# It is some 70 MB of Rust, not in the report anyway, and instrumented it
# takes more memory than the runner has.
if [[ " $* " != *" --crate-name openrage_ui "* ]]; then
  exec "$@"
fi
args=()
while [ $# -gt 0 ]; do
  case "$1 ${2-}" in
    "-C instrument-coverage"*) shift ;;
    "-Cinstrument-coverage "* | "-Cinstrument-coverage="*) ;;
    *) args+=("$1") ;;
  esac
  shift
done
exec "${args[@]}"
