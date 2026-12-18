#!/bin/sh
# A changing sequence is the preview's only external input.
n=0
while sleep 2; do
    n=$((n + 1))
    printf '{"sequence":%d}\n' "$n" || exit
done
