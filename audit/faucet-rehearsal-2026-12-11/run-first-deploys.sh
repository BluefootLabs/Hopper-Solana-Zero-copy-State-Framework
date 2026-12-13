#!/usr/bin/env sh
set -eu

if [ "$#" -ne 5 ]; then
    echo "Usage: sh run-first-deploys.sh PROGRAM_KEYPAIR HOPPER_ELF ANCHOR_ELF PINOCCHIO_ELF OUTPUT_DIR" >&2
    exit 2
fi

repo=$(CDPATH= cd -- "$(dirname -- "$0")/../.." && pwd)
export HOPPER_TRIAL_FRESH_PROGRAM="$1"
mkdir -p "$5"
trial=0
for framework in hopper anchor pinocchio anchor pinocchio hopper pinocchio hopper anchor; do
    trial=$((trial + 1))
    case "$framework" in
        hopper) image=$2 ;;
        anchor) image=$3 ;;
        pinocchio) image=$4 ;;
    esac
    HOPPER_TRIAL_FRAMEWORK=$framework node "$repo/audit/port-verification-2026-12-11/upgrade-drift.cjs" \
        "$image" "$image" "$5/$trial-$framework.json"
done
