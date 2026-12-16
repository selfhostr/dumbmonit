# syntax=docker/dockerfile:1

# ---------------------------------------------------------------------------
# Construction de l'interface web. Node n'existe que dans cette étape : l'image
# finale ne contient que le binaire Rust, qui embarque le résultat.
# ---------------------------------------------------------------------------
FROM --platform=$BUILDPLATFORM node:22-alpine@sha256:0a7108bf6c7bf5de370ffb1a3ed6be93d405b43ff159f681a8d18c0e2bc2e402 AS web

# La page d'aide importe `docs/notifications.md` depuis la racine du dépôt : on
# reproduit la même arborescence (`/src/web` et `/src/docs`) pour que l'import
# relatif reste identique en dev et dans l'image.
WORKDIR /src/web
COPY web/package.json web/package-lock.json* ./
RUN npm ci
COPY docs/ /src/docs/
COPY web/ ./
# Identifiant de version de l'application web (voir web/vite.config.ts) : le
# commit, sinon sa date. Sans l'un ni l'autre, SvelteKit prend l'heure de la
# construction et le résultat n'est plus reproductible.
ARG DUMBMONIT_BUILD=""
ARG SOURCE_DATE_EPOCH
RUN npm run build

# L'interface seule, pour comparer deux constructions (reproducible.yml) :
#   docker buildx build --target web-dist --output type=local,dest=dist/web .
FROM scratch AS web-dist
COPY --from=web /src/web/build /

# ---------------------------------------------------------------------------
# Compilation du serveur en binaire statique musl, en croisé avec zig : l'étape
# tourne toujours sur la plateforme de construction, et l'image arm64 ne passe
# pas par l'émulation (QEMU), des heures plus lente. Même chaîne que l'agent.
# libsqlite3-sys compile SQLite depuis ses sources avec `zig cc`.
# ---------------------------------------------------------------------------
FROM --platform=$BUILDPLATFORM ghcr.io/rust-cross/cargo-zigbuild:0.24.1@sha256:3abe26afb5537ea225c223c6790c1bf056271ef51ea52d2c4e343c569c8f129a AS builder

ARG RUST_TOOLCHAIN=1.99.0
ARG TARGETARCH
RUN case "$TARGETARCH" in \
      amd64) echo x86_64-unknown-linux-musl > /target ;; \
      arm64) echo aarch64-unknown-linux-musl > /target ;; \
      *) echo "unsupported platform: $TARGETARCH" >&2; exit 1 ;; \
    esac \
 && rustup toolchain install "$RUST_TOOLCHAIN" --profile minimal --target "$(cat /target)" \
 && rustup default "$RUST_TOOLCHAIN"

ARG CARGO_BUILD_JOBS

WORKDIR /build

