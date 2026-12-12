// Resolve verification output within the owning Cargo target directory.
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const root = path.resolve(__dirname, '..');
let target;
function localBuildPath(suffix = '') {
  const prefix = 'meldry-visual-20261025/padmin';
  if (process.env.PADMIN_BUILD_ROOT && (suffix === prefix || suffix.startsWith(prefix + '/'))) {
    return path.join(path.resolve(process.env.PADMIN_BUILD_ROOT), suffix.slice(prefix.length + 1));
  }
  if (!target) {
    target = JSON.parse(execFileSync('cargo', ['metadata', '--no-deps', '--format-version', '1', '--locked'],
      { cwd: root, encoding: 'utf8' })).target_directory;
  }
  return path.join(target, 'verification', suffix);
}
module.exports = { localBuildPath };
