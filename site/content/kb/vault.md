---
title: Keep your AI key in the vault
description: Store your own Anthropic or OpenAI key encrypted on your server, usable from every device.
category: AI
---
# Keep your AI key in the vault

If you use your own Anthropic or OpenAI key instead of Aevora AI:

1. Sign in to Aevora ID.
2. **Settings → AI** → choose the provider and paste your key.
3. Choose **Move key to vault**.

The key is encrypted on your Aevora Cloud (AES-256-GCM) and removed from the browser. AI requests go through your server, which adds the key. No browser ever sees it again, and all your devices can use it.

Remove it any time with **Remove from vault**. To use a different key, remove it, then move the new one in.

> A Claude.ai or ChatGPT subscription isn't an API key. Create keys at console.anthropic.com or platform.openai.com.
