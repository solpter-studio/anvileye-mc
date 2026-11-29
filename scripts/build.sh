#!/usr/bin/env bash
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

export PATH="$HOME/.cargo/bin:/opt/maven/bin:$PATH"
if [[ -z "${JAVA_HOME:-}" && -d /usr/lib/jvm/temurin-21-jdk-amd64 ]]; then
    export JAVA_HOME=/usr/lib/jvm/temurin-21-jdk-amd64
fi
if [[ -n "${JAVA_HOME:-}" ]]; then
    export PATH="$JAVA_HOME/bin:$PATH"
fi

OS="$(uname -s)"
ARCH="$(uname -m)"
case "$OS/$ARCH" in
    Linux/x86_64|Linux/amd64)   NATIVE_DIR="linux-x86_64";  LIB_NAME="libscancore.so" ;;
    Linux/aarch64|Linux/arm64)  NATIVE_DIR="linux-aarch64"; LIB_NAME="libscancore.so" ;;
    Darwin/arm64|Darwin/aarch64) NATIVE_DIR="macos-aarch64"; LIB_NAME="libscancore.dylib" ;;
    Darwin/x86_64)              NATIVE_DIR="macos-x86_64";  LIB_NAME="libscancore.dylib" ;;
    *) echo "Plataforma no soportada por build.sh: $OS/$ARCH"; exit 1 ;;
esac

echo "[1/3] Tests del núcleo Rust..."
cd "$ROOT/native"
cargo test --locked -q

echo "[2/3] Compilando librería release ($NATIVE_DIR)..."
cargo build --release --locked

mkdir -p "$ROOT/plugin/src/main/resources/native/$NATIVE_DIR"
cp "$ROOT/native/target/release/$LIB_NAME" \
   "$ROOT/plugin/src/main/resources/native/$NATIVE_DIR/$LIB_NAME"

echo "[3/3] Tests Java (JUnit + smoke JNI real) y empaquetado del plugin..."
cd "$ROOT/plugin"
mvn -q clean package

JAR="$(ls "$ROOT"/plugin/target/RustScan-*.jar | head -1)"
echo "JAR generado: $JAR"
