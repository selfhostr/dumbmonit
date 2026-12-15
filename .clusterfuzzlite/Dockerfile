FROM gcr.io/oss-fuzz-base/base-builder-rust:v1@sha256:556a4635245ff76819ef848bb2247bc8e79d4c0310bf78627f8fe4af6d39da37

# La nightly livrée par l'image est plus ancienne que la version minimale de
# Rust du projet (édition 2024, MSRV 1.95) : une nightly datée la remplace.
RUN rustup toolchain install nightly-2026-10-01 --profile minimal
ENV RUSTUP_TOOLCHAIN=nightly-2026-10-01

COPY . $SRC/dumbmonit
WORKDIR $SRC/dumbmonit
COPY .clusterfuzzlite/build.sh $SRC/
