# Builds the web app, then the `beaver` binary, then assembles a runtime
# image with `beaver serve` and the git/node toolchain a worker needs to run
# Claude Code in a project's worktrees. See docker-compose.yml and
# README.md ("VPS mode") for how this image is run.

FROM node:20-bookworm-slim AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY packaging ./packaging
RUN cargo build --release -p beaver

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
        git ca-certificates curl gnupg \
    && curl -fsSL https://deb.nodesource.com/setup_20.x | bash - \
    && apt-get install -y --no-install-recommends nodejs \
    && npm install -g @anthropic-ai/claude-code \
    && apt-get purge -y curl gnupg \
    && rm -rf /var/lib/apt/lists/*

COPY --from=build /src/target/release/beaver /usr/local/bin/beaver
COPY --from=web /web/dist /app/web/dist

ENV BEAVER_HOME=/data
VOLUME ["/data"]
EXPOSE 7778

ENTRYPOINT ["beaver"]
CMD ["serve", "--addr", "0.0.0.0:7778", "--web", "/app/web/dist"]
