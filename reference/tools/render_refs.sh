#!/usr/bin/env bash
# render_refs.sh <out-dir> - P0-7 reference images for every drawing in <out-dir>.
#   roundtrip.ps -> ps-<n>.png   (Ghostscript: XCircuit's own PostScript procedures, the
#                                 native rendering; one PNG per page; EPS cropped to bbox)
#   page*.svg    -> page*.png    (librsvg: XCircuit's SVG export)
# Writes <out-dir>/RENDER.txt (tool versions, pages per file). PNGs are for image diffs
# with a tolerance (plan P3), not byte comparison: renderer versions and xcclock's clock
# change pixels.
set -u
OUT=$(cd "${1:?out dir}" && pwd)
DPI=${XC_RENDER_DPI:-100}
{
  echo "dpi=$DPI"
  echo "ghostscript=$(gs --version 2>/dev/null || echo missing)"
  echo "rsvg-convert=$(rsvg-convert --version 2>/dev/null | head -1 | awk '{print $NF}' || echo missing)"
} > "$OUT/RENDER.txt"
total_ps=0; total_svg=0; failed=0
while IFS= read -r ps; do
  d=$(dirname "$ps"); rel=${d#"$OUT"/}
  rm -f "$d"/ps-*.png "$d"/page*.png
  st=ok
  gs -q -dSAFER -dBATCH -dNOPAUSE -sDEVICE=png16m -r"$DPI" -dTextAlphaBits=4 \
     -dGraphicsAlphaBits=4 -dEPSCrop -sOutputFile="$d/ps-%d.png" "$ps" \
     >"$d/.render.log" 2>&1 || st="gs-error"
  np=$(ls "$d"/ps-*.png 2>/dev/null | wc -l | tr -d ' ')
  ns=0
  for svg in "$d"/page*.svg; do
    [ -e "$svg" ] || continue
    if rsvg-convert -b white -d "$DPI" -p "$DPI" -o "${svg%.svg}.png" "$svg" >>"$d/.render.log" 2>&1
    then ns=$((ns + 1)); else st="$st,svg-error"; fi
  done
  [ "$st" = ok ] || failed=$((failed + 1))
  total_ps=$((total_ps + np)); total_svg=$((total_svg + ns))
  printf '%s\tps_pages=%s\tsvg_pages=%s\t%s\n' "$rel" "$np" "$ns" "$st" >> "$OUT/RENDER.txt"
done < <(find "$OUT" -name roundtrip.ps -not -path '*/.*' | LC_ALL=C sort)
echo "total ps_png=$total_ps svg_png=$total_svg failed=$failed" | tee -a "$OUT/RENDER.txt"
