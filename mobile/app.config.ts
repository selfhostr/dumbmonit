import type { ExpoConfig } from 'expo/config';

const config: ExpoConfig = {
  name: 'DumbMonit',
  slug: 'dumbmonit',
  version: '0.1.0',
  scheme: 'dumbmonit',
  orientation: 'default',
  userInterfaceStyle: 'automatic',
  newArchEnabled: true,
  ios: {
    bundleIdentifier: 'io.selfhostr.dumbmonit',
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
    permissions: ['CAMERA', 'USE_BIOMETRIC', 'POST_NOTIFICATIONS']
  },
  plugins: [
    'expo-router',
    ['expo-camera', { cameraPermission: 'The camera scans the pairing QR code shown by your DumbMonit server.' }],
    ['expo-local-authentication', { faceIDPermission: 'Face ID unlocks the app when you turn the lock on.' }],
    // Native module (pinned TLS, secure storage, push): written in mobile/modules/dm-native.
    './plugins/with-dm-native'
  ],
  experiments: { typedRoutes: false }
};

export default config;