# Les dépendances sont compilées avant le code applicatif, avec des sources
# factices : le cache Docker survit alors à toute modification de nos fichiers.
COPY Cargo.toml Cargo.lock ./
COPY crates/proto/Cargo.toml crates/proto/
COPY crates/collectors/Cargo.toml crates/collectors/
COPY crates/pack/Cargo.toml crates/pack/
COPY crates/server/Cargo.toml crates/server/
COPY crates/api/Cargo.toml crates/api/
COPY crates/dumbmonit/Cargo.toml crates/dumbmonit/
COPY crates/core/Cargo.toml crates/core/
COPY crates/alerting-model/Cargo.toml crates/alerting-model/
COPY crates/alert-rules/Cargo.toml crates/alert-rules/
COPY crates/migrations/Cargo.toml crates/migrations/
COPY crates/web-assets/Cargo.toml crates/web-assets/
COPY crates/agent/Cargo.toml crates/agent/
COPY crates/cli/Cargo.toml crates/cli/
COPY crates/push-relay/Cargo.toml crates/push-relay/
# Une source factice par cible déclarée dans les manifestes — bibliothèques
# incluses, sans quoi cargo échoue avant même de compiler les dépendances.
# L'agent n'est pas compilé ici (il l'est dans l'étape `agent`, pour trois
# plateformes), mais son manifeste doit exister pour que le workspace se charge.
RUN mkdir -p crates/proto/src crates/collectors/src crates/pack/src crates/server/src \
      crates/api/src crates/dumbmonit/src \
      crates/core/src crates/alerting-model/src crates/alert-rules/src \
      crates/migrations/src crates/web-assets/src crates/agent/src crates/cli/src crates/push-relay/src \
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
 && echo 'fn main() {}' > crates/dumbmonit/src/main.rs \
 && echo 'fn main() {}' > crates/agent/src/main.rs \
 && echo 'fn main() {}' > crates/cli/src/main.rs \
 && echo '' > crates/push-relay/src/lib.rs \
 && echo 'fn main() {}' > crates/push-relay/src/main.rs \
 && cargo zigbuild --release --locked -p dumbmonit --target "$(cat /target)" \
 && rm -rf crates/proto/src crates/collectors/src crates/pack/src crates/server/src \
      crates/api/src crates/dumbmonit/src \
      crates/core/src crates/alerting-model/src crates/alert-rules/src \
      crates/migrations/src crates/web-assets/src

# La coquille de l'agent reste en place : ses vraies sources ne servent à rien
# ici, et les copier ferait recompiler le serveur à chaque retouche de l'agent.
# Seuls les scripts d'installation sont nécessaires : le serveur les incorpore
# (`include_str!`) pour les servir sur `/install.sh` et `/install.ps1`.
COPY crates/proto crates/proto
COPY crates/collectors crates/collectors
COPY crates/pack crates/pack
COPY crates/server crates/server
COPY crates/api crates/api
COPY crates/dumbmonit crates/dumbmonit
COPY crates/core crates/core
COPY crates/alerting-model crates/alerting-model
COPY crates/alert-rules crates/alert-rules
COPY crates/migrations crates/migrations
COPY crates/web-assets crates/web-assets
COPY crates/agent/install crates/agent/install
COPY profiles profiles
# Fichiers du bandeau pour sites tiers, incorporés au binaire (`crates/api/src/api/integrations.rs`).
COPY integrations integrations
# L'interface est incorporée au binaire à la compilation : elle doit être présente
# avant `cargo build`, sinon `rust_embed` produit un serveur sans interface.
COPY --from=web /src/web/build web/build

# Commit affiché dans l'interface (barre du haut, Réglages → About). La CI le
# passe en `--build-arg` ; vide, l'interface n'affiche que le numéro de version.
ARG DUMBMONIT_BUILD=""

# Sans cela, cargo réutiliserait les artefacts des sources factices.
RUN touch crates/proto/src/lib.rs crates/collectors/src/lib.rs crates/pack/src/lib.rs \
      crates/server/src/lib.rs \
      crates/api/src/lib.rs \
      crates/core/src/lib.rs \
      crates/alerting-model/src/lib.rs \
      crates/alert-rules/src/lib.rs \
      crates/migrations/src/lib.rs \
      crates/web-assets/src/lib.rs \
      crates/dumbmonit/src/main.rs \
 && cargo zigbuild --release --locked -p dumbmonit --target "$(cat /target)" \
 && mkdir -p /out && cp "target/$(cat /target)/release/dumbmonit" /out/dumbmonit

# Répertoires vides recopiés dans l'image finale avec le bon propriétaire : une
# image `scratch` n'a ni `mkdir` ni `chown` (voir l'étape finale).
RUN mkdir -p /empty

# Le serveur seul, pour comparer deux constructions (reproducible.yml) :
#   docker buildx build --target server-dist --output type=local,dest=dist/server .
FROM scratch AS server-dist
COPY --from=builder /out/dumbmonit /dumbmonit

