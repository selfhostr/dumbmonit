FROM gcr.io/oss-fuzz-base/base-builder-rust:v1@sha256:354cda6dc7148d929573b70399280ca2ae7768ddd1cf9b6bca4872e5e361ec2d

# La nightly livrée par l'image est plus ancienne que la version minimale de
# Rust du projet (édition 2024, MSRV 1.95) : une nightly datée la remplace.
RUN rustup toolchain install nightly-2026-10-01 --profile minimal
ENV RUSTUP_TOOLCHAIN=nightly-2026-10-01

COPY . $SRC/dumbmonit
WORKDIR $SRC/dumbmonit
COPY .clusterfuzzlite/build.sh $SRC/
