import fs from 'node:fs';
import path from 'node:path';
import type { ExpoConfig } from 'expo/config';

// Firebase config for FCM (Android push), never committed: GOOGLE_SERVICES_JSON
// or ./google-services.json. Without it the app builds, push just stays off.
const googleServices = process.env.GOOGLE_SERVICES_JSON ?? './google-services.json';
const hasGoogleServices = fs.existsSync(path.resolve(__dirname, googleServices));

// Set by scripts/testflight.sh at each upload; defaults for local runs.
const version = process.env.DM_VERSION ?? '0.1.0';
const buildNumber = process.env.DM_BUILD ?? '1';
// Address of the push relay compiled into the app (no trailing slash).
const pushRelayUrl = process.env.DM_PUSH_RELAY_URL ?? 'https://push.selfhostr.io';

const config: ExpoConfig = {
  name: 'DumbMonit',
  slug: 'dumbmonit',
  version,
  scheme: 'dumbmonit',
  icon: './assets/icon.png',
  orientation: 'default',
  userInterfaceStyle: 'automatic',
  ios: {
    icon: './assets/icon.png',
    bundleIdentifier: 'io.selfhostr.dumbmonit',
    buildNumber,
    ...(process.env.DM_TEAM_ID ? { appleTeamId: process.env.DM_TEAM_ID } : {}),
    supportsTablet: true,
    infoPlist: {
      NSCameraUsageDescription: 'The camera scans the pairing QR code shown by your DumbMonit server.',
      NSFaceIDUsageDescription: 'Face ID unlocks the app when you turn the lock on.',
      NSLocalNetworkUsageDescription: 'DumbMonit talks to your server on your local network.',
      // A homelab server may answer on plain http on the LAN; the app shows "unencrypted" for those.
      NSAppTransportSecurity: { NSAllowsArbitraryLoads: true },
      ITSAppUsesNonExemptEncryption: false
    }
  },
  android: {
    package: 'io.selfhostr.dumbmonit',
    versionCode: Number(buildNumber),
    adaptiveIcon: {
      foregroundImage: './assets/adaptive-icon.png',
      backgroundColor: '#6f83a3'
    },
    ...(hasGoogleServices ? { googleServicesFile: googleServices } : {}),
    permissions: ['CAMERA', 'USE_BIOMETRIC', 'POST_NOTIFICATIONS']
  },
  extra: { pushRelayUrl },
  plugins: [
    'expo-router',
    [
      'expo-splash-screen',
      {
        image: './assets/splash-icon.png',
        imageWidth: 200,
        resizeMode: 'contain',
        backgroundColor: '#ffffff',
        dark: { image: './assets/splash-icon.png', backgroundColor: '#1e2640' }
      }
    ],
    ['expo-camera', { cameraPermission: 'The camera scans the pairing QR code shown by your DumbMonit server.' }],
    ['expo-local-authentication', { faceIDPermission: 'Face ID unlocks the app when you turn the lock on.' }],
    // Native module (pinned TLS, secure storage, push): written in mobile/modules/dm-native.
    // App Group `group.io.selfhostr.dumbmonit` (also the shared Keychain group) is the plugin default.
    './plugins/with-dm-native'
  ],
  experiments: { typedRoutes: false }
};

export default config;
