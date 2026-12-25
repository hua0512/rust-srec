#!/bin/bash
# As in the script of the deb: where no user namespaces can be made, Chromium's
# sandbox needs this helper to run as root.
helper=/opt/rust-srec/chrome-sandbox
if [ -e "$helper" ]; then
  if [ -L /proc/self/ns/user ] && unshare --user true; then
    chmod 0755 "$helper" || true
  else
    chmod 4755 "$helper" || true
  fi
fi
if command -v update-desktop-database >/dev/null; then
  update-desktop-database -q /usr/share/applications || true
fi
if command -v gtk-update-icon-cache >/dev/null; then
  gtk-update-icon-cache -q /usr/share/icons/hicolor || true
fi