# ---------------------------------------------------------------------------
# Compilation croisée de l'agent, pour les quatre plateformes que le serveur sait
# livrer sur /download/… (voir crates/server/src/web/agent_files.rs).
#
# Toujours exécutée sur la plateforme de construction : zig fait office d'éditeur
# de liens pour chaque cible, il n'y a donc rien à émuler, et l'image multi-arch
# ne compile pas quatre fois l'agent sous QEMU.
#
# macOS n'est pas ici, et ne peut pas y être : son édition de liens réclame le
# SDK d'Apple, que sa licence interdit de redistribuer. Les binaires macOS sont
# construits sur un exécuteur macOS et attachés à chaque version publiée
# (.github/workflows/release.yml) ; le serveur explique où les prendre.
# ---------------------------------------------------------------------------
FROM --platform=$BUILDPLATFORM ghcr.io/rust-cross/cargo-zigbuild:0.24.1@sha256:3abe26afb5537ea225c223c6790c1bf056271ef51ea52d2c4e343c569c8f129a AS agent

# L'image embarque un rustc plus ancien que ce qu'exigent nos dépendances
# (sysinfo demande 1.95) : la chaîne est donc installée explicitement, à une
# version fixe, pour que l'agent livré ne dépende pas de la date de construction.
ARG RUST_TOOLCHAIN=1.99.0
ARG AGENT_TARGETS="x86_64-unknown-linux-musl aarch64-unknown-linux-musl x86_64-pc-windows-gnu x86_64-unknown-freebsd"
RUN rustup toolchain install "$RUST_TOOLCHAIN" --profile minimal \
      --target $(echo "$AGENT_TARGETS" | tr ' ' ',') \
 && rustup default "$RUST_TOOLCHAIN"

# L'agent tourne sur des machines modestes et se télécharge depuis le serveur :
# on privilégie la taille. Ces variables l'emportent sur le profil du workspace,
# qui reste taillé pour le serveur.
ENV CARGO_PROFILE_RELEASE_OPT_LEVEL=s \
    CARGO_PROFILE_RELEASE_LTO=fat

# Construction reproductible : l'éditeur de liens de zig (lld) inscrit dans
# l'en-tête PE de l'agent Windows l'heure de l'édition de liens, sauf si
# SOURCE_DATE_EPOCH est posée. Valeur fixe, quel que soit l'appelant : deux
# constructions du même commit donnent le même .exe (et tout autre outil qui
# la lirait obtient la même date ; docs/development/reproducible-builds.md).
ENV SOURCE_DATE_EPOCH=0

# Parallélisme de cargo, à brider sur une machine partagée
# (`--build-arg CARGO_BUILD_JOBS=4`). Sans valeur, la variable n'existe pas et
# cargo prend tous les cœurs, comme en CI.
ARG CARGO_BUILD_JOBS

WORKDIR /build

# FreeBSD : zig fournit la libc, pas les autres bibliothèques de la base, dont
# `sysinfo` et `libc` réclament quatre : libgeom, libdevstat, libkvm et
# libprocstat. Chacune est remplacée ici par une bibliothèque factice au SONAME
# de la vraie (FreeBSD 13 à 15) : l'éditeur de liens inscrit la dépendance, et
# c'est la bibliothèque de la base qui est chargée sur la machine.
#
# Elles sont passées par leur chemin plutôt que par `-L` : zig fournit déjà
# des `libkvm.so` et `libdevstat.so` vides, qui passeraient devant les nôtres.
# Posées avant la compilation des dépendances : le binaire factice ci-dessous
# est déjà lié contre `sysinfo`.
COPY crates/agent/freebsd /opt/freebsd-stubs
RUN cd /opt/freebsd-stubs \
 && for lib in libgeom:5 libdevstat:7 libkvm:7 libprocstat:1; do \
      name="${lib%%:*}"; major="${lib##*:}"; \
      zig cc -target x86_64-freebsd -shared -Wl,-soname,"$name.so.$major" \
        -o "$name.so" "$name.c" || exit 1; \
    done
