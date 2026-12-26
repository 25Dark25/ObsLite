#!/bin/sh
# Tests the repository sign-repo.sh makes, with keys made for the test:
#
#   packaging/flatpak/test-repo.sh REPO FORMER_BUNDLE
#
# REPO has the built Flatpak (`flatpak build-export`); FORMER_BUNDLE is the last one with the
# application's former name (see sign-repo.sh). Installs and removes the application for the
# current user, whose Flathub remote has the runtime. Needs flatpak, gpg and python3.
set -eu
built=$1 former_bundle=$2
here=$(dirname "$0")
app=io.github._25Dark25.Tinycorder
former=io.github._25Dark25.ObsLite
url=http://127.0.0.1:8123/flatpak
work=$(mktemp -d)
export GNUPGHOME="$work/gnupg"
mkdir -m 700 "$GNUPGHOME"
mkdir "$work/site"
python3 -m http.server 8123 --bind 127.0.0.1 --directory "$work/site" 2> /dev/null &
server=$!
trap 'kill $server; gpgconf --kill gpg-agent; rm -rf "$work"' EXIT

new_key() {
  gpg --batch --quiet --passphrase '' --quick-gen-key "$1" ed25519 sign never
  gpg --list-keys --with-colons "$1" | awk -F: '/^fpr/ { print $10; exit }'
}
# Publishes version $1, a new commit of what was built, signed with key $2.
publish() {
  # An empty repository, as sign-repo.sh makes it.
  mkdir -p "$work/$1/objects" "$work/$1/extensions" "$work/$1/state" "$work/$1/tmp" "$work/$1/refs/heads" "$work/$1/refs/mirror" "$work/$1/refs/remotes"
  printf '[core]\nrepo_version=1\nmode=archive-z2\n' > "$work/$1/config"
  flatpak build-commit-from --src-repo="$built" --force --timestamp=NOW "$work/$1" "app/$app/x86_64/master"
  flatpak build-bundle "$work/$1" "$work/tinycorder-$1-linux-x86_64.flatpak" "$app"
  "$here/sign-repo.sh" "$work/tinycorder-$1-linux-x86_64.flatpak" "$2" "$url" "$work/out" "$former_bundle"
  rm -rf "$work/site/flatpak"
  mkdir "$work/site/flatpak"
  tar -xzf "$work/out/tinycorder-$1-flatpak-repo.tar.gz" -C "$work/site/flatpak"
  published=$(cat "$work/site/flatpak/refs/heads/app/$app/x86_64/master")
}
installed() { flatpak info --user --show-commit "$app"; }
remove() { flatpak uninstall --user --noninteractive "$app"; }
check() { [ "$2" = "$3" ] || { echo "FAILED: $1: $2, not $3" >&2; exit 1; }; echo "ok: $1"; }

ours=$(new_key "Tinycorder test")
others=$(new_key "Somebody else")
flatpak info --user "$app" > /dev/null 2>&1 && remove

publish 1 "$ours"
flatpak install --user --noninteractive --from "$work/site/flatpak/tinycorder.flatpakref"
check "installed from the .flatpakref" "$(installed)" "$published"
remove

flatpak install --user --noninteractive "$work/out/tinycorder-1-linux-x86_64.flatpak"
check "installed from the bundle" "$(installed)" "$published"
sleep 1 # a commit's time is in seconds
publish 2 "$ours"
flatpak update --user --noninteractive "$app"
check "updated from the repository" "$(installed)" "$published"

# A copy of the repository stays at the address it had before, with nothing newer in it: updating
# from there moves to the present address, and then gets the new version from it.
cp -r "$work/site/flatpak" "$work/site/former"
origin=$(flatpak info --user --show-origin "$app")
# An address set by hand stays, which this line in the settings says (--follow-redirect does nothing
# in Flatpak 1.14); the ones set by installing, as people have, follow the repository.
flatpak remote-modify --user --url=http://127.0.0.1:8123/former "$origin"
sed -i '/^url-is-set=/d' "${FLATPAK_USER_DIR:-${XDG_DATA_HOME:-$HOME/.local/share}/flatpak}/repo/config"
sleep 1
publish 3 "$ours"
flatpak update --user --noninteractive "$app"
check "moved to the present address" "$(flatpak remotes --user --columns=name,url | awk -v name="$origin" '$1 == name { print $2 }')" "$url"
flatpak update --user --noninteractive "$app"
check "updated after moving" "$(installed)" "$published"

before=$published
sleep 1
publish 4 "$others"
flatpak update --user --noninteractive "$app" || true
check "refused one signed by somebody else" "$(installed)" "$before"
remove

# A copy with the former name, installed from its bundle as people have it; only the address and the
# key it updates with are the test's. Updating replaces it with the application under its new name,
# which finds the settings.
flatpak install --user --noninteractive "$former_bundle"
gpg --export "$ours" > "$work/ours.gpg"
flatpak remote-modify --user --url="$url" --gpg-import="$work/ours.gpg" "$(flatpak info --user --show-origin "$former")"
data="$HOME/.var/app/$former/config/obs-lite"
mkdir -p "$data"
echo '{"kept": true}' > "$data/settings.json"
sleep 1
publish 5 "$ours"
flatpak update --user --noninteractive
check "the former name is replaced by the new one" "$(installed)" "$published"
check "nothing with the former name is left" "$(flatpak list --user --app --columns=application | grep -c "$former" || true)" 0
check "its settings are there" "$(flatpak run --user --command=cat "$app" "$HOME/.var/app/$app/config/obs-lite/settings.json")" '{"kept": true}'
remove
