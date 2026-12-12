// Metro: reuses the web interface's API types and calls (web/src/lib) without copying them.
//  - `#lib/...` points at web/src/lib;
//  - the web code writes `./x.js` for `x.ts`: Metro does not map that on its own;
//  - the web HTTP client (api/client.ts: fetch + cookies) is replaced by src/api/client.ts
//    (pinned transport + device key);
//  - `#lib/paraglide/messages.js` becomes src/i18n/messages.ts (no generated Paraglide code).
const { getDefaultConfig } = require('expo/metro-config');
const path = require('path');

const root = __dirname;
const webLib = path.resolve(root, '../web/src/lib');
const mobileClient = path.join(root, 'src/api/client.ts');
const mobileMessages = path.join(root, 'src/i18n/messages.ts');
const webClient = path.join(webLib, 'api', 'client');

const config = getDefaultConfig(root);
config.watchFolders = [...(config.watchFolders ?? []), webLib];
config.resolver.nodeModulesPaths = [path.join(root, 'node_modules')];

const insideWeb = (file) => !!file && path.resolve(file).startsWith(webLib + path.sep);

config.resolver.resolveRequest = (context, moduleName, platform) => {
  let name = moduleName;
  if (name === '#lib/paraglide/messages.js' || name === '#lib/paraglide/messages') {
    return { type: 'sourceFile', filePath: mobileMessages };
  }
  if (name === 'dm-native') {
    return context.resolveRequest(context, path.join(root, 'modules/dm-native'), platform);
  }
  if (name.startsWith('#lib/')) name = path.join(webLib, name.slice('#lib/'.length));
  const relativeFromWeb = name.startsWith('.') && insideWeb(context.originModulePath);
  if (path.isAbsolute(name) || relativeFromWeb) {
    const stripped = name.replace(/\.js$/, '');
    const absolute = path.isAbsolute(stripped)
      ? stripped
      : path.resolve(path.dirname(context.originModulePath), stripped);
    if (absolute === webClient) return { type: 'sourceFile', filePath: mobileClient };
    if (insideWeb(absolute)) return context.resolveRequest(context, absolute, platform);
  }
  return context.resolveRequest(context, name, platform);
};

module.exports = config;
