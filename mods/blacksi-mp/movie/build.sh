#!/usr/bin/env sh
# Rehace tag.gfx desde Main.hx (Haxe 4; HAXE apunta al haxe.exe). AS3 sin comprimir, 1920x1080,
# fuente DejaVu Sans Bold embebida (ver DejaVu-LICENSE).
set -eu
cd "$(dirname "$0")"
"${HAXE:-haxe}" -cp . -main Main -swf tag.swf -swf-version 10 -D swf-header=1920:1080:30:000000 -D no-swf-compress \
  -D swf-script-timeout=5 --macro 'addGlobalMetadata("flash.Boot", "@:build(TagBuild.rootFields())", false)' "$@"
python -I ../../../../viper/crates/viper/menu/swf2gfx.py tag.swf tag.gfx
printf 'tag.gfx: %s bytes, header %s\n' "$(wc -c < tag.gfx | tr -d ' ')" "$(head -c 3 tag.gfx)"
