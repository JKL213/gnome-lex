#!/usr/bin/env bash
# Aus einem Flatpak-Builder-Repository eine signierte Pages-Veröffentlichung erzeugen.
set -euo pipefail
source_repo=${1:?Quell-Repository fehlt}
site=${2:?Neues Zielverzeichnis fehlt}
base=${3:?Öffentliche Basis-URL fehlt}
app=org.gnomelex.Gesetze.Devel
branch=master
arch=x86_64
key=F0FE11B0865472C149B15294A118B7A14FDB9D50
: "${GNUPGHOME:?Separater Schlüsselbund erforderlich}"
mkdir "$site"
cp -r website/. "$site/"
gpg --batch --export "$key" > "$site/flatpak.gpg"
test -s "$site/flatpak.gpg"
repo="$site/repo"
ostree init --mode=archive-z2 --repo="$repo"
refs=("app/$app/$arch/$branch")
if ostree --repo="$source_repo" rev-parse "runtime/$app.Locale/$arch/$branch" >/dev/null 2>&1; then
    refs+=("runtime/$app.Locale/$arch/$branch")
fi
sign=(--gpg-homedir="$GNUPGHOME" --gpg-sign="$key")
flatpak build-commit-from --src-repo="$source_repo" --untrusted --no-update-summary \
    "${sign[@]}" "$repo" "${refs[@]}"
flatpak build-update-repo --title="Gesetze (Entwicklung)" --default-branch="$branch" \
    --gpg-import="$site/flatpak.gpg" "${sign[@]}" "$repo"
test -s "$repo/summary.sig"
gpg_key=$(base64 -w0 "$site/flatpak.gpg")
cat > "$site/gnome-lex.flatpakrepo" <<EOF
[Flatpak Repo]
Title=Gesetze (Entwicklung)
Url=${base%/}/repo/
DefaultBranch=$branch
GPGKey=$gpg_key
EOF
cat > "$site/gnome-lex.flatpakref" <<EOF
[Flatpak Ref]
Title=Gesetze (Entwicklung)
Name=$app
Branch=$branch
Url=${base%/}/repo/
SuggestRemoteName=gnome-lex
IsRuntime=false
RuntimeRepo=https://dl.flathub.org/repo/flathub.flatpakrepo
GPGKey=$gpg_key
EOF
