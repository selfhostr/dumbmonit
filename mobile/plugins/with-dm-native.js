// Config plugin of the dm-native module (`expo prebuild`).
//
// iOS: push entitlement, App Group (also the shared Keychain access group),
// ATS/local-network keys for self-hosted servers, and two app extensions
// copied from modules/dm-native: the Notification Service Extension (decrypts
// the Web Push body) and the WidgetKit widget.
// Android: cleartext for http:// LAN servers and no backup of the
// Keystore-sealed prefs. The FCM service, action receiver and widget
// provider are declared in the module's own AndroidManifest.xml (merged).
//
// app.json: "plugins": [["./plugins/with-dm-native", { "apsEnvironment": "development" }]]
const fs = require('fs');
const path = require('path');
const {
  createRunOncePlugin,
  withAndroidManifest,
  withDangerousMod,
  withEntitlementsPlist,
  withInfoPlist,
  withXcodeProject,
} = require('expo/config-plugins');

const MODULE_DIR = path.join(__dirname, '..', 'modules', 'dm-native');
const SHARED_DIR = path.join(MODULE_DIR, 'ios', 'Shared');
const EXTENSIONS_DIR = path.join(MODULE_DIR, 'ios-extensions');

const DEFAULTS = {
  appGroup: 'group.io.selfhostr.dumbmonit',
  // Xcode switches to "production" when exporting for TestFlight / App Store.
  apsEnvironment: 'development',
  deploymentTarget: '16.4',
  notificationServiceTarget: 'DumbMonitNotificationService',
  widgetTarget: 'DumbMonitWidget',
  localNetworkUsage: 'DumbMonit connects to your monitoring server on your local network.',
  // Self-hosted servers: http:// on the LAN and self-signed certificates
  // trusted through the pin only.
  allowArbitraryLoads: true,
  allowCleartextAndroid: true,
  disableAndroidBackup: true,
};

function extensionsFor(options) {
  return [
    {
      name: options.notificationServiceTarget,
      bundleSuffix: 'NotificationService',
      sources: [
        path.join(EXTENSIONS_DIR, 'NotificationService', 'NotificationService.swift'),
        path.join(SHARED_DIR, 'DmShared.swift'),
        path.join(SHARED_DIR, 'SharedKeychain.swift'),
        path.join(SHARED_DIR, 'WebPushCrypto.swift'),
        path.join(SHARED_DIR, 'PushPayload.swift'),
      ],
      extension: {
        NSExtensionPointIdentifier: 'com.apple.usernotifications.service',
        NSExtensionPrincipalClass: '$(PRODUCT_MODULE_NAME).NotificationService',
      },
    },
    {
      name: options.widgetTarget,
      bundleSuffix: 'Widget',
      sources: [
        path.join(EXTENSIONS_DIR, 'Widget', 'DumbMonitWidget.swift'),
        path.join(SHARED_DIR, 'WidgetSnapshot.swift'),
      ],
      extension: {
        NSExtensionPointIdentifier: 'com.apple.widgetkit-extension',
      },
    },
  ];
}

function escapeXml(text) {
  return String(text)
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;');
}

function plist(body) {
  return (
    '<?xml version="1.0" encoding="UTF-8"?>\n' +
    '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n' +
    '<plist version="1.0">\n<dict>\n' +
    body +
    '</dict>\n</plist>\n'
  );
}

function entry(key, value, indent = '  ') {
  return `${indent}<key>${escapeXml(key)}</key>\n${indent}<string>${escapeXml(value)}</string>\n`;
}

function infoPlist(config, options, ext) {
  const version = config.version || '1.0.0';
  const build = (config.ios && config.ios.buildNumber) || '1';
  let extension = '  <key>NSExtension</key>\n  <dict>\n';
  for (const [key, value] of Object.entries(ext.extension)) extension += entry(key, value, '    ');
  extension += '  </dict>\n';
  return plist(
    entry('CFBundleDevelopmentRegion', '$(DEVELOPMENT_LANGUAGE)') +
      entry('CFBundleDisplayName', config.name || 'DumbMonit') +
      entry('CFBundleExecutable', '$(EXECUTABLE_NAME)') +
      entry('CFBundleIdentifier', '$(PRODUCT_BUNDLE_IDENTIFIER)') +
      entry('CFBundleInfoDictionaryVersion', '6.0') +
      entry('CFBundleName', '$(PRODUCT_NAME)') +
      entry('CFBundlePackageType', 'XPC!') +
      entry('CFBundleShortVersionString', version) +
      entry('CFBundleVersion', build) +
      entry('DmAppGroup', options.appGroup) +
      extension,
  );
}

function entitlementsPlist(options) {
  return plist(
    '  <key>com.apple.security.application-groups</key>\n' +
      `  <array>\n    <string>${escapeXml(options.appGroup)}</string>\n  </array>\n`,
  );
}

const quote = (value) => `"${String(value).replace(/"/g, '\\"')}"`;

