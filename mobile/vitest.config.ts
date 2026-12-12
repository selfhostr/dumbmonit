import path from 'node:path';
import { defineConfig, type Plugin } from 'vitest/config';

const root = __dirname;
const webLib = path.resolve(root, '../web/src/lib');

/** Same redirections as metro.config.js, for the unit tests. */
function mobileResolver(): Plugin {
  return {
    name: 'dm-mobile-resolver',
    enforce: 'pre',
    resolveId(id, importer) {
      if (id === '#lib/paraglide/messages.js') return path.join(root, 'src/i18n/messages.ts');
      if (id === 'dm-native') return path.join(root, 'tests/stubs/dm-native.ts');
      if (id.startsWith('#lib/')) {
        const target = path.join(webLib, id.slice(5)).replace(/\.js$/, '.ts');
        return target === path.join(webLib, 'api/client.ts') ? path.join(root, 'src/api/client.ts') : target;
      }
      if (importer && importer.startsWith(webLib) && /^\.\/client(\.js)?$/.test(id) && importer.includes('/api/')) {
        return path.join(root, 'src/api/client.ts');
      }
      return null;
    }
  };
}

export default defineConfig({
  plugins: [mobileResolver()],
  // web/tsconfig.json extends the SvelteKit-generated one, absent here.
  oxc: { tsconfig: false },
  test: { include: ['tests/**/*.test.ts'], environment: 'node' }
});