ENV CARGO_TARGET_X86_64_UNKNOWN_FREEBSD_RUSTFLAGS="-L native=/opt/freebsd-stubs \
-C link-arg=/opt/freebsd-stubs/libgeom.so -C link-arg=/opt/freebsd-stubs/libdevstat.so \
-C link-arg=/opt/freebsd-stubs/libkvm.so -C link-arg=/opt/freebsd-stubs/libprocstat.so"

# Même principe que pour le serveur : dépendances d'abord, sur des sources
# factices. Le manifeste du workspace exige que chaque membre existe, d'où la
# coquille du serveur, qui n'est pas compilé ici et reste factice jusqu'au bout.
COPY Cargo.toml Cargo.lock ./
COPY crates/proto/Cargo.toml crates/proto/
COPY crates/collectors/Cargo.toml crates/collectors/
COPY crates/pack/Cargo.toml crates/pack/
COPY crates/server/Cargo.toml crates/server/
COPY crates/api/Cargo.toml crates/api/
COPY crates/dumbmonit/Cargo.toml crates/dumbmonit/
COPY crates/core/Cargo.toml crates/core/
COPY crates/alerting-model/Cargo.toml crates/alerting-model/
COPY crates/alert-rules/Cargo.toml crates/alert-rules/
COPY crates/migrations/Cargo.toml crates/migrations/
COPY crates/web-assets/Cargo.toml crates/web-assets/
COPY crates/agent/Cargo.toml crates/agent/
COPY crates/cli/Cargo.toml crates/cli/
COPY crates/push-relay/Cargo.toml crates/push-relay/
RUN mkdir -p crates/proto/src crates/collectors/src crates/pack/src crates/server/src \
      crates/api/src crates/dumbmonit/src \
      crates/core/src crates/alerting-model/src crates/alert-rules/src \
      crates/migrations/src crates/web-assets/src crates/agent/src crates/cli/src crates/push-relay/src \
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
 && echo 'fn main() {}' > crates/dumbmonit/src/main.rs \
 && echo 'fn main() {}' > crates/agent/src/main.rs \
 && echo 'fn main() {}' > crates/cli/src/main.rs \
 && echo '' > crates/push-relay/src/lib.rs \
 && echo 'fn main() {}' > crates/push-relay/src/main.rs \
 && cargo zigbuild --release --locked -p dumbmonit-agent \
      $(for t in $AGENT_TARGETS; do echo "--target $t"; done) \
 && rm -rf crates/proto/src crates/collectors/src crates/pack/src crates/agent/src

COPY crates/proto crates/proto
# Les intégrations déclarées en YAML (Meraki, PAN-OS…), qu'un relais exécute aussi.
COPY crates/pack crates/pack
# Les collecteurs (et les profils SNMP qu'ils incorporent) : c'est ce qui permet
# à l'agent d'interroger, en mode relais, les équipements de son propre site.
COPY crates/collectors crates/collectors
COPY profiles profiles
COPY crates/agent crates/agent

# Les binaires prennent les noms exacts que les scripts d'installation demandent.
RUN touch crates/proto/src/lib.rs crates/collectors/src/lib.rs crates/pack/src/lib.rs crates/agent/src/main.rs \
 && cargo zigbuild --release --locked -p dumbmonit-agent \
      $(for t in $AGENT_TARGETS; do echo "--target $t"; done) \
 && mkdir -p /agents \
 && cp target/x86_64-unknown-linux-musl/release/dumbmonit-agent  /agents/dumbmonit-agent-linux-x86_64 \
 && cp target/aarch64-unknown-linux-musl/release/dumbmonit-agent /agents/dumbmonit-agent-linux-aarch64 \
 && cp target/x86_64-pc-windows-gnu/release/dumbmonit-agent.exe  /agents/dumbmonit-agent-windows-x86_64.exe \
 && cp target/x86_64-unknown-freebsd/release/dumbmonit-agent  /agents/dumbmonit-agent-freebsd-x86_64 \
 && ls -l /agents

