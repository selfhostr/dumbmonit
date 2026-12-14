# syntax=docker/dockerfile:1

# Relais de notifications des applications mobiles (Web Push → FCM ou APNs) :
# routes DumbMonit (/v1/*) et routes compatibles Plimail (/register, /push).
# Contexte de construction : la racine du dépôt (le relais est un membre du
# workspace et partage son Cargo.lock).
#
#   docker build -f crates/push-relay/Dockerfile -t dumbmonit-push-relay .
#
# Voir docs/development/push-relay.md pour la configuration et le déploiement.

# ---------------------------------------------------------------------------
# Binaire statique musl, même image de base que le serveur (Dockerfile racine).
# ---------------------------------------------------------------------------
FROM rust:1-alpine@sha256:0cce0a5e0e8ba67b455257a3a02a1d99005f382748789d6464460028810f1627 AS builder

# aws-lc-rs (rustls, jsonwebtoken) compile du C : musl-dev, gcc et make. Ils
# n'entrent pas dans le binaire au-delà de la libc statique.
RUN apk add --no-cache musl-dev gcc make

WORKDIR /build

# Dépendances d'abord, sur des sources factices : le cache Docker survit à
# toute modification du code du relais. Le workspace exige que chaque membre
# ait son manifeste et une source par cible déclarée.
COPY Cargo.toml Cargo.lock ./
COPY crates/proto/Cargo.toml crates/proto/
COPY crates/collectors/Cargo.toml crates/collectors/
COPY crates/pack/Cargo.toml crates/pack/
COPY crates/server/Cargo.toml crates/server/
COPY crates/api/Cargo.toml crates/api/
COPY crates/core/Cargo.toml crates/core/
COPY crates/alerting-model/Cargo.toml crates/alerting-model/
COPY crates/alert-rules/Cargo.toml crates/alert-rules/
COPY crates/migrations/Cargo.toml crates/migrations/
COPY crates/web-assets/Cargo.toml crates/web-assets/
COPY crates/dumbmonit/Cargo.toml crates/dumbmonit/
COPY crates/agent/Cargo.toml crates/agent/
COPY crates/cli/Cargo.toml crates/cli/
COPY crates/push-relay/Cargo.toml crates/push-relay/
RUN mkdir -p crates/proto/src crates/collectors/src crates/pack/src crates/server/src crates/api/src crates/core/src crates/alerting-model/src crates/alert-rules/src crates/migrations/src crates/web-assets/src crates/dumbmonit/src crates/agent/src crates/cli/src crates/push-relay/src \
 && echo '' > crates/proto/src/lib.rs \
 && echo '' > crates/collectors/src/lib.rs \
 && echo '' > crates/pack/src/lib.rs \
 && echo '' > crates/server/src/lib.rs \
 && echo '' > crates/api/src/lib.rs \
 && echo '' > crates/core/src/lib.rs \
 && echo '' > crates/alerting-model/src/lib.rs \
 && echo '' > crates/alert-rules/src/lib.rs \
 && echo '' > crates/migrations/src/lib.rs \
 && echo '' > crates/web-assets/src/lib.rs \
 && echo '' > crates/push-relay/src/lib.rs \
 && echo 'fn main() {}' > crates/dumbmonit/src/main.rs \
 && echo 'fn main() {}' > crates/agent/src/main.rs \
 && echo 'fn main() {}' > crates/cli/src/main.rs \
 && echo 'fn main() {}' > crates/push-relay/src/main.rs \
 && cargo build --release --locked -p dumbmonit-push-relay \
 && rm -rf crates/push-relay/src

COPY crates/push-relay crates/push-relay

# Sans cela, cargo réutiliserait les artefacts des sources factices.
RUN touch crates/push-relay/src/lib.rs crates/push-relay/src/main.rs \
 && cargo build --release --locked -p dumbmonit-push-relay \
 && strip target/release/dumbmonit-push-relay

# ---------------------------------------------------------------------------
# Image finale : le binaire et les racines TLS (FCM et l'échange OAuth2 de
# Google passent en HTTPS), rien d'autre. Utilisateur non root, numérique
# (pas de /etc/passwd dans une image scratch).
# ---------------------------------------------------------------------------
FROM scratch

COPY --from=builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=builder /build/target/release/dumbmonit-push-relay /dumbmonit-push-relay

USER 65532:65532
ENV RELAY_LISTEN=0.0.0.0:8080
EXPOSE 8080
ENTRYPOINT ["/dumbmonit-push-relay"]
