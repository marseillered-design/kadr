#!/bin/bash
# Linux packages from the Rust build (target/release/kadr), the same names and paths as the Qt version's
# (/opt/kadr/kadr, /usr/bin/kadr, kadr.desktop, hicolor icons) so either updates into the other:
#   target/pkg/Kadr-Linux-amd64.deb, target/pkg/Kadr-Linux-x86_64.rpm, target/pkg/Kadr-Linux-x86_64.AppImage
# Needs fpm (gem install fpm), rpm, wget. Usage (from rust/): packaging/linux.sh 1.5.0
set -euo pipefail
VER="${1:-0.0.0}"
cd "$(dirname "$0")/.."
rm -rf target/pkg && mkdir -p target/pkg && cd target/pkg
ROOT=pkgroot
mkdir -p $ROOT/opt/kadr $ROOT/usr/bin $ROOT/usr/share/applications
install -m 755 ../release/kadr $ROOT/opt/kadr/kadr
install -m 755 ../release/kadr-rec $ROOT/opt/kadr/kadr-rec   # screen recording (GStreamer)
ln -s /opt/kadr/kadr $ROOT/usr/bin/kadr
for s in 16 24 32 48 64 128 256 512; do
  d="$ROOT/usr/share/icons/hicolor/${s}x${s}/apps"
  mkdir -p "$d"
  cp "../../../icons/kadr-$s.png" "$d/kadr.png"
done
cat > $ROOT/usr/share/applications/kadr.desktop <<'EOF'
[Desktop Entry]
Type=Application
Name=Kadr
Name[ru]=Кадр
Name[uk]=Кадр
Comment=Screenshots with drawing and upload
Comment[ru]=Снимки экрана с пометками и загрузкой
Comment[uk]=Знімки екрана з позначками та завантаженням
Exec=kadr %F
Icon=kadr
Terminal=false
Categories=Graphics;Utility;
Keywords=screenshot;capture;upload;
MimeType=image/png;image/jpeg;image/gif;image/webp;image/bmp;
StartupNotify=false
EOF
cat > after.sh <<'EOF'
#!/bin/sh
update-desktop-database -q /usr/share/applications 2>/dev/null || true
gtk-update-icon-cache -q -f -t /usr/share/icons/hicolor 2>/dev/null || true
exit 0
EOF
chmod +x after.sh
COMMON=(-s dir -n kadr -v "$VER" --description "Kadr: screenshots with drawing tools and upload to Catbox, ImgBB, Imgur or your own service"
        --url "https://github.com/marseillered-design/kadr" --maintainer "Kadr" --vendor "Kadr" --license MIT
        --after-install after.sh --after-remove after.sh -C $ROOT)
# video needs the system's GStreamer (every GNOME/KDE desktop has it); suggested, not required
fpm "${COMMON[@]}" -t deb -a amd64 --deb-compression xz --deb-no-default-config-files     --deb-recommends libgstreamer1.0-0 --deb-recommends gstreamer1.0-plugins-good --deb-recommends gstreamer1.0-pipewire     --deb-recommends gstreamer1.0-pulseaudio -p Kadr-Linux-amd64.deb .
fpm "${COMMON[@]}" -t rpm -a x86_64 --rpm-compression xz --rpm-os linux -p Kadr-Linux-x86_64.rpm .

# AppImage: runs from anywhere without installing
mkdir -p AppDir/usr/bin
install -m 755 ../release/kadr AppDir/usr/bin/kadr
install -m 755 ../release/kadr-rec AppDir/usr/bin/kadr-rec
cp ../../../icons/kadr-256.png AppDir/kadr.png
cp $ROOT/usr/share/applications/kadr.desktop AppDir/kadr.desktop
cat > AppDir/AppRun <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
exec "$HERE/usr/bin/kadr" "$@"
EOF
chmod +x AppDir/AppRun
[ -x appimagetool ] || { wget -q -O appimagetool https://github.com/AppImage/appimagetool/releases/download/continuous/appimagetool-x86_64.AppImage; chmod +x appimagetool; }
ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 ./appimagetool AppDir Kadr-Linux-x86_64.AppImage
ls -la Kadr-Linux-*