function withDmNativeIos(config, options) {
  config = withEntitlementsPlist(config, (cfg) => {
    cfg.modResults['aps-environment'] = options.apsEnvironment;
    const groups = new Set(cfg.modResults['com.apple.security.application-groups'] || []);
    groups.add(options.appGroup);
    cfg.modResults['com.apple.security.application-groups'] = [...groups];
    return cfg;
  });

  config = withInfoPlist(config, (cfg) => {
    cfg.modResults.DmAppGroup = options.appGroup;
    if (!cfg.modResults.NSLocalNetworkUsageDescription) {
      cfg.modResults.NSLocalNetworkUsageDescription = options.localNetworkUsage;
    }
    if (options.allowArbitraryLoads) {
      cfg.modResults.NSAppTransportSecurity = {
        ...(cfg.modResults.NSAppTransportSecurity || {}),
        NSAllowsArbitraryLoads: true,
      };
    }
    return cfg;
  });

  // Extension sources, Info.plist and entitlements, copied at every prebuild.
  config = withDangerousMod(config, [
    'ios',
    async (cfg) => {
      const iosRoot = cfg.modRequest.platformProjectRoot;
      for (const ext of extensionsFor(options)) {
        const dir = path.join(iosRoot, ext.name);
        fs.mkdirSync(dir, { recursive: true });
        for (const source of ext.sources) {
          fs.copyFileSync(source, path.join(dir, path.basename(source)));
        }
        fs.writeFileSync(path.join(dir, `${ext.name}-Info.plist`), infoPlist(cfg, options, ext));
        fs.writeFileSync(path.join(dir, `${ext.name}.entitlements`), entitlementsPlist(options));
      }
      return cfg;
    },
  ]);

  config = withXcodeProject(config, (cfg) => {
    const project = cfg.modResults;
    const bundleId = cfg.ios && cfg.ios.bundleIdentifier;
    if (!bundleId) throw new Error('with-dm-native: set ios.bundleIdentifier in app.json');
    const team = options.devTeam || (cfg.ios && cfg.ios.appleTeamId);

    // node-xcode expects these sections to exist.
    const objects = project.hash.project.objects;
    objects.PBXTargetDependency = objects.PBXTargetDependency || {};
    objects.PBXContainerItemProxy = objects.PBXContainerItemProxy || {};

    const mainGroup = project.getFirstProject().firstProject.mainGroup;

    for (const ext of extensionsFor(options)) {
      // Already added by an earlier prebuild (the comment may keep its quotes).
      if (project.pbxTargetByName(ext.name) || project.pbxTargetByName(quote(ext.name))) continue;

      const sources = ext.sources.map((source) => path.basename(source));
      const group = project.addPbxGroup(
        [...sources, `${ext.name}-Info.plist`, `${ext.name}.entitlements`],
        ext.name,
        ext.name,
      );
      project.addToPbxGroup(group.uuid, mainGroup);

      const target = project.addTarget(ext.name, 'app_extension', ext.name, `${bundleId}.${ext.bundleSuffix}`);
      project.addBuildPhase(sources, 'PBXSourcesBuildPhase', 'Sources', target.uuid);
      project.addBuildPhase([], 'PBXResourcesBuildPhase', 'Resources', target.uuid);
      project.addBuildPhase([], 'PBXFrameworksBuildPhase', 'Frameworks', target.uuid);

      const configurations = project.pbxXCBuildConfigurationSection();
      for (const key of Object.keys(configurations)) {
        const configuration = configurations[key];
        if (typeof configuration !== 'object' || !configuration.buildSettings) continue;
        const settings = configuration.buildSettings;
        if (settings.PRODUCT_NAME !== quote(ext.name)) continue;
        settings.INFOPLIST_FILE = quote(`${ext.name}/${ext.name}-Info.plist`);
        settings.CODE_SIGN_ENTITLEMENTS = quote(`${ext.name}/${ext.name}.entitlements`);
        settings.CODE_SIGN_STYLE = 'Automatic';
        settings.IPHONEOS_DEPLOYMENT_TARGET = options.deploymentTarget;
        settings.SWIFT_VERSION = '5.0';
        settings.TARGETED_DEVICE_FAMILY = quote('1,2');
        settings.APPLICATION_EXTENSION_API_ONLY = 'YES';
        settings.GENERATE_INFOPLIST_FILE = 'NO';
        settings.CLANG_ENABLE_MODULES = 'YES';
        settings.SDKROOT = 'iphoneos';
        if (team) settings.DEVELOPMENT_TEAM = team;
      }
      if (team) project.addTargetAttribute('DevelopmentTeam', team, target);
    }
    return cfg;
  });

  return config;
}

function withDmNativeAndroid(config, options) {
  return withAndroidManifest(config, (cfg) => {
    const app = cfg.modResults.manifest.application && cfg.modResults.manifest.application[0];
    if (app) {
      if (options.allowCleartextAndroid) app.$['android:usesCleartextTraffic'] = 'true';
      // The sealed prefs cannot be read after a restore (the Keystore key stays behind).
      if (options.disableAndroidBackup) app.$['android:allowBackup'] = 'false';
    }
    if (!(cfg.android && cfg.android.googleServicesFile)) {
      console.warn('with-dm-native: android.googleServicesFile is not set, registerPush will fail (no Firebase).');
    }
    return cfg;
  });
}

function withDmNative(config, props = {}) {
  const options = { ...DEFAULTS, ...props };
  config = withDmNativeIos(config, options);
  config = withDmNativeAndroid(config, options);
  return config;
}

module.exports = createRunOncePlugin(withDmNative, 'with-dm-native', '0.1.0');
