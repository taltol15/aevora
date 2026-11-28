# Aevora Cloud + the Aevora OS shell, served from one origin.
FROM node:22-slim AS build
WORKDIR /app
RUN corepack enable
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml tsconfig.base.json ./
COPY apps/shell/package.json apps/shell/
COPY apps/cloud/package.json apps/cloud/
COPY packages/core/package.json packages/core/
COPY packages/ai/package.json packages/ai/
COPY packages/sync/package.json packages/sync/
COPY packages/sdk/package.json packages/sdk/
RUN pnpm install --frozen-lockfile
COPY . .
RUN pnpm --filter @aevora/shell build

FROM node:22-slim
WORKDIR /app
ENV NODE_ENV=production \
    PORT=8787 \
    AEVORA_SHELL_DIR=/app/apps/shell/dist \
    AEVORA_DATA_DIR=/data
COPY --from=build /app /app
# /data holds embedded-database files when DATABASE_URL is not set. Mount a volume there
# (docker compose does); hosted platforms like Railway use PostgreSQL instead.
RUN mkdir -p /data && chown node:node /data
USER node
EXPOSE 8787
WORKDIR /app/apps/cloud
CMD ["node", "--import", "tsx", "src/main.ts"]
