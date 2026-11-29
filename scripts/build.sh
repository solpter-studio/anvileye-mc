#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

export PATH="$HOME/.cargo/bin:/opt/maven/bin:$PATH"
if [[ -d /usr/lib/jvm/temurin-21-jdk-amd64 ]]; then
    export JAVA_HOME=/usr/lib/jvm/temurin-21-jdk-amd64
    export PATH="$JAVA_HOME/bin:$PATH"
fi

ARCH="$(uname -m)"
case "$ARCH" in
    x86_64|amd64) NATIVE_DIR="linux-x86_64" ;;
    aarch64|arm64) NATIVE_DIR="linux-aarch64" ;;
    *) echo "Arquitectura no soportada por build.sh: $ARCH"; exit 1 ;;
esac

echo "[1/3] Tests del núcleo Rust..."
cd "$ROOT/native"
cargo test -q

echo "[2/3] Compilando librería release ($NATIVE_DIR)..."
cargo build --release

mkdir -p "$ROOT/plugin/src/main/resources/native/$NATIVE_DIR"
cp "$ROOT/native/target/release/libscancore.so" \
   "$ROOT/plugin/src/main/resources/native/$NATIVE_DIR/libscancore.so"

echo "[3/3] Tests Java (JUnit) y empaquetado del plugin..."
cd "$ROOT/plugin"
mvn -q clean package

echo "JAR generado: $ROOT/plugin/target/RustScan-0.9.0.jar"
