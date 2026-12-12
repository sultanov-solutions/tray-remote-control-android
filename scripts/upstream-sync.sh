#!/usr/bin/env bash
# Переносит в ядро изменения трея между записанным в UPSTREAM.md коммитом и выпуском трея.
#   scripts/upstream-sync.sh <папка клона трея> [тег; по умолчанию - последний выпуск vX.Y.Z]
# Файл, скопированный почти целиком, - трёхстороннее слияние (git merge-file): база - файл трея на
# прошлой синхронизации, «их» - на новом выпуске, «наш» - файл ядра. Кусок, который в ядре вырезан
# (наша сторона конфликта пуста), остаётся вырезанным. Из файла, откуда взяты лишь отдельные
# функций и типов (режим items), переносятся только изменения этих частей. Остальные конфликты остаются с
# метками для ручного разбора. Пишет в $GITHUB_OUTPUT: changed=true|false, conflicts=N, tag=vX.Y.Z.
set -euo pipefail
tray=${1:?папка клона трея}
cd "$(dirname "$0")/.."
tag=${2:-$(git -C "$tray" tag --list 'v*' --sort=-v:refname | head -1)}
target=$(git -C "$tray" rev-parse "$tag^{commit}")
base=$(sed -n 's/^Synced with the tray: `\([0-9a-f]\{40\}\)`.*/\1/p' UPSTREAM.md)
[ -n "$base" ] || { echo "в UPSTREAM.md нет строки Synced with the tray" >&2; exit 1; }
out() { [ -n "${GITHUB_OUTPUT:-}" ] && echo "$1" >> "$GITHUB_OUTPUT"; echo "$1"; }
out "tag=$tag"
if [ "$base" = "$target" ]; then out "changed=false"; out "conflicts=0"; exit 0; fi

# файл трея -> файл ядра
map="src/pair.rs:core/src/pair.rs src/config.rs:core/src/config.rs src/poll.rs:core/src/poll.rs src/lang.rs:core/src/lang.rs src/kube.rs:core/src/kube.rs:items src/ssh.rs:core/src/ssh_text.rs:items src/files.rs:core/src/files.rs:items lang/ru.json:core/lang/ru.json lang/en.json:core/lang/en.json"
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
total=0
for pair in $map; do
  IFS=: read -r from to mode <<< "$pair"
  # файла может ещё не быть в трее или в ядре (новый общий модуль) - тогда он пустой
  git -C "$tray" show "$base:$from" > "$tmp/base" 2>/dev/null || : > "$tmp/base"
  git -C "$tray" show "$target:$from" > "$tmp/theirs" 2>/dev/null || : > "$tmp/theirs"
  cmp -s "$tmp/base" "$tmp/theirs" && continue
  mkdir -p "$(dirname "$to")"; [ -f "$to" ] || : > "$to"
  cp "$to" "$tmp/ours"
  if [ "$mode" = items ]; then
    left=$(python3 - "$tmp/base" "$tmp/theirs" "$to" <<'PY'
import re, sys
# функции верхнего уровня: от строк /// и #[ над `fn ИМЯ` до строки "}"
# Кроме функций переносятся struct / const / type / static (ключ "kind ИМЯ"), блоки impl и thread_local!
# (ключ - строка заголовка): у const и type конец - строка с ";", у остальных - строка "}".
def items(text):
    lines, found, i = text.split("\n"), {}, 0
    while i < len(lines):
        m = re.match(r"(pub(\(crate\))? )?fn (\w+)", lines[i])
        k = re.match(r"(pub(\(crate\))? )?(struct|const|type|static) (\w+)", lines[i])
        h = re.match(r"(impl\b.*|thread_local!.*) \{$", lines[i])
        key = m.group(3) if m else k.group(3) + " " + k.group(4) if k else lines[i] if h else None
        if key:
            s = i
            while s > 0 and (lines[s - 1].startswith("///") or lines[s - 1].startswith("#[")): s -= 1
            e = i
            if k and k.group(3) in ("const", "type", "static"):
                while e < len(lines) and not lines[e].endswith(";"): e += 1
            else:
                while e < len(lines) and lines[e] != "}": e += 1
            found[key] = (s, e)
            i = e
        i += 1
    return lines, found
bl, bi = items(open(sys.argv[1], encoding="utf-8").read())
tl, ti = items(open(sys.argv[2], encoding="utf-8").read())
text = open(sys.argv[3], encoding="utf-8").read()
left = 0
for name in list(items(text)[1]):
    ol, oi = items(text)
    s, e = oi[name]
    ours = "\n".join(ol[s:e + 1])
    old = "\n".join(bl[bi[name][0]:bi[name][1] + 1]) if name in bi else None
    new = "\n".join(tl[ti[name][0]:ti[name][1] + 1]) if name in ti else None
    if old == new or ours == new:
        continue
    if new is not None and ours == old:
        rep = new
    else:
        rep = "<<<<<<< core\n" + ours + "\n=======\n" + (new or "// в трее функции больше нет") + "\n>>>>>>> tray"
        left += 1
    text = "\n".join(ol[:s] + [rep] + ol[e + 1:])
open(sys.argv[3], "w", encoding="utf-8").write(text)
print(left)
PY
)
    echo "$to: функции из трея, конфликтов: $left"
    total=$((total + left))
    continue
  fi
  git merge-file -p -L core -L "tray $base" -L "tray $tag" "$tmp/ours" "$tmp/base" "$tmp/theirs" > "$tmp/merged" || true
  # конфликт с пустой нашей стороной = кусок, вырезанный из ядра: он остаётся вырезанным
  left=$(python3 - "$tmp/merged" "$to" <<'PY'
import sys
src, dst = sys.argv[1], sys.argv[2]
lines = open(src, encoding="utf-8").read().split("\n")
out, i, left = [], 0, 0
while i < len(lines):
    if lines[i].startswith("<<<<<<< "):
        j = i + 1
        while not lines[j].startswith("======="): j += 1
        k = j + 1
        while not lines[k].startswith(">>>>>>> "): k += 1
        ours = lines[i + 1:j]
        if any(l.strip() for l in ours):
            out.extend(lines[i:k + 1]); left += 1
        else:
            out.extend(ours)
        i = k + 1
    else:
        out.append(lines[i]); i += 1
open(dst, "w", encoding="utf-8").write("\n".join(out))
print(left)
PY
)
  echo "$to: из трея $(git -C "$tray" diff --stat "$base" "$target" -- "$from" | tail -1 | sed 's/^ *//'), конфликтов: $left"
  total=$((total + left))
done
sed -i "s/^Synced with the tray: .*/Synced with the tray: \`$target\` ($tag)/" UPSTREAM.md
out "changed=true"
out "conflicts=$total"
