#!/usr/bin/env bash
set -euo pipefail

if [ "$#" -eq 0 ]; then
  echo "Usage: $0 <package> [package ...]" >&2
  exit 1
fi

write_ubuntu_sources() {
  local dest="$1"
  local uri="$2"
  local codename
  codename=$(. /etc/os-release && echo "${UBUNTU_CODENAME:-$VERSION_CODENAME}")
  printf '%s\n' \
    'Types: deb' \
    "URIs: $uri" \
    "Suites: $codename $codename-updates $codename-backports $codename-security" \
    'Components: main restricted universe multiverse' \
    'Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg' \
    | sudo tee "$dest" > /dev/null
}

default_archive_uri() {
  case "$(dpkg --print-architecture)" in
    amd64|i386) echo "http://archive.ubuntu.com/ubuntu/" ;;
    *) echo "http://ports.ubuntu.com/ubuntu-ports/" ;;
  esac
}

# Work around empty /etc/apt/sources.list.d/ubuntu.sources on some AWS
# ubuntu-26.04 runners (https://github.com/actions/runner-images/issues/15501).
restored_ubuntu_sources=0
if [ -f /etc/apt/sources.list.d/ubuntu.sources ] && [ ! -s /etc/apt/sources.list.d/ubuntu.sources ]; then
  echo "::warning::/etc/apt/sources.list.d/ubuntu.sources is empty; restoring Ubuntu apt sources"
  if [ -s /etc/apt/apt-mirrors.txt ]; then
    write_ubuntu_sources /etc/apt/sources.list.d/ubuntu.sources "mirror+file:/etc/apt/apt-mirrors.txt"
  else
    write_ubuntu_sources /etc/apt/sources.list.d/ubuntu.sources "$(default_archive_uri)"
  fi
  restored_ubuntu_sources=1
fi

if ! sudo apt-get update -o Acquire::Retries=3 || ! apt-get install -s -q "$@" > /dev/null 2>&1; then
  echo "::warning::apt-get update or package lookup failed for ($*); adding canonical Ubuntu archive"
  if [ "$restored_ubuntu_sources" -eq 1 ]; then
    write_ubuntu_sources /etc/apt/sources.list.d/ubuntu.sources "$(default_archive_uri)"
  else
    write_ubuntu_sources /etc/apt/sources.list.d/ubuntu-fallback.sources "$(default_archive_uri)"
  fi
  sudo apt-get update -o Acquire::Retries=3
fi

sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -o Acquire::Retries=3 "$@"
