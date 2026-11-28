---
title: Run your own Aevora
description: Put Aevora on the internet with HTTPS in about ten minutes.
category: Self-hosting
---
# Run your own Aevora

The quickest way is **Railway**: it builds Aevora from GitHub, adds PostgreSQL and gives you an HTTPS address.

1. New project → deploy from your copy of the Aevora repository.
2. Add a PostgreSQL database.
3. Set `DATABASE_URL`, `AEVORA_VAULT_KEY` (32+ random characters, never change it) and `PORT=8787`.
4. Generate a domain for port 8787 and set the health check to `/api/health`.
5. Optional: set `ANTHROPIC_API_KEY` to turn on Aevora AI.

The full steps, custom domains and troubleshooting are in the [deploy guide](/docs/deploy/). Prefer your own machine? `docker compose up` works too.
