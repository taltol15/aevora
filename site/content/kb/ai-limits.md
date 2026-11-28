---
title: AI limits and usage
description: How Aevora AI allowances work, and what to do when you reach yours.
category: AI
---
# AI limits and usage

Aevora AI meters what each request actually costs, based on the tokens it uses.

| Limit | Default | Set by |
|---|---|---|
| Per person, per day | $0.50 | `AEVORA_AI_DAILY_USD` |
| Owner, per day | $5 | `AEVORA_AI_OWNER_DAILY_USD` |
| Whole server, per month | $20 | `AEVORA_AI_MONTHLY_USD` |

**See your usage:** Settings → AI. Owners also see each person's use this month.

**"You've used today's Aevora AI allowance."** It resets at midnight UTC. Commands Aevora understands on its own (open apps, themes, timers, notes) keep working.

**"This Aevora server has reached its AI budget for the month."** The owner can raise `AEVORA_AI_MONTHLY_USD`.

**Why so cheap?** Quick tasks use a small, fast model. Only the intent bar uses the stronger model.
