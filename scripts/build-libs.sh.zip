#!/usr/bin/env bash
# 编译 anchorit-rs 三平台动态库，输出到 libs/ 目录，并更新 Java 侧 macOS dylib。
#
# 用法:
#   ./scripts/build-libs.sh            # 全部三平台（默认）
#   ./scripts/build-libs.sh macos      # 仅 macOS（本机）
#   ./scripts/build-libs.sh linux      # 仅 Linux x64（docker，glibc）
#   ./scripts/build-libs.sh windows    # 仅 Windows x64（mingw 交叉编译）
#
# 可选环境变量:
#   FEATURES   要启用的 cargo features（默认 annotate,ffi）
#   JAVA_LIB   Java 侧 dylib 路径（默认 ../anchorit-java/libanchorit_rs.dylib）

set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

FEATURES="${FEATURES:-annotate,ffi}"
JAVA_LIB="${JAVA_LIB:-../anchorit-java/libanchorit_rs.dylib}"
PLATFORM="${1:-all}"

build_macos() {
    echo "=== 编译 macOS (aarch64-apple-darwin) ==="
    cargo build --release --lib --features "$FEATURES"
    cp target/release/libanchorit_rs.dylib libs/libanchorit_rs-macos-arm64.dylib
    echo "  -> libs/libanchorit_rs-macos-arm64.dylib"
}

build_linux() {
    echo "=== 编译 Linux x64 (x86_64-unknown-linux-gnu, docker) ==="
    # --platform linux/amd64 保证容器 host target 是 x86_64-unknown-linux-gnu
    docker run --rm --platform linux/amd64 \
        -v "$ROOT":/app -w /app \
        rust:1-bookworm \
        sh -c "cargo build --release --lib --target x86_64-unknown-linux-gnu --features '$FEATURES'"
    cp target/x86_64-unknown-linux-gnu/release/libanchorit_rs.so libs/libanchorit_rs-linux-x64.so
    echo "  -> libs/libanchorit_rs-linux-x64.so"
}

build_windows() {
    echo "=== 编译 Windows x64 (x86_64-pc-windows-gnu) ==="
    CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=x86_64-w64-mingw32-gcc \
        cargo build --release --lib --target x86_64-pc-windows-gnu --features "$FEATURES"
    cp target/x86_64-pc-windows-gnu/release/anchorit_rs.dll libs/anchorit_rs-windows-x64.dll
    echo "  -> libs/anchorit_rs-windows-x64.dll"
}

update_java_lib() {
    if [ -d "$(dirname "$JAVA_LIB")" ]; then
        cp libs/libanchorit_rs-macos-arm64.dylib "$JAVA_LIB"
        echo "=== 更新 Java 侧: $JAVA_LIB ==="
    else
        echo "跳过 Java 侧更新（目录不存在: $(dirname "$JAVA_LIB")）"
    fi
}

case "$PLATFORM" in
    macos)   build_macos; update_java_lib ;;
    linux)   build_linux ;;
    windows) build_windows ;;
    all)     build_macos; build_linux; build_windows; update_java_lib ;;
    *)       echo "未知平台: $PLATFORM（可选 macos/linux/windows/all）"; exit 1 ;;
esac

echo "完成"
