#!/usr/bin/env bash
set -euo pipefail

ableton-cli --output json ping
ableton-cli --output json song info
ableton-cli --output json transport tempo set 120
ableton-cli --output json tracks list
ableton-cli --output json track volume set 0 0.7