# ---------------------------------------------------------------------------
# Les binaires seuls, pour les sortir de la construction sans rien d'autre :
#
#   docker buildx build --target agent-dist --output type=local,dest=dist/agent .
#
# C'est ce que fait la publication d'une version (.github/workflows/release.yml)
# pour les attacher à la page de la version, à côté des binaires macOS.
# ---------------------------------------------------------------------------
FROM scratch AS agent-dist
COPY --from=agent /agents /

# ---------------------------------------------------------------------------
# Image de l'agent (ghcr.io/selfhostr/dumbmonit-agent) : le binaire de la
# plateforme cible et les racines TLS, rien d'autre. Construite avec
# `--target agent-image` ; l'image par défaut reste celle du serveur, plus bas.
#
# Le binaire vient de l'étape `agent`, qui compile pour toutes les plateformes
# sur la machine de construction : on choisit ici celui de la plateforme
# demandée (TARGETARCH vaut `amd64` ou `arm64`).
# ---------------------------------------------------------------------------
FROM alpine:3.24@sha256:294b683cb724975bec92580e1e685676bd4b50bda910ddb8c51d4cabeaec77e6 AS agent-pick
ARG TARGETARCH
COPY --from=agent /agents /agents
RUN case "$TARGETARCH" in \
      amd64) cp /agents/dumbmonit-agent-linux-x86_64  /dumbmonit-agent ;; \
      arm64) cp /agents/dumbmonit-agent-linux-aarch64 /dumbmonit-agent ;; \
      *) echo "unsupported platform: $TARGETARCH" >&2; exit 1 ;; \
    esac

FROM scratch AS agent-image

# Racines TLS : le serveur central est en HTTPS derrière un mandataire dès
# qu'il est joint à travers l'internet, et les équipements relayés (Proxmox,
# Synology…) le sont souvent aussi. Monter un autre fichier à cet emplacement
# fait reconnaître une autorité privée. Prises dans l'étape `agent` plutôt que
# `builder` : cette image se construit alors sans compiler le serveur ni l'interface.
COPY --from=agent /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=agent-pick /dumbmonit-agent /dumbmonit-agent

# Tout se règle par l'environnement : DUMBMONIT_AGENT_URL, DUMBMONIT_AGENT_TOKEN,
# et, pour un relais, DUMBMONIT_AGENT_RELAY=true et DUMBMONIT_AGENT_SITE.
# Un fichier de configuration monté sur /etc/dumbmonit/agent.yaml est lu aussi.
# Sans socket Docker monté, la découverte des conteneurs est simplement ignorée.
# L'agent en conteneur ne se met jamais à jour lui-même : c'est l'image qu'on
# met à jour, et il le dit au serveur.
ENV DUMBMONIT_AGENT_CONTAINER=1
ENTRYPOINT ["/dumbmonit-agent"]

# ---------------------------------------------------------------------------
# VictoriaMetrics, tel que publié par ses auteurs : un binaire Go statique. Il
# est recopié dans l'image finale et lancé par le serveur quand aucune instance
# externe n'est désignée (DUMBMONIT_VM_URL) — un seul conteneur suffit.
# Version épinglée : le serveur en connaît les options.
# ---------------------------------------------------------------------------
FROM victoriametrics/victoria-metrics:v1.157.0@sha256:322a7a92fdcc269280e9c38af94c83bc76827a31b792acbc60e44394e7f29c20 AS victoriametrics

# ---------------------------------------------------------------------------
# Signatures Ed25519 des binaires de l'agent (`<binaire>.sig`), que l'agent
# vérifie avant de se mettre à jour. Vide ici : release.yml la remplace
# (`--build-context agent-signatures=…`) par les signatures faites avec la clé
# de publication, hors de la construction. La clé n'entre ainsi ni dans
# l'image ni dans un cache, et les binaires restent exactement ceux,
# reproductibles, de l'étape `agent` (docs/development/agent-signing.md).
# ---------------------------------------------------------------------------
FROM scratch AS agent-signatures

