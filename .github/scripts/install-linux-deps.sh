#!/usr/bin/env bash
# Install the system packages the Linux CI jobs build against.
#
# Some ubuntu-26.04 runners (image 20261207.23, runs 48539059705, 48555231233,
# 48560212764) come up without the Ubuntu archive in their apt sources:
# apt-get update reaches only packages.microsoft.com, and libkrb5-dev is then
# "Unable to locate". When that happens, add the archive the healthy runners
# use (azure.archive.ubuntu.com, deb822) and try again.
set -uo pipefail

packages=(openssl libkrb5-dev)

install() {
  sudo apt-get update && sudo apt-get install -y "${packages[@]}"
}

for attempt in 1 2 3; do
  install && exit 0
  echo "apt attempt $attempt failed"
  if ! apt-cache policy 2>/dev/null | grep -q 'archive.ubuntu.com'; then
    codename="$(. /etc/os-release && echo "$VERSION_CODENAME")"
    echo "no Ubuntu archive in the apt sources; adding one for $codename"
    sudo tee /etc/apt/sources.list.d/ci-ubuntu-archive.sources > /dev/null <<EOF
Types: deb
URIs: http://azure.archive.ubuntu.com/ubuntu/
Suites: $codename $codename-updates $codename-security
Components: main universe
Signed-By: /usr/share/keyrings/ubuntu-archive-keyring.gpg
EOF
  fi
  sleep 15
done
exit 1
