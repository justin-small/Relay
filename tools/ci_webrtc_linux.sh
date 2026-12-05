#!/usr/bin/env bash
# What a Linux CI runner needs to build libwebrtc's bindings (webrtc-sys, through the remote intercom): the GLib headers and
# clang 21 or newer, from LLVM's own apt repository (Ubuntu 24.04 ships 18). Run before anything builds relay-server.
set -euo pipefail

version=21
. /etc/os-release
sudo install -d /etc/apt/keyrings
curl -fsSL --retry 3 https://apt.llvm.org/llvm-snapshot.gpg.key | sudo tee /etc/apt/keyrings/llvm.asc >/dev/null
echo "deb [signed-by=/etc/apt/keyrings/llvm.asc] https://apt.llvm.org/$VERSION_CODENAME/ llvm-toolchain-$VERSION_CODENAME-$version main" |
  sudo tee /etc/apt/sources.list.d/llvm.list >/dev/null
sudo apt-get update
sudo apt-get install -y "clang-$version" libglib2.0-dev
echo "CXX=clang++-$version" >> "$GITHUB_ENV"
