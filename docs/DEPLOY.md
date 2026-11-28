# Deploying Aevora Cloud

Aevora Cloud is one service: it serves the OS, the API and sync from one HTTPS address, and stores everything in PostgreSQL.

## Railway (recommended)

Railway builds the repository's `Dockerfile`, runs PostgreSQL next to it, and gives the service an HTTPS domain. Aevora reads Railway's own variables, so it finds its public address automatically.

1. **Create the project.** In Railway: *New Project → Deploy from GitHub repo → taltol15/aevora*. Allow Railway to access the repository if it asks.
2. **Pick the branch.** In the service: *Settings → Source → Branch*. Choose the branch you want to run (for example `main`, or the current development branch).
3. **Add the database.** In the project: *+ Create → Database → PostgreSQL*.
4. **Set the service's variables** (service → *Variables*):

   | Variable | Value |
   |---|---|
   | `DATABASE_URL` | `${{Postgres.DATABASE_URL}}` (a reference to the database; Railway offers it in the variable picker) |
   | `AEVORA_VAULT_KEY` | 32+ random characters, e.g. a generated password from your password manager, or the output of `openssl rand -base64 32` |
   | `PORT` | `8787` |

   **Keep `AEVORA_VAULT_KEY` safe and never change it.** It encrypts the AI key vault and the Store's signing key. If it's lost, stored AI keys are lost too.
5. **Make it public.** *Settings → Networking → Generate Domain*, target port `8787`. You get an address like `https://aevora-production.up.railway.app`.
6. **Health check.** *Settings → Deploy → Healthcheck Path*: `/api/health`.
7. **Deploy** (Railway redeploys after variable changes). The log should show:

   ```
   ◆ Aevora Cloud listening on :8787  (db: postgres, production)
     open Aevora at: https://aevora-production.up.railway.app
   ```

Open that address on any device. Passkeys work everywhere because it's HTTPS. On a phone, use *Add to Home Screen* to install Aevora as an app.

### Custom domain

Add the domain under *Settings → Networking*, then set `AEVORA_ORIGINS=https://your.domain`. To keep the Railway address working too, list both: `https://your.domain,https://aevora-production.up.railway.app`. Passkeys are tied to the domain where they were created, so choose your long-term domain early.

### If something's wrong

| Log says | Fix |
|---|---|
| `AEVORA_VAULT_KEY is not set` | Add the variable (step 4) |
| `DATABASE_URL is not set` | Add PostgreSQL and the `DATABASE_URL` reference (steps 3–4) |
| `Can't decrypt the Store signing key` | `AEVORA_VAULT_KEY` was changed. Put the original value back |
| Passkey sign-up fails with "Origin not allowed" | You're opening Aevora at an address that isn't in `AEVORA_ORIGINS` (custom domain without the variable) |

## Anywhere else (Docker)

```bash
export AEVORA_VAULT_KEY="$(openssl rand -base64 32)"
docker compose up --build        # PostgreSQL + Aevora on :8787
```

Put it behind an HTTPS reverse proxy (Caddy, nginx, Cloudflare Tunnel), and set `AEVORA_ORIGINS` to the public address and `AEVORA_TRUST_PROXY=1`.

## Variables

| Variable | Required | Meaning |
|---|---|---|
| `DATABASE_URL` | in production | PostgreSQL connection string |
| `AEVORA_VAULT_KEY` | in production | 32+ random characters (or base64 of 32 bytes). Never change it |
| `AEVORA_ORIGINS` | no | Public addresses, comma-separated. Default: the Railway domain, or localhost in development |
| `PORT` | no | Port to listen on (default 8787) |
| `AEVORA_TRUST_PROXY` | no | `1` behind a reverse proxy (automatic on Railway) |
| `AEVORA_STORE_KEY` | no | Ed25519 PKCS#8 key (base64) to sign Store packages. If it isn't set, one is created and kept, encrypted, in the database |
| `AEVORA_SEED_DIR` | no | Folder of apps to publish on start (default `examples/apps`; `none` to skip) |
| `ANTHROPIC_API_KEY` | no | Turns on Aevora AI for everyone signed in |
| `AEVORA_AI_DAILY_USD` / `AEVORA_AI_OWNER_DAILY_USD` / `AEVORA_AI_MONTHLY_USD` | no | Spend caps in dollars (defaults 0.5 / 5 / 20) |
| `AEVORA_REGISTRATION` | no | `invite` (default in production) or `open` |

Production mode turns on automatically on Railway or with `NODE_ENV=production` (the Docker image sets it). In production the server refuses to start without `DATABASE_URL` and `AEVORA_VAULT_KEY`, so data can't silently land on a throwaway disk.