# ---------------------------------------------------------------------------
# VictoriaLogs, même principe : un binaire Go statique, lancé par le serveur
# seulement quand l'administrateur active le stockage des journaux (désactivé
# par défaut). Le même binaire VictoriaMetrics sert aussi de second magasin
# pour l'historique long (/data/vm-long), il n'y a donc rien d'autre à ajouter.
# Version épinglée par son condensé d'index multi-architecture.
# ---------------------------------------------------------------------------
FROM victoriametrics/victoria-logs:v1.54.0@sha256:ee4e820cac3721f5f5d91641b950c22439593adc4224f9655e5333d5a84c1dfe AS victorialogs

# ---------------------------------------------------------------------------
# Image finale : le serveur, VictoriaMetrics, VictoriaLogs et rien d'autre.
# ---------------------------------------------------------------------------
FROM scratch

# Racines TLS pour les notifications sortantes (Discord, ntfy, SMTP) et les
# intégrations en HTTPS. Monter un autre fichier à cet emplacement permet de faire
# reconnaître une autorité de certification privée.
COPY --from=builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=builder /out/dumbmonit /dumbmonit
# VictoriaMetrics embarqué ; `DUMBMONIT_VM_BINARY` permet d'en désigner un autre.
COPY --from=victoriametrics /victoria-metrics-prod /victoria-metrics-prod
# VictoriaLogs embarqué (optionnel, activé dans Réglages → Système) ;
# `DUMBMONIT_VLOGS_BINARY` permet d'en désigner un autre.
COPY --from=victorialogs /victoria-logs-prod /victoria-logs-prod
# Binaires de l'agent, servis sur /download/… aux machines qui s'installent.
# `DUMBMONIT_AGENT_DIR` permet d'en monter d'autres à la place.
COPY --from=agent /agents /agents
# Et leurs signatures, quand la publication en a fait.
COPY --from=agent-signatures / /agents/

# Le serveur ne tourne pas en root : l'image est en 65532:65532 (numérique,
# pas de `/etc/passwd`), et `/data` est créé ici à ce nom — Docker recopie le
# propriétaire dans un volume nommé neuf, rien à corriger. Pour un bind mount
# qui appartient à l'hôte, lancer le conteneur en `user: "0:0"` (c'est ce que
# fait docker-compose.yml) : le serveur remet alors `/data` à 65532 (ou à
# PUID/PGID), sans suivre de lien, puis abandonne root pour de bon avant toute
# autre chose (crates/server/src/privileges.rs). `/tmp` est ouvert à tous en
# écriture, quel que soit l'utilisateur, pour une racine en lecture seule.
COPY --from=builder --chown=65532:65532 /empty /data
COPY --from=builder --chmod=1777 /empty /tmp

ENV DUMBMONIT_BIND=0.0.0.0:8080 \
    DUMBMONIT_DATA_DIR=/data \
    DUMBMONIT_AGENT_DIR=/agents \
    DUMBMONIT_VM_BINARY=/victoria-metrics-prod \
    DUMBMONIT_VLOGS_BINARY=/victoria-logs-prod

VOLUME ["/data"]
# 8080 : interface web, HTTPS seulement (le clair y est renvoyé vers HTTPS).
# 8443 : canal chiffré des agents (TLS 1.3, mTLS), le
# seul à publier pour des agents sur d'autres réseaux.
EXPOSE 8080 8443

# Santé du conteneur (Docker, Portainer, Unraid) : l'image n'a ni shell ni curl,
# le binaire se sonde lui-même en HTTPS sur DUMBMONIT_BIND (voir healthcheck.rs).
HEALTHCHECK --interval=30s --timeout=5s --start-period=60s --retries=3 \
    CMD ["/dumbmonit", "healthcheck"]

USER 65532:65532
ENTRYPOINT ["/dumbmonit"]
