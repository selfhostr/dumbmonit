#!/bin/bash
# Envoie l'app iPhone sur TestFlight depuis un Mac.
# Usage, dans le dossier où se trouve l'archive : bash testflight.sh dumbmonit-mobile-XXXX.tar.gz
set -uo pipefail

TEAM_ID="${DM_TEAM_ID:-3H54FPR56C}"
RELAY="${DM_PUSH_RELAY_URL:-https://push.kxn.ch}"
COUNTER="$HOME/.dumbmonit-testflight-build"
LOGS="$HOME/Downloads/dumbmonit-testflight-logs"

die() { echo; echo "ÉCHEC : $1"; [ -n "${2:-}" ] && echo "Envoie-moi ce fichier : $2"; exit 1; }
step() { echo "==> $1"; }

ARCHIVE="${1:-$(ls -t dumbmonit-mobile-*.tar.gz 2>/dev/null | head -1)}"
[ -f "$ARCHIVE" ] || die "archive dumbmonit-mobile-*.tar.gz introuvable dans $(pwd)"
command -v xcodebuild >/dev/null || die "Xcode n'est pas installé (App Store)"
command -v node >/dev/null || die "Node.js manque : brew install node"
command -v pod >/dev/null || die "CocoaPods manque : brew install cocoapods"
mkdir -p "$LOGS"

# Numéro d'envoi : +1 à chaque fois (version 0.1.N, build N).
N=$(( $(cat "$COUNTER" 2>/dev/null || echo 0) + 1 ))
export DM_VERSION="0.1.$N" DM_BUILD="$N" DM_TEAM_ID="$TEAM_ID" DM_PUSH_RELAY_URL="$RELAY"

step "Extraction ($ARCHIVE), version $DM_VERSION ($DM_BUILD)"
WORK="$HOME/Downloads/dumbmonit-build"
rm -rf "$WORK" && mkdir -p "$WORK" && tar xzf "$ARCHIVE" -C "$WORK" || die "archive illisible"
cd "$WORK/dumbmonit-mobile/mobile" || die "dossier mobile absent de l'archive"

step "Dépendances (npm install)"
npm install --no-audit --no-fund >"$LOGS/1-npm.log" 2>&1 || die "npm install" "$LOGS/1-npm.log"

step "Traductions"
npm run messages >"$LOGS/1b-messages.log" 2>&1 || die "traductions" "$LOGS/1b-messages.log"

step "Projet Xcode (expo prebuild)"
npx expo prebuild -p ios --clean >"$LOGS/2-prebuild.log" 2>&1 || die "expo prebuild" "$LOGS/2-prebuild.log"

step "Compilation et archive (5 à 15 min)"
xcodebuild -workspace ios/DumbMonit.xcworkspace -scheme DumbMonit -configuration Release \
  -destination 'generic/platform=iOS' -archivePath "$WORK/DumbMonit.xcarchive" \
  DEVELOPMENT_TEAM="$TEAM_ID" CODE_SIGN_STYLE=Automatic -allowProvisioningUpdates archive \
  >"$LOGS/3-archive.log" 2>&1 || { grep -E 'error:' "$LOGS/3-archive.log" | head -5; die "compilation" "$LOGS/3-archive.log"; }

step "Envoi sur App Store Connect"
cat >"$WORK/ExportOptions.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>method</key><string>app-store-connect</string>
  <key>destination</key><string>upload</string>
  <key>signingStyle</key><string>automatic</string>
  <key>teamID</key><string>$TEAM_ID</string>
</dict></plist>
PLIST
xcodebuild -exportArchive -archivePath "$WORK/DumbMonit.xcarchive" -exportPath "$WORK/export" \
  -exportOptionsPlist "$WORK/ExportOptions.plist" -allowProvisioningUpdates \
  >"$LOGS/4-upload.log" 2>&1 || { grep -E 'error' "$LOGS/4-upload.log" | head -5; die "envoi" "$LOGS/4-upload.log"; }

echo "$N" >"$COUNTER"
echo
echo "OK : version $DM_VERSION ($DM_BUILD) envoyée. Elle apparaît dans TestFlight d'ici 10 à 30 min."
