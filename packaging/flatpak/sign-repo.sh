#!/bin/sh
# Makes the Flatpak repository that `flatpak update` reads, holding one version, from the bundle
# the release build made (not compiled again):
#
#   packaging/flatpak/sign-repo.sh BUNDLE KEY URL OUT_DIR FORMER_BUNDLE
#
# KEY is the fingerprint of the OpenPGP key that signs it, whose private half is in gpg's keyring;
# URL is where the repository will be, and a copy of it left at an address it had before sends the
# installed copies there; FORMER_BUNDLE is the last bundle with the name the application
# had up to 1.2.0, whose installed copies `flatpak update` replaces with this one, keeping their
# settings. Into OUT_DIR go:
# - the bundle again, now signed and with the key and the URL in it, so that what is installed from
#   it updates from the repository;
# - tinycorder-X.Y.Z-flatpak-repo.tar.gz: the repository, with the tinycorder.flatpakref that installs
#   from it. The website publishes it (see .github/workflows/pages.yml).
#
# Needs flatpak and gpg.
set -eu
bundle=$1 key=$2 url=$3 out=$4 former_bundle=$5
app=io.github._25Dark25.Tinycorder
former=io.github._25Dark25.ObsLite
runtimes=https://dl.flathub.org/repo/flathub.flatpakrepo
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
repo=$work/repo

# An empty repository, as `ostree init --mode=archive` makes it.
mkdir -p "$repo/objects" "$repo/extensions" "$repo/state" "$repo/tmp" "$repo/refs/heads" "$repo/refs/mirror" "$repo/refs/remotes"
printf '[core]\nrepo_version=1\nmode=archive-z2\n' > "$repo/config"
flatpak build-import-bundle "$repo" "$bundle"
branch=$(ls "$repo/refs/heads/app/$app/x86_64")
flatpak build-import-bundle "$repo" "$former_bundle"
former_branch=$(ls "$repo/refs/heads/app/$former/x86_64")
flatpak build-commit-from --src-ref="app/$former/x86_64/$former_branch" --force --timestamp=NOW --no-update-summary \
  --end-of-life-rebase="$former=$app" "$repo" "app/$former/x86_64/$former_branch"

flatpak build-sign --gpg-sign="$key" "$repo" "$app" "$branch"
flatpak build-sign --gpg-sign="$key" "$repo" "$former" "$former_branch"
flatpak build-update-repo --generate-static-deltas --gpg-sign="$key" --title="Tinycorder" --redirect-url="$url" "$repo"

gpg --export "$key" > "$work/key.gpg"
mkdir -p "$out"
flatpak build-bundle --runtime-repo="$runtimes" --repo-url="$url" --gpg-keys="$work/key.gpg" \
  "$repo" "$out/$(basename "$bundle")" "$app" "$branch"

cat > "$repo/tinycorder.flatpakref" <<REF
[Flatpak Ref]
Name=$app
Branch=$branch
Title=Tinycorder
Url=$url
Homepage=https://25dark25.github.io/Tinycorder/
SuggestRemoteName=tinycorder
RuntimeRepo=$runtimes
IsRuntime=false
GPGKey=$(base64 -w 0 "$work/key.gpg")
REF
# Links to the former name keep working.
cp "$repo/tinycorder.flatpakref" "$repo/obs-lite.flatpakref"
name=$(basename "$bundle" -linux-x86_64.flatpak)
tar -C "$repo" -czf "$out/$name-flatpak-repo.tar.gz" .
