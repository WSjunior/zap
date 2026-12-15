#!/usr/bin/env bash
# As bibliotecas de desenvolvimento que o build precisa no Ubuntu: a janela (GPUI: fontes,
# Wayland, X11, Vulkan), o áudio (ALSA), os vídeos (GStreamer), o bindgen (libclang) e a libopus das ligações (cmake).
set -euo pipefail
sudo apt-get update -q
sudo apt-get install -y -q --no-install-recommends \
  clang libclang-dev pkg-config perl make cmake \
  libasound2-dev libfontconfig-dev libfreetype-dev \
  libwayland-dev libxkbcommon-dev libxkbcommon-x11-dev libx11-xcb-dev libxcb1-dev libvulkan-dev \
  libglib2.0-dev libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev
