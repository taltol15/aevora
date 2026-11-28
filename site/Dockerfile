# The Aevora website: built from site/content and /docs, served by Caddy.
# Build from the repository root: docker build -f site/Dockerfile .
FROM node:22-slim AS build
WORKDIR /app
COPY package.json ./
COPY docs docs
COPY site site
RUN cd site && npm install --no-save --no-audit --no-fund marked@18.2.0
ARG AEVORA_APP_URL
RUN cd site && node build.mjs

FROM caddy:2.8.4-alpine
COPY site/Caddyfile /etc/caddy/Caddyfile
COPY --from=build /app/site/dist /srv
EXPOSE 8080
