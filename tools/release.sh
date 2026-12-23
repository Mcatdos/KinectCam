#!/bin/bash
# Compila, prueba y deja en release/ la AppImage y el manifiesto que lee el
# actualizador. Después hay que subir release/ completa en un solo commit.
# Uso: bash tools/release.sh RUNTIME
#   RUNTIME: runtime-x86_64 de https://github.com/AppImage/type2-runtime/releases
set -euo pipefail
runtime=$(realpath "$1")
cd "$(dirname "$0")/.."
version=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)
file=KinectCam-360-x86_64.AppImage

# x86-64-v2 (SSE4.2): vale para cualquier CPU de los últimos 15 años y deja vectorizar.
export RUSTFLAGS="-C target-cpu=x86-64-v2"
cargo test --release
cargo build --release

app=target/AppDir
rm -rf "$app" && mkdir -p "$app/usr/bin" "$app/usr/lib" "$app/usr/share/applications" "$app/usr/share/icons/hicolor/256x256/apps"
cp target/release/kinectcam "$app/usr/bin/"
libusb=$(ldconfig -p | awk '/libusb-1\.0\.so\.0.*x86-64/{print $NF; exit}')
cp -L "$libusb" "$app/usr/lib/libusb-1.0.so.0"
install -m 755 packaging/AppRun "$app/"
cp packaging/kinectcam.desktop packaging/kinectcam.png "$app/"
cp packaging/kinectcam.desktop "$app/usr/share/applications/"
cp packaging/kinectcam.png "$app/usr/share/icons/hicolor/256x256/apps/"
ln -s kinectcam.png "$app/.DirIcon"

mkdir -p release
python3 tools/mkappimage.py "$runtime" "$app" "release/$file"
got=$("release/$file" --appimage-extract-and-run --version)
[ "$got" = "KinectCam 360 $version" ] || { echo "La AppImage dice «$got»"; exit 1; }

echo "$version" > release/version.txt
cat > release/manifest.json <<JSON
{
  "version": "$version",
  "file": "$file",
  "size": $(stat -c %s "release/$file"),
  "sha256": "$(sha256sum "release/$file" | cut -d' ' -f1)"
}
JSON
cat release/manifest.json
