#!/bin/bash
# Monta "Slim Desktop.app" (binário de release, ícone e Info.plist) em target/release/bundle.
# Com --install, monta numa pasta temporária e instala em /Applications (ou ~/Applications, se
# aquela não for gravável): o app aparece no Spotlight e no Launchpad.
#
# Uso: scripts/bundle-macos.sh [--install]
set -euo pipefail

APP_NAME="Slim Desktop"
BUNDLE_ID="dev.slim.desktop"
BIN="slim-desktop"

install=0
case "${1:-}" in
  "") ;;
  --install) install=1 ;;
  *) echo "uso: $0 [--install]" >&2; exit 2 ;;
esac

root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

version="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
[ -n "$version" ] || { echo "não achei a versão no Cargo.toml" >&2; exit 1; }
build_version="${SLIM_DESKTOP_BUILD_VERSION:-$version.$(date +%Y%m%d%H%M%S)}"

export MACOSX_DEPLOYMENT_TARGET="${MACOSX_DEPLOYMENT_TARGET:-11.0}"
cargo build --release

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
# Instalando, monta numa pasta temporária: uma segunda cópia em target/ apareceria duplicada no Spotlight.
if [ "$install" = 1 ]; then out="$work/bundle"; else out="$root/target/release/bundle"; fi
app="$out/$APP_NAME.app"

# Ícone: o mesmo desenho de assets/icon.png, em todos os tamanhos que o macOS pede.
iconset="$work/AppIcon.iconset"
mkdir -p "$iconset"
for s in 16 32 128 256 512; do
  python3 -I "$root/scripts/make_icon.py" "$iconset/icon_${s}x${s}.png" "$s"
  python3 -I "$root/scripts/make_icon.py" "$iconset/icon_${s}x${s}@2x.png" "$((s * 2))"
done
iconutil -c icns "$iconset" -o "$work/AppIcon.icns"

rm -rf "$app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp "target/release/$BIN" "$app/Contents/MacOS/$BIN"
cp "$work/AppIcon.icns" "$app/Contents/Resources/AppIcon.icns"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>$APP_NAME</string>
  <key>CFBundleDisplayName</key><string>$APP_NAME</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE_ID</string>
  <key>CFBundleExecutable</key><string>$BIN</string>
  <key>CFBundleIconFile</key><string>AppIcon</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$version</string>
  <key>CFBundleVersion</key><string>$build_version</string>
  <key>CFBundleDevelopmentRegion</key><string>pt-BR</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST
plutil -lint "$app/Contents/Info.plist" >/dev/null

# Assinatura local (sem conta de desenvolvedor): o macOS abre sem reclamar nesta máquina.
codesign --force --sign - "$app"
[ "$install" = 1 ] || echo "bundle: $app"

if [ "$install" = 1 ]; then
  dest="/Applications"
  [ -w "$dest" ] || { dest="$HOME/Applications"; mkdir -p "$dest"; }
  target="$dest/$APP_NAME.app"
  # Só substitui um bundle deste app (mesmo identificador); outra coisa com o mesmo nome fica.
  if [ -e "$target" ]; then
    current="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$target/Contents/Info.plist" 2>/dev/null || true)"
    [ "$current" = "$BUNDLE_ID" ] || { echo "$target existe e não é deste app; não mexi" >&2; exit 1; }
  fi
  # Copia primeiro para um caminho irmão no mesmo volume e só troca depois que o `ditto` termina.
  staged="$dest/.$APP_NAME.app.staging.$$"
  backup="$dest/.$APP_NAME.app.prev.$$"
  rm -rf "$staged" "$backup"
  trap 'rm -rf "$work" "$staged"' EXIT
  ditto "$app" "$staged"
  if [ -e "$target" ]; then
    mv "$target" "$backup"
  fi
  if ! mv "$staged" "$target"; then
    [ -e "$backup" ] && mv "$backup" "$target"
    exit 1
  fi
  rm -rf "$backup"
  /System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister -f "$target"
  echo "instalado: $target"
fi
