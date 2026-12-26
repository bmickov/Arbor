#!/bin/sh
# Prepares GTK, WebKitGTK and gdk-pixbuf from Ubuntu 22.04, unpacked in $1,
# to run from a classic snap installed as /snap/$2/current. Run from the
# part's override-build, after the staged packages are unpacked. The
# launcher (arbor-launch) points the libraries at what this writes.
set -eu

root="$1"
name="$2"
snap="/snap/$name/current"
lib=""
for d in "$root"/usr/lib/*-linux-gnu; do lib="$d"; done
[ -d "$lib" ] || { echo "classic-prime: no libraries in $root/usr/lib" >&2; exit 1; }
triplet="$(basename "$lib")"

# A tool from the unpacked packages if it's there, else the build machine's.
tool() {
  for t in "$@"; do
    if [ -x "$t" ]; then echo "$t"; return; fi
    if command -v "$t" >/dev/null 2>&1; then command -v "$t"; return; fi
  done
  echo "classic-prime: none of $* found" >&2
  exit 1
}
# Run a tool with the unpacked libraries; anything it complains about (a
# module that can't be loaded) stops the build.
run() {
  err="$(mktemp)"
  LD_LIBRARY_PATH="$lib:$root/lib/$triplet" "$@" 2>"$err" || { cat "$err" >&2; exit 1; }
  if [ -s "$err" ]; then cat "$err" >&2; rm -f "$err"; echo "classic-prime: $1 failed" >&2; exit 1; fi
  rm -f "$err"
}

# 1. WebKitGTK starts WebKitWebProcess and WebKitNetworkProcess from the
#    folder it was built for, and a classic snap can't put them there.
#    Point the library at the snap's copy instead: a short link at the
#    snap's top level, with the path padded to the same length, since the
#    library is patched in place.
old="/usr/lib/$triplet/webkit2gtk-4.1"
ln -sfn "usr/lib/$triplet/webkit2gtk-4.1" "$root/wk"
new="$snap/wk"
if [ ${#new} -gt ${#old} ]; then
  echo "classic-prime: the snap name '$name' is too long for WebKitGTK's path" >&2
  exit 1
fi
while [ $((${#old} - ${#new})) -ge 2 ]; do new="$new/."; done
[ ${#new} -lt ${#old} ] && new="$new/"
webkit="$(readlink -f "$lib/libwebkit2gtk-4.1.so.0")"
OLD="$old" NEW="$new" perl -0777 -pi -e 's/\Q$ENV{OLD}\E/$ENV{NEW}/g' "$webkit"
if grep -q -a -F "$old" "$webkit" || ! grep -q -a -F "$new" "$webkit"; then
  echo "classic-prime: couldn't point WebKitGTK at $new" >&2
  exit 1
fi

# 2. gdk-pixbuf's image loaders: a cache with the snap's paths.
loaders="$lib/gdk-pixbuf-2.0/2.10.0"
run "$(tool "$lib/gdk-pixbuf-2.0/gdk-pixbuf-query-loaders" gdk-pixbuf-query-loaders)" "$loaders"/loaders/*.so > "$loaders/loaders.cache"
sed -i "s|$root|$snap|g" "$loaders/loaders.cache"
grep -q "$snap/usr/lib/$triplet/gdk-pixbuf-2.0/2.10.0/loaders/libpixbufloader-svg.so" "$loaders/loaders.cache"

# 3. GTK's input methods (IBus), the same way.
immodules="$lib/gtk-3.0/3.0.0"
if ls "$immodules"/immodules/*.so >/dev/null 2>&1; then
  run "$(tool "$lib/libgtk-3-0/gtk-query-immodules-3.0" gtk-query-immodules-3.0)" "$immodules"/immodules/*.so > "$immodules/immodules.cache"
  sed -i "s|$root|$snap|g" "$immodules/immodules.cache"
else
  mkdir -p "$immodules" && : > "$immodules/immodules.cache"
fi

# 4. GIO modules (TLS, GSettings through dconf) and GSettings schemas.
run "$(tool "$lib/glib-2.0/gio-querymodules" "/usr/lib/$triplet/glib-2.0/gio-querymodules" gio-querymodules)" "$lib/gio/modules"
run "$(tool glib-compile-schemas "/usr/lib/$triplet/glib-2.0/glib-compile-schemas")" "$root/usr/share/glib-2.0/schemas"

echo "classic-prime: ready for $snap"
