# Migration runner (runs sqlx migrate, then exits 0)
FROM rust:1-bookworm

RUN apt-get update && apt-get install -y --no-install-recommends \
    libssl-dev \
    pkg-config \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/*

RUN cargo install sqlx-cli --no-default-features --features postgres --locked

RUN apt-get update && apt-get install -y --no-install-recommends postgresql-client \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY backend/migrations ./migrations
COPY docker/migration-compat ./migration-compat
COPY docker/run-migrations.sh ./run-migrations.sh

CMD ["/bin/sh", "./run-migrations.sh"]
