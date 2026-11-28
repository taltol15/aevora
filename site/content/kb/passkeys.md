---
title: Passkey problems
description: What to do when creating or using a passkey fails.
category: Troubleshooting
---
# Passkey problems

**"Passkeys need a secure address."**
Browsers allow passkeys only on `https://` addresses (and `localhost`). On a home-network address like `http://192.168.1.20:5173`, use a [link code](/kb/link-a-phone/) instead.

**"The passkey prompt was closed or timed out."**
Try again and confirm with your fingerprint, face or PIN when your device asks.

**"This device already has a passkey for this account."**
You're all set: choose **Sign in with passkey**.

**"This passkey isn't registered with Aevora."**
The passkey belongs to another site or another Aevora server. Sign in on a device that works, then add a passkey here (**Settings → Account → Add a passkey on this device**), or link this device with a code.

**"Origin not allowed."**
The server doesn't know the address you opened. Its owner adds it to `AEVORA_ORIGINS`. See [Deploy](/docs/deploy/).

**Changing your server's domain:** passkeys are tied to the domain where they were created. After a move, sign in with a link code from a device that still works, then add a new passkey.
