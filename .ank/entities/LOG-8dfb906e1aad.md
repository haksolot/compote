---
id: LOG-8dfb906e1aad
type: log
title: "compote-device install <ipa|app> (USB: idevice install_package_with_callback; Wi-Fi:"
created: 2026-12-18T21:48:06Z
author: claude-compote
scope:
  - rust/crates/compote-device/**
  - swift/Sources/XToolSupport/**
  - swift/Sources/XKit/**
about: TASK-966f26e2b980
seq: 2
schema: 4
version: 1
---

 install_package_with_callback_rsd through the tunnel's afc/installation_proxy shims), events uploading / install-progress{percent} / installed; compote-device name (lockdown, or lockdown.remote.trusted over RSD). XKit IntegratedInstaller takes an InstallTarget (device name + install); compote dev and compote install pass HelperInstallTarget, so lockdown/AFC/installation_proxy no longer go through libimobiledevice (device selection still does, via ClientDevice search, until TASK-578b). Verified on the iPhone 15 Pro, iOS 27.3: USB - compote install --usb compote/Hello.app 'Successfully installed!'; compote dev --usb --env dev --disable-console installed and 'Launched.'. Wi-Fi with the cable unplugged (idevice_id -l empty) - compote-device --wifi name 'iPhone de Sean'; --wifi install Hello.ipa installed in 2.8 s; --wifi launch --detach pid 14883. CoreDevice errors now print iOS's NSLocalizedFailureReason instead of the whole NSError dictionary (seen when the iPhone was locked). Installing an already-signed ipa re-signs it under a second XTL- prefix and hit the free account's 3-app limit: pre-existing, filed as TASK-d863.
