---
title: Frequently asked questions
description: Short answers about what Aevora is, what it costs, and where your data lives.
category: Basics
---
# Frequently asked questions

**What is Aevora?**
An operating system that forms around you. It runs in any browser today, syncs across your devices, has AI built in, and has its own app store. Underneath, a new kernel written in Rust is growing so that one day Aevora can run on hardware directly.

**Is it a real operating system?**
Two layers, both real:
- **Aevora OS** (windows, apps, sync, AI) runs in the browser on any device. You can use it today.
- **Aevora Kernel** is a separate, from-scratch kernel. It boots on PCs (in a virtual machine today), and its shell and services run on it.

The plan is to bring the two together.

**Do I need to install anything?**
No. Open your Aevora address. You can [install it as an app](/guide/install-and-offline/) if you like.

**Does it cost money?**
Aevora is self-hosted: whoever runs the server pays for hosting and, if they turn on Aevora AI, for AI usage within the limits they set. Using it as an invited member costs you nothing.

**Where is my data?**
- On your devices, saved locally so you can work offline.
- On your Aevora Cloud, a server its owner runs, in PostgreSQL.

AI keys are encrypted there and never sent back to a browser.

**Who can see my files?**
You, on your signed-in devices. Apps see only what you allow. The server's owner runs the database, so pick a server you trust, or [run your own](/docs/deploy/).

**Does it work in Hebrew?**
Yes. Type to the intent bar in Hebrew, and text in apps and notes lays out right-to-left automatically.

**Can I build apps for it?**
Yes. An app is a manifest plus one HTML file. See the [app SDK](/docs/apps/).
