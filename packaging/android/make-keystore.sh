#!/bin/sh
# Creates the signing key for the Android app (once!) and prints what to
# store as GitHub secrets. Keep the .jks file and the password safe: without
# them, installed apps cannot be updated anymore (Obtainium included).
set -eu
out="${1:-$HOME/.config/isotherm/isotherm-release.jks}"
alias=isotherm
command -v keytool >/dev/null || { echo "keytool fehlt (Java/JDK installieren, z. B. 'sudo apt install openjdk-17-jdk-headless')." >&2; exit 1; }
if [ -e "$out" ]; then echo "$out existiert schon – nicht überschreiben!" >&2; exit 1; fi
mkdir -p "$(dirname "$out")"
pass=$(head -c 24 /dev/urandom | base64 | tr -dc 'A-Za-z0-9' | head -c 24)
keytool -genkeypair -v -keystore "$out" -alias "$alias" -keyalg RSA -keysize 4096 -validity 36500 \
  -storepass "$pass" -keypass "$pass" -dname "CN=Isotherm" >/dev/null 2>&1
chmod 600 "$out"
printf '%s\n' "$pass" > "$out.password"
chmod 600 "$out.password"

echo "Schlüssel: $out"
echo "Passwort:  $out.password"
echo
echo "Als GitHub-Secrets hinterlegen (Repo → Settings → Secrets and variables → Actions):"
echo "  ANDROID_KEYSTORE_BASE64   = Inhalt von: base64 -w0 $out"
echo "  ANDROID_KEYSTORE_PASSWORD = $pass"
echo "  ANDROID_KEY_ALIAS         = $alias"
echo "  ANDROID_KEY_PASSWORD      = $pass"
echo
echo "Mit der GitHub-CLI (gh) geht das in einem Rutsch:"
echo "  base64 -w0 $out | gh secret set ANDROID_KEYSTORE_BASE64 -R tna76874/isotherm"
echo "  gh secret set ANDROID_KEYSTORE_PASSWORD -R tna76874/isotherm -b '$pass'"
echo "  gh secret set ANDROID_KEY_ALIAS -R tna76874/isotherm -b '$alias'"
echo "  gh secret set ANDROID_KEY_PASSWORD -R tna76874/isotherm -b '$pass'"
echo
echo "Zertifikats-Fingerabdruck (für Obtainium/AppVerifier zum Vergleichen):"
keytool -list -v -keystore "$out" -storepass "$pass" -alias "$alias" | grep -i "SHA256:" || true
