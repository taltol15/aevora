---
title: How apps are kept safe
description: The sandbox, permissions and signatures behind every Aevora app.
category: Apps
---
# How apps are kept safe

**A sealed room.** Each app runs in its own sandboxed frame with no access to Aevora's page, storage, cookies or other apps.

**One door, with a guard.** An app talks to Aevora only over a private channel. Every request is checked against the permissions you approved. Without "Read your files", a request to read a file is refused, whatever the app tries.

**No surprise internet.** Apps can't connect anywhere unless they list the exact address, and you see that address before installing.

**No hidden code.** Apps can't download or `eval` new code at runtime.

**Signed.** Every Store version is signed by the Store. Aevora checks the signature before installing and before every launch, so a package changed after publishing won't run.

**Stopped if it misbehaves.** If an app tries to leave its sandbox (for example by navigating away), Aevora stops it and tells you.

**Your call.** Turn any permission off in **Store → Installed**, or uninstall the app and its data.

Apps from a file (not the Store) are marked **Unsigned**, with a warning before install.
