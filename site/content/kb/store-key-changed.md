---
title: "The Store's signing key changed"
description: What this warning means and how to resolve it.
category: Troubleshooting
---
# "The Store's signing key changed"

Your device remembers the key that signs Store apps the first time it installs something (a security practice called *pinning*). If the server starts signing with a different key, your device refuses to install, in case someone is tampering.

**If the server's owner changed the key on purpose** (for example after rebuilding the server), open **Settings → About → Trust the Store's current key**, then install again.

**If you didn't expect this,** ask the server's owner before trusting the new key.

Owners: keep `AEVORA_VAULT_KEY` the same across deploys and the Store key stays the same automatically.
